import { useState, type CSSProperties, type KeyboardEvent } from "react";
import type { DeckId, BeatGrid } from "../../bridge/engine";
import type { StoredCue, TrackCues, Uid } from "../../bridge/library";
import { newUid } from "../../bridge/uid";
import { DECK_LETTER, formatClock } from "../../components/format";
import { Icon } from "../../components/Icon";
import { usePalette } from "../../components/palette";
import { useServices } from "../../services";
import type { DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { useDeckView } from "./deckView";
import type { Loadable, StoredTrack } from "./useDeckData";
import { useDeckRun } from "./useDeckData";

/** Why grid editing is off, or null: no grid, a locked grid, an engine without grid edits; with an edit list only shift works. */
function gridReasons(slot: DeckSlot, locked: boolean, supported: boolean): { readonly shift: string | null; readonly other: string | null } {
  const base = !supported ? "This engine does not edit beat grids" : !slot.grid ? "No beat grid on this deck: analyse the track first" : locked ? "Grid is locked: unlock it to edit" : null;
  return { shift: base, other: base ?? (slot.edit ? "An edit list is playing: only shifting the grid works" : null) };
}

/** Studio's grid edit strip (DESIGN.md, Deck): each change goes to the engine, and the deck's grid is saved to the library on change. */
export function GridStrip({ deck, slot, stored }: { deck: DeckId; slot: DeckSlot; stored: Loadable<StoredTrack> }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const letter = DECK_LETTER[deck];
  const locked = stored.state === "ready" && (stored.value.grid?.locked ?? stored.value.track?.flags.grid_locked ?? false);
  const { shift, other } = gridReasons(slot, locked, studio.has("beatgrid_edit"));
  const uid = slot.trackUid;
  const lockReason = !uid ? "This song is not in the library, so its grid cannot be locked" : !slot.grid && !locked ? "No beat grid to lock" : null;
  const nudge = (ms: number) => (
    <DeckButton key={ms} className="deck-grid-nudge" label={`Shift grid ${ms > 0 ? "later" : "earlier"} ${Math.abs(ms)} ms, deck ${letter}`} command="deck.beatgrid.shift" reason={shift} onClick={() => void run("deck.beatgrid.shift", { deck, ms })}>
      {ms > 0 ? "+" : "−"}{Math.abs(ms)}
    </DeckButton>
  );
  return (
    <div className="deck-cluster deck-grid" role="group" aria-label={`Beat grid, deck ${letter}`}>
      {nudge(-10)}{nudge(-1)}{nudge(1)}{nudge(10)}
      <DeckButton label={`Set the downbeat here, deck ${letter}`} command="deck.beatgrid.set_downbeat" reason={other} onClick={() => void run("deck.beatgrid.set_downbeat", { deck })}>Downbeat</DeckButton>
      <DeckButton label={`Tap the grid tempo, deck ${letter}`} command="deck.beatgrid.tap" reason={other} onClick={() => void run("deck.beatgrid.tap", { deck })}>Tap</DeckButton>
      <DeckButton label={`Halve the grid tempo, deck ${letter}`} command="deck.beatgrid.scale" reason={other} onClick={() => void run("deck.beatgrid.scale", { deck, factor: 0.5 })}>÷2</DeckButton>
      <DeckButton label={`Double the grid tempo, deck ${letter}`} command="deck.beatgrid.scale" reason={other} onClick={() => void run("deck.beatgrid.scale", { deck, factor: 2 })}>×2</DeckButton>
      <DeckButton label={`Reset the grid to the analysis, deck ${letter}`} command="deck.beatgrid.reset" reason={other} onClick={() => void run("deck.beatgrid.reset", { deck })}>Reset</DeckButton>
      <DeckButton
        label={locked ? `Unlock the grid, deck ${letter}` : `Lock the grid, deck ${letter}`}
        command="track.grid.lock"
        pressed={locked}
        reason={lockReason}
        onClick={() => { if (uid) void run("track.grid.lock", { track: uid, locked: !locked }); }}
      >
        <Icon name={locked ? "lock" : "unlock"} size={14} />
      </DeckButton>
    </div>
  );
}

const hex = (rgb: string): string | null => {
  const parts = /rgba?\(([^)]+)\)/.exec(rgb)?.[1]?.split(/[\s,/]+/).filter(Boolean).slice(0, 3).map(Number);
  return parts && parts.length === 3 ? `#${parts.map((part) => Math.round(part).toString(16).padStart(2, "0")).join("")}` : null;
};

/** The source beat at `seconds` on a grid (the inverse of `beatTime`), for a memory cue's `position_beats`. */
function beatAt(grid: BeatGrid, seconds: number): number {
  const beats = grid.beats;
  if (beats.length < 2) return ((seconds - (beats[0] ?? 0)) * grid.bpm) / 60;
  let at = 0;
  while (at < beats.length - 2 && beats[at + 1]! <= seconds) at += 1;
  return at + (seconds - beats[at]!) / (beats[at + 1]! - beats[at]!);
}

function CueRow({ cue, label, at, colours, onChange, onJump, onDelete, letter }: {
  cue: StoredCue; label: string; at: string; colours: readonly string[]; letter: string;
  onChange: (change: Partial<Pick<StoredCue, "name" | "colour">>) => void; onJump?: () => void; onDelete?: () => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft !== null && draft.trim() !== cue.name) onChange({ name: draft.trim().slice(0, 64) });
    setDraft(null);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") { event.preventDefault(); commit(); }
    else if (event.key === "Escape") { event.preventDefault(); setDraft(null); }
  };
  return (
    <li className="deck-cue-row">
      <span className="deck-cue-kind">{label}</span>
      <span className="deck-num deck-cue-at">{at}</span>
      <input
        className="studio-input deck-cue-name"
        aria-label={`Name of ${label}, deck ${letter}`}
        placeholder="Name"
        maxLength={64}
        value={draft ?? cue.name}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={onKeyDown}
      />
      <span className="deck-swatches" role="radiogroup" aria-label={`Colour of ${label}, deck ${letter}`}>
        <button type="button" role="radio" aria-checked={cue.colour === null} className="deck-swatch deck-swatch-none" aria-label="Default colour" onClick={() => onChange({ colour: null })}>
          <Icon name="x" size={10} />
        </button>
        {colours.map((colour, index) => (
          <button
            key={colour}
            type="button"
            role="radio"
            aria-checked={cue.colour === colour}
            className="deck-swatch"
            style={{ "--swatch": colour } as CSSProperties}
            aria-label={`Colour ${index + 1}`}
            onClick={() => onChange({ colour })}
          >
            {cue.colour === colour ? <Icon name="check" size={10} /> : null}
          </button>
        ))}
      </span>
      {onJump ? <DeckButton className="deck-cue-act" label={`Jump to ${label}, deck ${letter}`} command="deck.seek" onClick={onJump}><Icon name="right" size={12} /></DeckButton> : null}
      {onDelete ? <DeckButton className="deck-cue-act" label={`Delete ${label}, deck ${letter}`} command="track.cues.put" onClick={onDelete}><Icon name="x" size={12} /></DeckButton> : null}
    </li>
  );
}

/** Studio: name and colour hot cues, saved loops and memory cues; add and remove memory cues. Saved with `cues_put`. */
export function CueEditor({ deck, slot, stored }: { deck: DeckId; slot: DeckSlot; stored: Loadable<StoredTrack> }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const palette = usePalette();
  const letter = DECK_LETTER[deck]!;
  const colours = palette.cues.map(hex).filter((value): value is string => value !== null);
  const uid: Uid | null = slot.trackUid;

  if (!uid) return <p className="deck-note">This song is not in the library, so its cues cannot be named.</p>;
  if (stored.state === "pending" || stored.state === "idle") return <p className="deck-note" role="status">Reading saved cues…</p>;
  if (stored.state === "failed") return <p className="deck-note deck-note-failed" role="alert">Library: saved cues could not be read. {stored.message}</p>;

  const cues = stored.value.cues;
  const put = (next: readonly StoredCue[]) => {
    const document: TrackCues = { track: uid, cues: next };
    void run("track.cues.put", { cues: document });
  };
  const change = (target: StoredCue, delta: Partial<Pick<StoredCue, "name" | "colour">>) => put(cues.map((cue) => (cue.uid === target.uid ? { ...cue, ...delta } : cue)));
  const addMemory = () => {
    const seconds = studio.livePosition(deck);
    put([...cues, {
      uid: newUid(), kind: "memory", name: "", colour: null, position_ms: Math.round(seconds * 1000),
      position_beats: slot.grid ? Math.round(beatAt(slot.grid, seconds) * 1000) / 1000 : null, loop: null, active_loop: false,
    }]);
  };
  const order = { cue: 0, hot: 1, loop: 2, memory: 3 } as const;
  const rows = [...cues].filter((cue) => cue.kind !== "cue").sort((a, b) => order[a.kind] - order[b.kind] || (a.index ?? 0) - (b.index ?? 0) || a.position_ms - b.position_ms);
  const labelOf = (cue: StoredCue) => (cue.kind === "hot" ? `Hot cue ${cue.index}` : cue.kind === "loop" ? `Saved loop ${cue.index}` : `Memory cue${cue.name ? ` ${cue.name}` : ""}`);

  return (
    <section className="deck-cues" aria-label={`Cue names and colours, deck ${letter}`}>
      <div className="deck-cues-head">
        <span className="deck-strip-label">Cues</span>
        <DeckButton label={`Add a memory cue here, deck ${letter}`} command="track.cues.put" onClick={addMemory}>
          <Icon name="plus" size={14} /> Memory cue
        </DeckButton>
      </div>
      {rows.length === 0 ? (
        <p className="deck-note">No saved cues yet: set a hot cue with a pad, or add a memory cue.</p>
      ) : (
        <ul className="deck-cue-list">
          {rows.map((cue) => (
            <CueRow
              key={cue.uid}
              cue={cue}
              label={labelOf(cue)}
              at={formatClock(cue.position_ms / 1000)}
              colours={colours}
              letter={letter}
              onChange={(delta) => change(cue, delta)}
              {...(cue.kind === "memory" ? {
                onJump: () => void run("deck.seek", { deck, to: { ms: cue.position_ms } }),
                onDelete: () => put(cues.filter((one) => one.uid !== cue.uid)),
              } : {})}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

/** Studio: the cue editor toggle and "Open in editor". */
export function TrackTools({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const run = useDeckRun(deck);
  const [view, setView] = useDeckView(deck);
  const letter = DECK_LETTER[deck];
  const uid = slot.trackUid;
  return (
    <>
      <DeckButton label={view.cueEditor ? `Close cue names, deck ${letter}` : `Name and colour cues, deck ${letter}`} pressed={view.cueEditor} onClick={() => setView({ cueEditor: !view.cueEditor })}>
        Cues
      </DeckButton>
      <DeckButton
        label={`Open deck ${letter}'s track in the editor`}
        command="view.editor"
        reason={uid ? null : "This song is not in the library"}
        onClick={() => { if (uid) void run("view.editor", { track: uid, ...(slot.edit?.uid ? { edit: slot.edit.uid } : {}) }); }}
      >
        Edit
      </DeckButton>
    </>
  );
}
