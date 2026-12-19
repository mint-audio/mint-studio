import { HoldRing } from "@mint-studio/ui";
import { useRef, useState, type ReactNode, type RefObject } from "react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER, UNKNOWN_ARTIST, formatTempo, formatTime, keysCompatible } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useFrame } from "../../components/useFrame";
import { useServices, useStore, useStudio } from "../../services";
import { masterDeck, type DeckSlot } from "../../state/studio";
import { dbText, deckKey, deckTimes, endLevel, heardKey, keyUnsure, type EndLevel } from "./deckModel";
import type { DeckAnalysis, Loadable, StoredTrack } from "./useDeckData";

/** Whole seconds and tenths apart, so the tenths can sit smaller beside the readout. */
const clockParts = (seconds: number): readonly [string, string] => {
  const tenths = Math.max(0, Math.floor(seconds * 10));
  return [formatTime(tenths / 10), `.${tenths % 10}`];
};

/** Sets an element's text only when it changed, so a clock that shows the same figure does not touch the DOM every frame. */
const put = (element: HTMLElement | null, text: string) => {
  if (element && element.textContent !== text) element.textContent = text;
};

/**
 * One time readout: the remaining time, large, under its "REMAIN" label, and the elapsed time beside it in its own small labelled cell,
 * both always with tenths. Written from `Studio.livePosition` on the frame loop, but only when a figure changes (an empty or paused deck
 * costs nothing). The end warning goes on the deck's root as `data-end` (30 or 15) so the box, label and overview hatch follow it, and a
 * screen reader hears each threshold once.
 */
function DeckClock({ deck, root }: { deck: DeckId; root: RefObject<HTMLElement | null> }) {
  const { studio } = useServices();
  const remaining = useRef<HTMLSpanElement>(null);
  const tenths = useRef<HTMLSpanElement>(null);
  const elapsed = useRef<HTMLSpanElement>(null);
  const label = useRef<HTMLSpanElement>(null);
  const live = useRef<HTMLSpanElement>(null);
  const said = useRef<EndLevel>(0);
  const letter = DECK_LETTER[deck];

  useFrame(() => {
    const slot = studio.state.get().decks[deck];
    if (slot.stage !== "ready") {
      put(remaining.current, "−0:00");
      put(tenths.current, ".0");
      put(elapsed.current, "0:00.0");
      put(label.current, "");
      if (root.current?.dataset.end !== undefined) delete root.current.dataset.end;
      said.current = 0;
      return;
    }
    const times = deckTimes(slot, studio.livePosition(deck));
    const level = endLevel(slot, times.remaining);
    const [whole, tenth] = clockParts(times.remaining);
    put(remaining.current, `−${whole}`);
    put(tenths.current, tenth);
    put(elapsed.current, clockParts(times.elapsed).join(""));
    put(label.current, level ? `END ${level}` : "");
    if (root.current) {
      if (level && root.current.dataset.end !== String(level)) root.current.dataset.end = String(level);
      else if (!level && root.current.dataset.end !== undefined) delete root.current.dataset.end;
    }
    if (level === 0 && times.remaining > 30) said.current = 0;
    if (level !== 0 && level !== said.current && (said.current === 0 || level < said.current)) {
      said.current = level;
      put(live.current, `Deck ${letter}, ${level} seconds left`);
    }
  });

  return (
    <div className="deck-box deck-time" data-hint={`Remaining and elapsed time, deck ${letter}`}>
      <span className="deck-time-remain">
        <span className="deck-box-head">
          <span className="deck-label deck-remain-label">Remain</span>
          <span ref={label} className="deck-end-label" />
        </span>
        <span className="deck-remain-box">
          <Icon name="warning" size={16} className="deck-end-icon" />
          <span className="deck-readout deck-remaining"><span ref={remaining}>−0:00</span><span ref={tenths} className="deck-tenths">.0</span></span>
        </span>
      </span>
      <span className="deck-time-elapsed">
        <span className="deck-label">Elapsed</span>
        <span ref={elapsed} className="deck-elapsed deck-num">0:00.0</span>
      </span>
      <span ref={live} className="visually-hidden" aria-live="assertive" />
    </div>
  );
}

function Artwork({ stored, title }: { stored: Loadable<StoredTrack>; title: string | null }) {
  const art = stored.state === "ready" ? stored.value.track?.meta.artwork : undefined;
  const [broken, setBroken] = useState<string | null>(null);
  if (art && broken !== art) {
    return <img className="deck-art" src={art} alt={title ? `Cover of ${title}` : ""} onError={() => setBroken(art)} />;
  }
  return <span className="deck-art deck-art-blank" aria-hidden="true"><Icon name="wave" size={18} /></span>;
}

/**
 * Deck letter on the artwork, then the title and the artist, each on its own line with the header's full width. A source sends an empty
 * artist when the tags name none (docs/plugin-api.md, Track metadata): the deck shows its own placeholder.
 */
export function DeckIdent({ deck, slot, stored }: { deck: DeckId; slot: DeckSlot; stored: Loadable<StoredTrack> }) {
  const artist = slot.track ? slot.track.artist.trim() || null : null;
  // A held library key loading onto this deck fills a ring here as well as on the row (DESIGN.md, Booth rules: Hold to confirm).
  const holding = useStore(useServices().view, (view) => view.loadHold === deck);
  return (
    <div className="deck-ident" data-holding={holding || undefined}>
      {holding ? <HoldRing /> : null}
      <div className="deck-id">
        <Artwork stored={stored} title={slot.track?.title ?? null} />
        <span className="deck-chip" data-deck={deck} aria-hidden="true">{DECK_LETTER[deck]}</span>
      </div>
      <div className="deck-meta">
        <p className="deck-title" title={slot.track?.title} data-empty={slot.track ? undefined : true}>{slot.track?.title ?? `Deck ${DECK_LETTER[deck]}`}</p>
        <p className="deck-artist" title={artist ?? undefined} data-unknown={slot.track && !artist ? true : undefined}>{slot.track ? artist ?? UNKNOWN_ARTIST : "Empty"}</p>
      </div>
    </div>
  );
}

/**
 * The reserved status line under the readouts (DESIGN.md, Booth rules: Fixed positions): master and sync state, the edit list, a missing
 * grid, the gain, then the deck's status (`status`). Badges truncate with the whole text in their tooltip; the line never wraps or moves.
 */
export function DeckStatusLine({ deck, slot, gain, status }: { deck: DeckId; slot: DeckSlot; gain: ReactNode; status: ReactNode }) {
  const ready = slot.stage === "ready";
  const { transport } = slot;
  const sync = transport.sync === "off" ? null : `${transport.sync === "phase" ? "Phase" : "Tempo"} sync${transport.syncLocked ? "" : " (not locked)"}`;
  return (
    <p className="deck-statusline" aria-label={`Status, deck ${DECK_LETTER[deck]}`}>
      {ready && transport.master ? <span className="deck-badge deck-badge-on" title={`Deck ${DECK_LETTER[deck]} leads the master clock`}>Master</span> : null}
      {ready && sync ? <span className="deck-badge" data-on={transport.syncLocked || undefined} title={`${sync} to the master clock`}>{sync}</span> : null}
      {ready && slot.edit ? <span className="deck-badge" title={`Edit list: ${slot.edit.name}`}>Edit: {slot.edit.name}</span> : null}
      {ready && !slot.grid ? <span className="deck-badge" title="No beat grid: beat features are off">No grid</span> : null}
      {gain}
      {status}
    </p>
  );
}

/**
 * The trim on the status line, and the analysis' auto-gain: "Gain −1.0 dB auto" when the trim is the auto-gain, else
 * "Gain 0.0 dB (auto −1.0)" (the trim knob and auto-gain are on the mixer; the command palette applies auto-gain too).
 */
export function GainBadge({ slot, analysis }: { slot: DeckSlot; analysis: DeckAnalysis }) {
  if (slot.stage !== "ready") return null;
  const measured = analysis.state === "ready" ? analysis.result.loudness.gain_db : null;
  const auto = measured === null ? null : Math.max(-24, Math.min(24, measured));
  const trim = slot.transport.trimDb;
  const [text, spoken] = auto === null
    ? [`Gain ${dbText(trim)}`, `Gain ${dbText(trim)}, no loudness measured`]
    : Math.abs(auto - trim) < 0.05
      ? [`Gain ${dbText(trim)} auto`, `Gain ${dbText(trim)}, auto-gain`]
      : [`Gain ${dbText(trim)} (auto ${dbText(auto).replace(" dB", "")})`, `Gain ${dbText(trim)}, auto-gain would be ${dbText(auto)}`];
  const isAuto = auto !== null && Math.abs(auto - trim) < 0.05;
  return <span className="deck-badge deck-badge-gain" data-on={isAuto || undefined} title={spoken} aria-label={spoken}>{text}</span>;
}

/**
 * The key heard now with its match to the master deck, the BPM (with "edited" when the library holds a grid edit), `tempo` (Booth: the
 * tempo percent button beside the BPM; Studio shows the percent in the BPM box and the button on its fader) and the time.
 */
export function DeckReadouts({ deck, slot, analysis, root, edited, tempo, percentInBox }: {
  deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis; root: RefObject<HTMLElement | null>; edited: boolean; tempo: ReactNode; percentInBox: boolean;
}) {
  const ready = slot.stage === "ready";
  const { transport } = slot;
  const letter = DECK_LETTER[deck];
  return (
    <div className="deck-readouts">
      <DeckKeyBox deck={deck} slot={slot} analysis={analysis} />
      <div className="deck-box deck-bpm" data-hint={`Tempo of deck ${letter}${edited ? ": the grid was edited" : ""}`}>
        <span className="deck-label">BPM</span>
        <span className="deck-sub">
          {edited ? <span className="deck-edited" title="This track's grid was edited and saved in the library">edited</span> : null}
          {percentInBox ? <span className="deck-num">{ready ? formatTempo(transport.tempoRatio) : "\u00a0"}</span> : null}
        </span>
        <span className="deck-readout">{ready && transport.bpm !== null ? <BpmFigure bpm={transport.bpm} /> : "—"}</span>
      </div>
      {tempo}
      <DeckClock deck={deck} root={root} />
    </div>
  );
}

/** The BPM to a tenth, the tenth smaller as on the time readout, so the figure keeps its size in a narrow deck and a wide face. */
function BpmFigure({ bpm }: { bpm: number }) {
  const [whole, tenth] = bpm.toFixed(1).split(".");
  return <>{whole}<span className="deck-tenths">.{tenth}</span></>;
}

/** The key heard on the deck (after pitch and, without key lock, tempo), and how it sits against the master deck's. */
export function DeckKeyBox({ deck, slot, analysis }: { deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis }) {
  const master = useStudio(masterDeck);
  const masterSlot = useStudio((state) => (master === null ? null : state.decks[master]));
  const masterAnalysis = useStudio((state) => (master === null ? null : state.decks[master].analysis));
  const ready = slot.stage === "ready";
  const key = ready ? deckKey(slot, analysis.state === "ready" ? analysis.result : null) : null;
  const heard = ready ? heardKey(slot, key) : null;
  const original = key ? heardKey({ ...slot, transport: { ...slot.transport, pitchSemitones: 0, keylock: true } }, key) : null;
  const masterHeard = masterSlot && master !== deck && masterSlot.stage === "ready" ? heardKey(masterSlot, deckKey(masterSlot, masterAnalysis)) : null;
  const match = heard && masterHeard ? keysCompatible(heard, masterHeard) : null;
  const pending = ready && !key && analysis.state === "pending";
  // Analysed with no key standing out: "?" as the library and the CLI show it, not the dash of "no analysis".
  const noKey = ready && !key && analysis.state === "ready";
  const unsure = ready && heard !== null && keyUnsure(analysis.state === "ready" ? analysis.result : null);
  const sub = match === true ? "match" : match === false ? "clash" : heard && original && heard !== original ? `from ${original}` : unsure ? "unsure" : "\u00a0";
  return (
    <div
      className="deck-box deck-key" data-match={match === null ? undefined : String(match)} data-unsure={unsure || undefined}
      data-hint={noKey ? `Deck ${DECK_LETTER[deck]}: no key stood out in the analysis` : `Key heard on deck ${DECK_LETTER[deck]}${unsure ? ": unsure, the analysis found little to go on" : ""}`}
    >
      <span className="deck-label">Key</span>
      <span className="deck-value">{heard ?? (pending ? "…" : noKey ? <><span aria-hidden="true">?</span><span className="visually-hidden">No key found</span></> : "—")}{unsure ? <><span aria-hidden="true">?</span><span className="visually-hidden">, unsure</span></> : null}</span>
      <span className="deck-sub">{match === true ? <Icon name="check" size={12} /> : match === false ? <Icon name="x" size={12} /> : null}{sub}</span>
    </div>
  );
}
