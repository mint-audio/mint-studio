import { useRef, useState, type ReactNode, type RefObject } from "react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER, formatClock, formatTempo, keysCompatible } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useFrame } from "../../components/useFrame";
import { useServices, useStudio } from "../../services";
import { masterDeck, type DeckSlot } from "../../state/studio";
import { deckKey, deckTimes, endLevel, heardKey, type EndLevel } from "./deckModel";
import type { DeckAnalysis, Loadable, StoredTrack } from "./useDeckData";

/**
 * Remaining (large) and elapsed time, written every frame from `Studio.livePosition`, and the end warning: the level goes on the deck's
 * root as `data-end` (30 or 15) so the box, label and overview hatch follow it, and a screen reader hears each threshold once.
 */
function DeckClock({ deck, root }: { deck: DeckId; root: RefObject<HTMLElement | null> }) {
  const { studio } = useServices();
  const remaining = useRef<HTMLSpanElement>(null);
  const elapsed = useRef<HTMLSpanElement>(null);
  const label = useRef<HTMLSpanElement>(null);
  const live = useRef<HTMLSpanElement>(null);
  const said = useRef<EndLevel>(0);
  const letter = DECK_LETTER[deck];

  useFrame(() => {
    const slot = studio.state.get().decks[deck];
    if (!remaining.current || !elapsed.current || !label.current) return;
    if (slot.stage !== "ready") {
      remaining.current.textContent = "−0:00.0";
      elapsed.current.textContent = "0:00.0";
      label.current.textContent = "";
      if (root.current) delete root.current.dataset.end;
      said.current = 0;
      return;
    }
    const times = deckTimes(slot, studio.livePosition(deck));
    const level = endLevel(slot, times.remaining);
    remaining.current.textContent = `−${formatClock(times.remaining)}`;
    elapsed.current.textContent = formatClock(times.elapsed);
    label.current.textContent = level ? `END ${level}` : "";
    if (root.current) {
      if (level) root.current.dataset.end = String(level);
      else delete root.current.dataset.end;
    }
    if (level === 0 && times.remaining > 30) said.current = 0;
    if (level !== 0 && level !== said.current && (said.current === 0 || level < said.current)) {
      said.current = level;
      if (live.current) live.current.textContent = `Deck ${letter}, ${level} seconds left`;
    }
  });

  return (
    <div className="deck-time" data-hint={`Remaining and elapsed time, deck ${letter}`}>
      <span className="deck-label">Remain</span>
      <span className="deck-remain-box">
        <Icon name="warning" size={16} className="deck-end-icon" />
        <span ref={remaining} className="deck-remaining deck-readout">−0:00.0</span>
      </span>
      <span className="deck-time-foot">
        <span ref={elapsed} className="deck-elapsed">0:00.0</span>
        <span ref={label} className="deck-end-label" />
      </span>
      <span ref={live} className="visually-hidden" aria-live="assertive" />
    </div>
  );
}

function Artwork({ stored, title }: { stored: Loadable<StoredTrack>; title: string | null }) {
  const art = stored.state === "ready" ? stored.value.track?.meta.artwork : undefined;
  const [broken, setBroken] = useState<string | null>(null);
  const initials = (title ?? "").split(/\s+/).filter(Boolean).slice(0, 2).map((word) => word[0]!.toUpperCase()).join("");
  if (art && broken !== art) {
    return <img className="deck-art" src={art} alt={title ? `Cover of ${title}` : ""} onError={() => setBroken(art)} />;
  }
  return <span className="deck-art deck-art-blank" aria-hidden="true">{initials || <Icon name="wave" size={18} />}</span>;
}

/** Deck letter, artwork, title and artist, badges and status, key (heard, with the match to the master deck), BPM, time, then `actions` (gain, eject). */
export function DeckHeader({ deck, slot, analysis, stored, root, status, actions }: {
  deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis; stored: Loadable<StoredTrack>; root: RefObject<HTMLElement | null>; status: ReactNode; actions: ReactNode;
}) {
  const master = useStudio(masterDeck);
  const masterSlot = useStudio((state) => (master === null ? null : state.decks[master]));
  const masterAnalysis = useStudio((state) => (master === null ? null : state.decks[master].analysis));
  const ready = slot.stage === "ready";
  const result = analysis.state === "ready" ? analysis.result : null;
  const key = ready ? deckKey(slot, result) : null;
  const heard = ready ? heardKey(slot, key) : null;
  const original = key ? heardKey({ ...slot, transport: { ...slot.transport, pitchSemitones: 0, keylock: true } }, key) : null;
  const masterHeard = masterSlot && master !== deck && masterSlot.stage === "ready" ? heardKey(masterSlot, deckKey(masterSlot, masterAnalysis)) : null;
  const match = heard && masterHeard ? keysCompatible(heard, masterHeard) : null;
  const { transport } = slot;
  const letter = DECK_LETTER[deck];
  const syncText = transport.sync === "off" ? null : `${transport.sync === "phase" ? "Phase" : "Tempo"} sync${transport.syncLocked ? "" : " (not locked)"}`;
  const keyPending = ready && !key && analysis.state === "pending";

  return (
    <header className="deck-head">
      <div className="deck-id">
        <span className="deck-chip deck-chip-lg" data-deck={deck} aria-hidden="true">{letter}</span>
        <Artwork stored={stored} title={slot.track?.title ?? null} />
      </div>
      <div className="deck-meta">
        <p className="deck-title" title={slot.track?.title}>{slot.track?.title ?? "No song loaded"}</p>
        <p className="deck-subline">
          <span className="deck-artist" title={slot.track?.artist}>{slot.track?.artist ?? "Drop a song here or load one from the library"}</span>
          {transport.master ? <span className="deck-badge deck-badge-on">Master</span> : null}
          {syncText ? <span className="deck-badge" data-on={transport.syncLocked || undefined}>{syncText}</span> : null}
          {slot.edit ? <span className="deck-badge" title={`Edit list: ${slot.edit.name}`}>Edit: {slot.edit.name}</span> : null}
          {ready && !slot.grid ? <span className="deck-badge">No grid</span> : null}
          {status}
        </p>
      </div>
      <div className="deck-readouts">
        <div className="deck-box deck-key" data-match={match === null ? undefined : String(match)} data-hint={`Key heard on deck ${letter}`}>
          <span className="deck-label">Key</span>
          <span className="deck-value">{heard ?? (keyPending ? "…" : "—")}</span>
          <span className="deck-sub">
            {match === true ? <><Icon name="check" size={12} /> match</> : match === false ? "clash" : heard && original && heard !== original ? `from ${original}` : "\u00a0"}
          </span>
        </div>
        <div className="deck-box deck-bpm" data-hint={`Tempo of deck ${letter}`}>
          <span className="deck-label">BPM</span>
          <span className="deck-value deck-readout">{ready && transport.bpm !== null ? transport.bpm.toFixed(1) : "—"}</span>
          <span className="deck-sub">{ready ? formatTempo(transport.tempoRatio) : "\u00a0"}</span>
        </div>
        <DeckClock deck={deck} root={root} />
        {actions}
      </div>
    </header>
  );
}
