import { Slider } from "@mint-studio/ui";
import { useEffect, useRef, type CSSProperties } from "react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER, formatSigned, formatTempo } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices } from "../../services";
import type { DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { TEMPO_RANGES, TEMPO_WARN, effectiveRange } from "./deckModel";
import { useDeckView } from "./deckView";
import { useDeckRun, usePress } from "./useDeckData";

/** The range the fader shows, widened past the chosen one while the deck's tempo lies outside it (after a sync, say). */
function useRange(deck: DeckId, slot: DeckSlot) {
  const [view, setView] = useDeckView(deck);
  const range = effectiveRange(view.tempoRange, slot.transport.tempoRatio);
  const next = TEMPO_RANGES[(TEMPO_RANGES.indexOf(view.tempoRange) + 1) % TEMPO_RANGES.length]!;
  return { range, widened: range !== view.tempoRange, next, step: () => setView({ tempoRange: next }) };
}

/** Where the fader's scale marks sit along its travel: the ends, the quarters and the centre detent (0 %). */
const SCALE = [0, 0.25, 0.5, 0.75, 1] as const;

/**
 * The tempo fader: a visible rail with a centre detent at 0 % and marks at the quarters and ends of its range. Its track stays thin but
 * its hit area is a full target tall (wide, when vertical); Shift while dragging (or Alt with the arrows) moves it finely.
 */
export function TempoFader({ deck, slot, orientation }: { deck: DeckId; slot: DeckSlot; orientation: "horizontal" | "vertical" }) {
  const run = useDeckRun(deck);
  const { range } = useRange(deck, slot);
  const { transport } = slot;
  const letter = DECK_LETTER[deck];
  return (
    <div className="deck-fader" data-orientation={orientation} data-hint={`Tempo, deck ${letter}: Shift+drag for fine moves, double-click for 0 %`}>
      <span className="deck-fader-scale" aria-hidden="true">
        {SCALE.map((at) => <span key={at} className="deck-fader-mark" data-centre={at === 0.5 || undefined} style={{ "--at": at } as CSSProperties} />)}
      </span>
      <Slider
        label={`Tempo, deck ${letter}`}
        value={Math.max(1 - range, Math.min(1 + range, transport.tempoRatio))}
        min={1 - range}
        max={1 + range}
        step={range / 800}
        defaultValue={1}
        variant="fader"
        orientation={orientation}
        inverted={orientation === "vertical"}
        className="deck-tempo-fader"
        valueText={`Tempo ${formatTempo(transport.tempoRatio)}${transport.bpm === null ? ", no grid" : `, ${transport.bpm.toFixed(2)} BPM`}`}
        onChange={(ratio) => void run("deck.tempo", { deck, ratio })}
      />
    </div>
  );
}

/**
 * The tempo change in percent with the fader's range under it; pressing steps the range. Past ±8 % it warns with an icon and an outline
 * (never colour alone); a range widened by the deck's own tempo says "auto".
 */
export function TempoButton({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const { range, widened, next, step } = useRange(deck, slot);
  const ratio = slot.transport.tempoRatio;
  const far = Math.abs(ratio - 1) > TEMPO_WARN + 1e-9;
  const letter = DECK_LETTER[deck];
  return (
    <DeckButton
      className="deck-tempo-range"
      data-far={far || undefined}
      label={`Tempo ${formatTempo(ratio)}${far ? ", more than 8% from the song's tempo" : ""}, fader range ±${Math.round(range * 100)}%${widened ? " (widened to fit)" : ""}, deck ${letter}: change the range to ±${Math.round(next * 100)}%`}
      onClick={step}
    >
      <span className="deck-tempo-value deck-num">{far ? <Icon name="warning" size={14} /> : null}{formatSigned((ratio - 1) * 100, 2)}%</span>
      <span className="deck-tempo-span deck-num">±{Math.round(range * 100)}{widened ? " auto" : ""}</span>
    </DeckButton>
  );
}

/** How often a held bend sends one tick (`deck.bend` `delta` ±1: 1 ms of track time per tick), so a hold bends the deck by 5 %. */
const BEND_EVERY_MS = 20;

/** Hold to bend: slows or speeds the deck while held (`deck.bend`), to nudge it into phase by hand. */
export function BendButton({ deck, direction }: { deck: DeckId; direction: -1 | 1 }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const timer = useRef<ReturnType<typeof setInterval> | null>(null);
  const reason = studio.has("jog_bend") ? null : "This engine cannot bend the tempo";
  const stop = () => {
    if (timer.current !== null) clearInterval(timer.current);
    timer.current = null;
  };
  useEffect(() => stop, []);
  const press = usePress(
    () => {
      stop();
      const tick = () => void run("deck.bend", { deck, delta: direction });
      tick();
      timer.current = setInterval(tick, BEND_EVERY_MS);
    },
    stop,
    Boolean(reason),
  );
  const letter = DECK_LETTER[deck];
  return (
    <DeckButton
      className="deck-bend"
      label={direction < 0 ? `Bend deck ${letter} slower: hold` : `Bend deck ${letter} faster: hold`}
      command="deck.bend"
      reason={reason}
      {...press}
    >
      <Icon name={direction < 0 ? "minus" : "plus"} size={16} />
    </DeckButton>
  );
}

/**
 * Key lock: tempo changes keep the key. A quiet toggle named in words ("Key"), never the padlock the layout lock uses: on, its outline and
 * text take the accent; it is not filled like Play.
 */
export function KeylockButton({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const run = useDeckRun(deck);
  const on = slot.transport.keylock;
  return (
    <DeckButton
      className="deck-keylock"
      label={`Key lock, deck ${DECK_LETTER[deck]}: ${on ? "on" : "off"}`}
      command="deck.keylock"
      pressed={on}
      onClick={() => void run("deck.keylock", { deck, on: !on })}
    >
      Key
    </DeckButton>
  );
}
