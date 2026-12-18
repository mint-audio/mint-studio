import { useRef } from "react";
import { DECK_LETTER } from "../components/format";
import { useFrame } from "../components/useFrame";
import { useServices, useStudio } from "../services";
import { masterDeck } from "../state/studio";
import { barBeatText, liveBarBeat } from "./clockText";
import { useHint } from "./hints";

/**
 * The top bar's clock (DESIGN.md, Booth rules: clock BPM and bar counter ≥ lg): master tempo, bar.beat with a beat light per beat of the
 * bar, Tap and the source the clock follows. Values are the engine's; the counter only extrapolates between `clock.state` events.
 */
export function ClockDisplay() {
  const { studio, commands } = useServices();
  const say = useHint();
  const clock = useStudio((state) => state.clock);
  const hasClock = useStudio((state) => state.features.includes("clock"));
  const connected = useStudio((state) => state.connection === "connected");
  const master = useStudio(masterDeck);
  const deckBpm = useStudio((state) => (master ? state.decks[master].transport.bpm : null));
  const perBar = clock?.beatsPerBar ?? 4;
  const counter = useRef<HTMLSpanElement>(null);
  const lights = useRef<HTMLSpanElement>(null);
  useFrame(() => {
    const position = liveBarBeat(studio);
    if (counter.current) counter.current.textContent = barBeatText(position);
    if (lights.current) lights.current.dataset.beat = position ? String(position.beat) : "";
  });
  const bpm = clock?.bpm ?? deckBpm;
  const source = clock
    ? clock.source === "internal" ? "Internal" : clock.masterDeck ? `Deck ${DECK_LETTER[clock.masterDeck]}${clock.pinned ? " · pinned" : ""}` : "Free running"
    : master ? `Deck ${DECK_LETTER[master]}` : "No master";
  const following = clock
    ? clock.source === "internal" ? "its own tempo" : clock.masterDeck ? `Deck ${DECK_LETTER[clock.masterDeck]}${clock.pinned ? " (pinned)" : ""}` : "no deck: free running"
    : master ? `Deck ${DECK_LETTER[master]}` : "no deck yet";
  const tapWhy = !connected ? "The audio engine is off" : !hasClock ? "This engine has no master clock" : null;
  return (
    <div className="clock" role="group" aria-label="Master clock">
      <div className="clock-tempo" data-hint={`Master tempo, following ${following}`}>
        <span className="clock-bpm">{bpm === null ? "–.–" : bpm.toFixed(2)}</span>
        <span className="clock-unit">BPM</span>
      </div>
      <div className="clock-position" data-hint="Bar and beat of the master clock">
        <span className="clock-bar" ref={counter}>–.–</span>
        <span className="clock-lights" ref={lights} aria-hidden="true" data-beats={perBar}>
          {Array.from({ length: Math.min(perBar, 8) }, (_, at) => <i key={at} data-at={at + 1} />)}
        </span>
      </div>
      <span className="clock-source" data-hint="What the master clock follows: the master deck, or its own tempo">{source}</span>
      <button
        type="button" className="clock-tap" data-command="clock.tap" data-hint="Tap the master tempo" data-hint-disabled={tapWhy ?? undefined}
        aria-disabled={tapWhy !== null || undefined}
        onClick={() => {
          if (tapWhy) return say(`Tap: ${tapWhy.toLowerCase()}.`);
          void commands.run("clock.tap").then((response) => { if (!response.ok) studio.fail("Tap tempo", response.error.message); });
        }}
      >Tap</button>
    </div>
  );
}
