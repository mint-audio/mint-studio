import { HoldButton, trackColourVar } from "@mint-studio/ui";
import { useState, type CSSProperties, type KeyboardEvent } from "react";
import type { DeckId, BeatGrid } from "../../bridge/engine";
import type { StoredCue, TrackCues, Uid } from "../../bridge/library";
import { newUid } from "../../bridge/uid";
import { historyHint } from "../../commands/keymap";
import { commandSpec } from "../../commands/registry";
import { DECK_LETTER, formatClock } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices } from "../../services";
import { useHint } from "../../shell/hints";
import type { DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { CUE_COLOURS, cueColourName } from "./deckModel";
import { useDeckView } from "./deckView";
import type { Loadable, StoredTrack } from "./useDeckData";
import { useDeckRun } from "./useDeckData";

/** Why grid editing is off, or null: no grid, a locked grid, an engine without grid edits; with an edit list only shift works. */
function gridReasons(slot: DeckSlot, locked: boolean, supported: boolean): { readonly shift: string | null; readonly other: string | null } {
  const base = !supported ? "This engine does not edit beat grids" : !slot.grid ? "No beat grid on this deck: analyse the track first" : locked ? "Grid is locked: unlock it to edit" : null;
  return { shift: base, other: base ?? (slot.edit ? "An edit list is playing: only shifting the grid works" : null) };
}

/**
 * Studio's grid editor (DESIGN.md, Deck), behind the "Grid" toggle so it is never live beside the performance controls: shift in ms,
 * downbeat, tap, halve, double, reset, lock and undo, under a "Grid" caption. Each change goes to the engine; the shell saves the deck's
 * grid to the library on change, and the hint bar says so. Undo is the app's (Ctrl+Z), which reverts the engine edit.
 */
export function GridStrip({ deck, slot, stored }: { deck: DeckId; slot: DeckSlot; stored: Loadable<StoredTrack> }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const [, setView] = useDeckView(deck);
  const say = useHint();
  const letter = DECK_LETTER[deck];
  const locked = stored.state === "ready" && (stored.value.grid?.locked ?? stored.value.track?.flags.grid_locked ?? false);
  const { shift, other } = gridReasons(slot, locked, studio.has("beatgrid_edit"));
  const uid = slot.trackUid;
  const lockReason = !uid ? "This song is not in the library, so its grid cannot be locked" : !slot.grid && !locked ? "No beat grid to lock" : null;
  // The hint promises Ctrl+Z only for a command the app can undo (the registry's `undoable`): a reset cannot be undone, so it says so.
  const edit = (command: string, params: Readonly<Record<string, unknown>>, what: string) => {
    void run(command, { deck, ...params }).then((response) => {
      if (!response.ok) return;
      const undo = commandSpec(command)?.undoable ? ". Ctrl+Z undoes it" : ". This cannot be undone";
      say(`Grid ${what} on deck ${letter}${uid ? ", saved to the track" : ""}${undo}`);
    });
  };
  // Undo says what it undid (or why nothing was), so the hint bar no longer offers the change it just reverted.
  const undo = () => {
    void run("app.undo").then((response) => {
      if (!response.ok) {
        if (response.error.code === "failed" && response.error.domain === "engine") say(response.error.message);
        return;
      }
      say(historyHint("app.undo", response) ?? "Undone");
    });
  };
  const nudge = (ms: number) => (
    <DeckButton
      key={ms}
      className="deck-grid-nudge"
      label={`Shift grid ${ms > 0 ? "later" : "earlier"} ${Math.abs(ms)} ms, deck ${letter}`}
      command="deck.beatgrid.shift"
      params={{ deck, ms }}
      reason={shift}
      onClick={() => edit("deck.beatgrid.shift", { ms }, `shifted ${ms > 0 ? "later" : "earlier"} ${Math.abs(ms)} ms`)}
    >
      {ms > 0 ? "+" : "−"}{Math.abs(ms)} ms
    </DeckButton>
  );
  return (
    <section className="deck-editor deck-grid" aria-label={`Beat grid editor, deck ${letter}`}>
      <div className="deck-editor-head">
        <span className="deck-strip-label">Grid</span>
        <span className="deck-editor-note">{shift ?? other ?? (locked ? "Locked" : "Changes play at once and are saved to the track")}</span>
        <DeckButton label={`Undo the last change, deck ${letter}`} command="app.undo" onClick={undo}>Undo</DeckButton>
        <DeckButton className="deck-editor-done" label={`Done editing the grid, deck ${letter}`} onClick={() => setView({ editor: null })}>Done</DeckButton>
      </div>
      <div className="deck-editor-row">
        <div className="deck-cluster" role="group" aria-label={`Shift the grid, deck ${letter}`}>{nudge(-10)}{nudge(-1)}{nudge(1)}{nudge(10)}</div>
        <div className="deck-cluster" role="group" aria-label={`Grid tempo and downbeat, deck ${letter}`}>
          <DeckButton label={`Set the downbeat here, deck ${letter}`} command="deck.beatgrid.set_downbeat" params={{ deck }} reason={other} onClick={() => edit("deck.beatgrid.set_downbeat", {}, "downbeat set")}>Downbeat</DeckButton>
          <DeckButton label={`Tap the grid tempo, deck ${letter}`} command="deck.beatgrid.tap" params={{ deck }} reason={other} onClick={() => void run("deck.beatgrid.tap", { deck })}>Tap</DeckButton>
          <DeckButton label={`Halve the grid tempo, deck ${letter}`} command="deck.beatgrid.scale" params={{ deck, factor: 0.5 }} reason={other} onClick={() => edit("deck.beatgrid.scale", { factor: 0.5 }, "halved")}>BPM ÷2</DeckButton>
          <DeckButton label={`Double the grid tempo, deck ${letter}`} command="deck.beatgrid.scale" params={{ deck, factor: 2 }} reason={other} onClick={() => edit("deck.beatgrid.scale", { factor: 2 }, "doubled")}>BPM ×2</DeckButton>
          <ResetButton deck={deck} reason={other} onReset={() => edit("deck.beatgrid.reset", {}, "reset to the analysis")} />
        </div>
        <DeckButton
          className="deck-grid-lock"
          label={locked ? `Unlock the grid, deck ${letter}` : `Lock the grid, deck ${letter}`}
          command="track.grid.lock"
          pressed={locked}
          reason={lockReason}
          onClick={() => {
            if (!uid) return;
            void run("track.grid.lock", { track: uid, locked: !locked }).then((response) => { if (response.ok) say(`Grid ${locked ? "unlocked" : "locked"} on deck ${letter}`); });
          }}
        >
          <Icon name={locked ? "lock" : "unlock"} size={14} /> {locked ? "Locked" : "Lock"}
        </DeckButton>
      </div>
    </section>
  );
}

/**
 * Reset throws away every edit of the grid and cannot be undone (the registry marks `deck.beatgrid.reset` not undoable), so it acts only
 * after a hold (DESIGN.md, Hold to confirm); a short press says so in the hint bar.
 */
function ResetButton({ deck, reason, onReset }: { deck: DeckId; reason: string | null; onReset: () => void }) {
  const say = useHint();
  const letter = DECK_LETTER[deck];
  const label = `Reset the grid to the analysis, deck ${letter}`;
  if (reason) return <DeckButton label={label} command="deck.beatgrid.reset" params={{ deck }} reason={reason}>Reset</DeckButton>;
  return (
    <HoldButton
      required
      className="studio-button deck-button"
      aria-label={label}
      data-hint={`Hold to reset the grid of deck ${letter} to the analysis: this cannot be undone`}
      data-command="deck.beatgrid.reset"
      data-command-params={JSON.stringify({ deck })}
      onConfirm={onReset}
      onCancel={() => say(`Hold Reset to put deck ${letter}'s grid back to the analysis: this cannot be undone`)}
    >
      Reset
    </HoldButton>
  );
}

/** The source beat at `seconds` on a grid (the inverse of `beatTime`), for a memory cue's `position_beats`. */
function beatAt(grid: BeatGrid, seconds: number): number {
  const beats = grid.beats;
  if (beats.length < 2) return ((seconds - (beats[0] ?? 0)) * grid.bpm) / 60;
  let at = 0;
  while (at < beats.length - 2 && beats[at + 1]! <= seconds) at += 1;
  return at + (seconds - beats[at]!) / (beats[at + 1]! - beats[at]!);
}

function CueRow({ cue, label, at, onChange, onJump, onDelete, letter }: {
  cue: StoredCue; label: string; at: string; letter: string;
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
  const current = cueColourName(cue.colour);
  const other = cue.colour !== null && current === null;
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
        <button type="button" role="radio" aria-checked={cue.colour === null} className="deck-swatch deck-swatch-none" aria-label="Default colour" title="Default colour" onClick={() => onChange({ colour: null })}>
          {cue.colour === null ? <Icon name="check" size={10} /> : null}
        </button>
        {CUE_COLOURS.map(({ colour, name, rgb }) => (
          <button
            key={colour}
            type="button"
            role="radio"
            aria-checked={current === colour}
            className="deck-swatch"
            style={{ "--swatch": trackColourVar(colour) } as CSSProperties}
            aria-label={name}
            title={name}
            onClick={() => onChange({ colour: rgb })}
          >
            {current === colour ? <Icon name="check" size={10} /> : null}
          </button>
        ))}
        {other ? <span className="deck-swatch-other" role="img" aria-label={`Imported colour ${cue.colour}`} title={`Imported colour ${cue.colour}`} style={{ "--swatch": cue.colour } as CSSProperties} /> : null}
      </span>
      {onJump ? <DeckButton className="deck-cue-act" label={`Jump to ${label}, deck ${letter}`} command="deck.seek" onClick={onJump}><Icon name="right" size={12} /></DeckButton> : null}
      {onDelete ? <DeckButton className="deck-cue-act" label={`Delete ${label}, deck ${letter}`} command="track.cues.put" onClick={onDelete}><Icon name="x" size={12} /></DeckButton> : null}
    </li>
  );
}

/**
 * Studio: name and colour hot cues, saved loops and memory cues; add and remove memory cues. Saved with `cues_put`. It takes the place of
 * the pads and controls while open, so the deck keeps its size.
 */
export function CueEditor({ deck, slot, stored }: { deck: DeckId; slot: DeckSlot; stored: Loadable<StoredTrack> }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const [, setView] = useDeckView(deck);
  const letter = DECK_LETTER[deck]!;
  const uid: Uid | null = slot.trackUid;
  const cues = stored.state === "ready" ? stored.value.cues : [];

  const put = (next: readonly StoredCue[]) => {
    if (!uid) return;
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

  const body = () => {
    if (!uid) return <p className="deck-note">This song is not in the library, so its cues cannot be named.</p>;
    if (stored.state === "pending" || stored.state === "idle") return <p className="deck-note" role="status">Reading saved cues…</p>;
    if (stored.state === "failed") return <p className="deck-note deck-note-failed" role="alert">Library: saved cues could not be read. {stored.message}</p>;
    if (rows.length === 0) return <p className="deck-note">No saved cues yet: set a hot cue with a pad, or add a memory cue.</p>;
    return (
      <ul className="deck-cue-list">
        {rows.map((cue) => (
          <CueRow
            key={cue.uid}
            cue={cue}
            label={labelOf(cue)}
            at={formatClock(cue.position_ms / 1000)}
            letter={letter}
            onChange={(delta) => change(cue, delta)}
            {...(cue.kind === "memory" ? {
              onJump: () => void run("deck.seek", { deck, to: { ms: cue.position_ms } }),
              onDelete: () => put(cues.filter((one) => one.uid !== cue.uid)),
            } : {})}
          />
        ))}
      </ul>
    );
  };

  return (
    <section className="deck-editor deck-cues" aria-label={`Cue names and colours, deck ${letter}`}>
      <div className="deck-editor-head">
        <span className="deck-strip-label">Cues</span>
        <span className="deck-editor-note">Names and colours are saved to the track</span>
        <DeckButton label={`Add a memory cue here, deck ${letter}`} command="track.cues.put" reason={uid && stored.state === "ready" ? null : "Saved cues are not available"} onClick={addMemory}>
          <Icon name="plus" size={14} /> Memory cue
        </DeckButton>
        <DeckButton className="deck-editor-done" label={`Done naming cues, deck ${letter}`} onClick={() => setView({ editor: null })}>
          Done
        </DeckButton>
      </div>
      <div className="deck-editor-scroll">{body()}</div>
    </section>
  );
}

/** Studio's preparation tools, after the loop strip: the grid editor and the cue editor (each takes the pads' place) and "Open in editor". */
export function PrepTools({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const run = useDeckRun(deck);
  const [view, setView] = useDeckView(deck);
  const letter = DECK_LETTER[deck];
  const uid = slot.trackUid;
  const toggle = (editor: "cues" | "grid") => setView({ editor: view.editor === editor ? null : editor });
  return (
    <div className="deck-cluster deck-prep" role="group" aria-label={`Prepare, deck ${letter}`}>
      <DeckButton label={view.editor === "grid" ? `Close the grid editor, deck ${letter}` : `Edit the beat grid, deck ${letter}`} pressed={view.editor === "grid"} onClick={() => toggle("grid")}>
        Grid
      </DeckButton>
      <DeckButton label={view.editor === "cues" ? `Close cue names, deck ${letter}` : `Name and colour cues, deck ${letter}`} pressed={view.editor === "cues"} onClick={() => toggle("cues")}>
        Cues
      </DeckButton>
      <DeckButton
        label={`Open deck ${letter}'s track in the editor`}
        command="view.editor"
        reason={uid ? null : "This song is not in the library"}
        onClick={() => {
          if (!uid) return;
          void run("view.editor", { track: uid, ...(slot.edit?.uid ? { edit: slot.edit.uid } : {}) }).then((response) => {
            if (response.ok) void run("view.panel.open", { panel: "editor" });
          });
        }}
      >
        Edit
      </DeckButton>
    </div>
  );
}
