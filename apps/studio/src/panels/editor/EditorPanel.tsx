import { HoldButton, SegmentedControl, StateBlock } from "@mint-studio/ui";
import { useCallback, useEffect, useMemo, useState, type KeyboardEvent } from "react";
import type { ControlResponse } from "../../bridge/control";
import { EngineCommandError, type DeckId, type EditRegion } from "../../bridge/engine";
import type { EditList, Uid } from "../../bridge/library";
import { newUid } from "../../bridge/uid";
import { DECK_LETTER, formatTime } from "../../components/format";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import type { DeckEdit } from "../../state/studio";
import { audible } from "../../state/history";
import { useVisibleDecks } from "../../workspace/useProfile";
import { useStemSetup } from "../set/stemSetup";
import {
  barTime, blockAt, blockSpan, blocksOf, extendIntro, extendOutro, insertSource, lengthSeconds, move, moveTo, regionsOf, remove, removeSource, repeat,
  sameRegions, slice, sourceLabel, sourceSections, sourceSpans, spanText, split, timelineSections, totalBars, trim, unchanged, wholeTrack, type Block, type Outcome, type Span,
} from "./model";
import { RegionStrip } from "./RegionStrip";
import { commit, draftOf, editorStore, notify, redo, undo, unsaved, updateDraft, type Draft, type EditorState, type Target } from "./session";
import { SourceView } from "./SourceView";
import { useEditorSource, useFollowedDeck, useVersions, useWaveform, type EditorTrack, type Versions } from "./useEditorData";
import { VersionsBar } from "./Versions";

/** How long edits settle before they go to a silent deck (DESIGN.md, Track editor: Audition). */
export const APPLY_DEBOUNCE_MS = 150;

const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? "" : "s"}`;
const barsText = (span: Span) => (span.to - span.from === 1 ? `bar ${span.from + 1}` : `bars ${span.from + 1}–${span.to}`);

/**
 * What Cut, Delete, Duplicate and Repeat act on: the latest selection (source bars on the ruler, or timeline bars on the strip;
 * making one clears the other), else the region at the cursor.
 */
type OpTarget =
  | { readonly kind: "source"; readonly source: Span; readonly spans: readonly Span[] }
  | { readonly kind: "timeline"; readonly span: Span }
  | { readonly kind: "region"; readonly index: number; readonly span: Span; readonly block: Block };

/** The target as a short key and value for the toolbar chip (the full sentence is its title and the buttons' description). */
function targetParts(target: OpTarget | null): { readonly key: string; readonly value: string } {
  if (!target) return { key: "Selected", value: "Nothing" };
  const range = (span: Span) => (span.to - span.from === 1 ? `${span.from + 1}` : `${span.from + 1}–${span.to}`);
  switch (target.kind) {
    case "source": {
      const where = target.spans.length === 0 ? ", not in the edit" : target.spans.length === 1 ? ` → timeline ${range(target.spans[0]!)}` : `, ${target.spans.length} places`;
      return { key: target.source.to - target.source.from === 1 ? "Source bar" : "Source bars", value: `${range(target.source)}${where}` };
    }
    case "timeline":
      return { key: target.span.to - target.span.from === 1 ? "Timeline bar" : "Timeline bars", value: range(target.span) };
    case "region":
      return { key: `Region ${target.index + 1} at cursor`, value: barsText({ from: target.block.start, to: target.block.start + target.block.bars }) };
  }
}

function targetText(target: OpTarget | null): string {
  if (!target) return "Nothing to act on";
  switch (target.kind) {
    case "source": {
      const where = target.spans.length === 0 ? "not in the edit" : target.spans.length === 1 ? `timeline ${barsText(target.spans[0]!)}` : `${target.spans.length} places in the edit`;
      return `Source ${barsText(target.source)} (${where})`;
    }
    case "timeline":
      return `Timeline ${barsText(target.span)}`;
    case "region":
      return `Region ${target.index + 1}, source ${barsText({ from: target.block.start, to: target.block.start + target.block.bars })}`;
  }
}
/** What a timeline selection plays, or where the cursor is: said on the status line when either settles. */
function timelineText(blocks: readonly Block[], cursor: number, selection: Span | null): string {
  const total = totalBars(blocks);
  if (selection) {
    const pieces = slice(blocks, selection);
    const source = pieces.length === 1 ? ` (source ${sourceLabel(pieces[0]!)})` : "";
    return `Timeline ${spanText(selection)} selected, ${plural(selection.to - selection.from, "bar")}${source}.`;
  }
  const at = Math.min(cursor, total - 1);
  return `Cursor at timeline bar ${at + 1} of ${total}, region ${blockAt(blocks, at) + 1} of ${blocks.length}.`;
}

function sourceText(blocks: readonly Block[], selection: Span): string {
  const spans = sourceSpans(blocks, selection);
  const where = spans.length === 0 ? ", not in the edit: Insert at cursor adds them" : spans.length === 1 ? ` (timeline ${spanText(spans[0]!)})` : `, in ${spans.length} places in the edit`;
  return `Source ${spanText(selection)} selected, ${plural(selection.to - selection.from, "bar")}${where}.`;
}

const NOTHING_TO_CUT = "Nothing selected to cut: drag across bars on the edit lane, Shift+arrows, or double-click a section. Split (Ctrl+K) cuts a region in two at the cursor.";
const NOTHING_CHANGED = "Nothing changed from the original: the regions play the whole track once, start to end.";

const failureText = (response: ControlResponse) =>
  response.ok ? "" : `${response.error.domain_code ?? response.error.code}: ${response.error.message}`;

function useEditorStore() {
  const { studio } = useServices();
  return editorStore(studio);
}

function NumberField({ label, value, onChange, max }: { label: string; value: number; onChange: (value: number) => void; max: number }) {
  return (
    <label className="editor-number">
      <span className="visually-hidden">{label}</span>
      <input
        className="studio-input"
        type="number"
        min={1}
        max={max}
        value={value}
        aria-label={label}
        onChange={(event) => {
          const next = Math.round(Number(event.target.value));
          if (Number.isFinite(next)) onChange(Math.max(1, Math.min(max, next)));
        }}
      />
    </label>
  );
}

/** Which deck the editor edits on: the visible decks, the focused one followed until one is picked. */
function DeckPicker({ current, following, onPick }: { current: DeckId | null; following: boolean; onPick: (deck: DeckId) => void }) {
  const decks = useVisibleDecks();
  const loaded = useStudio((state) => decks.map((deck) => (state.decks[deck].stage === "empty" ? "-" : "+")).join(""));
  return (
    <SegmentedControl
      label={following ? "Edit the track on deck (following the focused deck)" : "Edit the track on deck"}
      size="compact"
      value={current}
      onChange={onPick}
      options={decks.map((deck, at) => ({ value: deck, label: DECK_LETTER[deck], ariaLabel: `Deck ${DECK_LETTER[deck]}${loaded[at] === "-" ? ", empty" : ""}` }))}
    />
  );
}

/** The editor's frame: deck choice and the four states until a track with a grid is open. */
export function EditorPanel() {
  const store = useEditorStore();
  const target = useStore(store, (state) => state.target);
  const followed = useFollowedDeck();
  const source = useEditorSource(target);
  const stemSetup = useStemSetup();

  const deck = target === null ? followed : target.kind === "deck" ? target.deck : null;
  const pick = (next: DeckId) => store.update((state) => ({ ...state, target: { kind: "deck", deck: next } }));

  let body;
  switch (source.state) {
    case "empty":
      body = <StateBlock kind="empty" title="Load a track on a deck to edit it" detail="The editor cuts, repeats and reorders whole bars of the song on the chosen deck, or of a library track opened with Edit." />;
      break;
    case "pending":
      body = <StateBlock kind="pending" title={source.title} detail={source.detail} progress={source.progress} />;
      break;
    case "unavailable":
      body = <StateBlock kind="unavailable" title={source.title} detail={source.detail} />;
      break;
    case "failed":
      // The deck already says why it failed; without a stem model the one way on is Setup, so the editor offers only that.
      body = stemSetup.missing ? (
        <StateBlock kind="failed" title="No stem model installed">
          <button type="button" className="studio-button" onClick={stemSetup.open}>Open stem setup</button>
        </StateBlock>
      ) : (
        <StateBlock kind="failed" title={source.title} detail={source.detail}>
          <button type="button" className="studio-button" onClick={source.retry}>Retry</button>
        </StateBlock>
      );
      break;
    case "ready":
      body = <Editor key={source.track.track} track={source.track} target={target} />;
      break;
  }
  return (
    <PanelBody label="Track editor" className="editor-panel">
      {source.state === "ready" || target?.kind === "track" ? null : (
        <div className="editor-head editor-head-bare"><DeckPicker current={deck} following={target === null} onPick={pick} /></div>
      )}
      {body}
    </PanelBody>
  );
}

/** The WAV bit depths a render offers (docs/control.md, Offline render: 24 by default, 16 for older players). */
const RENDER_DEPTHS = [24, 16] as const;
type RenderDepth = (typeof RENDER_DEPTHS)[number];

/** The last render of this editor: running (the executor answers when the file is written), written, or failed. */
type RenderState =
  | { readonly state: "running"; readonly name: string; readonly path: string }
  | { readonly state: "done"; readonly name: string; readonly path: string; readonly seconds: number; readonly sampleRate: number; readonly bitDepth: number }
  | { readonly state: "failed"; readonly name: string; readonly message: string };

/** The file name at the end of a path, either separator. */
const fileName = (path: string) => path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);

interface ApplyFailure {
  readonly regions: readonly EditRegion[] | null;
  readonly code: string;
  readonly message: string;
}

/** The editor for one track: header, operations, source ruler and the region strip. */
function Editor({ track, target }: { track: EditorTrack; target: Target | null }) {
  const { studio, commands, system } = useServices();
  const store = useEditorStore();
  const draft = useStore(store, (state) => state.drafts[track.track]) ?? draftOf(store.get(), track.track);
  const notice = useStore(store, (state) => state.notice);
  const wave = useWaveform(track.hash);
  const { versions, reload } = useVersions(track.track);
  const opening = useStore(store, (state) => state.opening);
  const { bars } = track;
  const deck = track.deck;
  const playing = useStudio((state) => (deck === null ? false : state.decks[deck].transport.playing));
  const heard = useStudio((state) => deck !== null && state.decks[deck].transport.playing && audible(state.controls, deck));
  const deckAudible = (one: DeckId) => {
    const state = studio.state.get();
    return state.decks[one].transport.playing && audible(state.controls, one);
  };
  const [repeatTimes, setRepeatTimes] = useState(2);
  const [extendBars, setExtendBars] = useState(8);
  const [busy, setBusy] = useState(false);
  const [applyFailure, setApplyFailure] = useState<ApplyFailure | null>(null);
  const [renderDepth, setRenderDepth] = useState<RenderDepth>(24);
  const [rendering, setRendering] = useState<RenderState | null>(null);
  const [auditionDeck, setAuditionDeck] = useState<DeckId>(() => (studio.state.get().decks[1].transport.playing ? 2 : 1));
  const visible = useVisibleDecks();

  const fitted = useMemo<readonly Block[] | string>(() => (draft.regions === null ? wholeTrack(bars) : blocksOf(draft.regions, bars)), [draft.regions, bars]);
  const blocks = typeof fitted === "string" ? null : fitted;
  const total = blocks ? totalBars(blocks) : 0;
  const cursor = Math.min(draft.cursor, total);
  const selection = draft.selection && blocks && draft.selection.to <= total ? draft.selection : null;
  const activeIndex = blocks ? blockAt(blocks, Math.min(cursor, total - 1)) : -1;
  const sections = useMemo(() => (blocks ? timelineSections(blocks, sourceSections(track.sections, bars)) : []), [blocks, track.sections, bars]);

  // The status line is the editor's live region: every result and refusal is read out from there.
  const say = useCallback((text: string, tone: "info" | "refused" | "failed" = "info") => notify(store, { text, tone }), [store]);

  const change = (next: (draft: Draft) => Draft) => updateDraft(store, track.track, next);

  const run = (op: (blocks: readonly Block[]) => Outcome) => {
    if (!blocks) return say(typeof fitted === "string" ? fitted : "This version cannot be edited.", "refused");
    const outcome = op(blocks);
    if (!outcome.ok) return say(outcome.reason, "refused");
    change((current) => commit(current, {
      version: current.version, saved: current.saved, regions: regionsOf(outcome.blocks, bars), cursor: outcome.cursor, selection: outcome.selection,
    }));
    if (draft.sourceSelection) change((current) => ({ ...current, sourceSelection: null }));
    say(outcome.selection ? `${outcome.message} ${timelineText(outcome.blocks, outcome.cursor, outcome.selection)}` : outcome.message);
  };

  const sourceSelection = draft.sourceSelection;
  const acting: OpTarget | null = !blocks
    ? null
    : sourceSelection
      ? { kind: "source", source: sourceSelection, spans: sourceSpans(blocks, sourceSelection) }
      : selection
        ? { kind: "timeline", span: selection }
        : activeIndex >= 0
          ? { kind: "region", index: activeIndex, span: blockSpan(blocks, activeIndex), block: blocks[activeIndex]! }
          : null;
  const targetLabel = targetText(acting);
  const notInEdit = (source: Span): Outcome => ({ ok: false, reason: `Source ${barsText(source)} are not in the edit: use Insert at cursor to add them.` });
  /** Repeats the target `times` times; a source selection repeats where it first plays on the timeline. */
  const repeatTarget = (list: readonly Block[], times: number): Outcome => {
    if (!acting) return { ok: false, reason: "Select bars first." };
    if (acting.kind !== "source") return repeat(list, acting.span, times);
    const first = acting.spans[0];
    return first ? repeat(list, first, times) : notInEdit(acting.source);
  };
  const removeTarget = (list: readonly Block[]): Outcome => {
    if (!acting) return { ok: false, reason: "Select bars first." };
    return acting.kind === "source" ? removeSource(list, acting.source) : remove(list, acting.span);
  };
  const selected = acting !== null && acting.kind !== "region";
  const cutText = selected ? `Cut ${targetLabel.charAt(0).toLowerCase()}${targetLabel.slice(1)}` : "Select bars to cut";

  const ops = {
    split: () => run((list) => split(list, cursor)),
    cut: () => (selected ? run(removeTarget) : say(NOTHING_TO_CUT, "refused")),
    remove: () => run(removeTarget),
    duplicate: () => run((list) => repeatTarget(list, 1)),
    repeat: () => run((list) => repeatTarget(list, repeatTimes)),
    intro: () => run((list) => extendIntro(list, extendBars)),
    outro: () => run((list) => extendOutro(list, extendBars)),
    move: (by: -1 | 1) => run((list) => move(list, activeIndex, by)),
    trim: (edge: "start" | "end", by: number) => run((list) => trim(list, activeIndex, edge, by, bars)),
    insert: () => run((list) => insertSource(list, cursor, draft.sourceSelection ?? { from: 0, to: 0 })),
    undo: () => {
      const next = undo(draft);
      if (!next) return say("Nothing to undo in this editor session.", "refused");
      change(() => next);
      say("Undone.");
    },
    redo: () => {
      const next = redo(draft);
      if (!next) return say("Nothing to redo.", "refused");
      change(() => next);
      say("Redone.");
    },
  };

  /** Sends the working regions to the deck (`deck.edit.set`); a refusal stays on the status line with its code. */
  const apply = useCallback(async (): Promise<boolean> => {
    if (deck === null) return false;
    const regions = draftOf(store.get(), track.track).regions;
    try {
      await studio.run({ cmd: "deck.edit.set", deck, regions });
      setApplyFailure(null);
      updateDraft(store, track.track, (current) => (sameRegions(current.regions, regions) ? { ...current, pendingApply: false } : current));
      return true;
    } catch (error) {
      const failure = error instanceof EngineCommandError ? { code: error.code, message: error.message } : { code: "failed", message: String(error) };
      setApplyFailure({ regions, ...failure });
      say(`Deck ${DECK_LETTER[deck]} refused the edit (${failure.code}): ${failure.message}`, "failed");
      return false;
    }
  }, [deck, store, studio, track.track, say]);

  const deckHasTrack = useStudio((state) => deck !== null && state.decks[deck].stage === "ready" && state.decks[deck].trackUid === track.track);
  const failedHere = applyFailure !== null && applyFailure.regions === draft.regions;
  const fits = blocks !== null;
  useEffect(() => {
    if (!deckHasTrack || !draft.pendingApply || heard || failedHere || !fits) return;
    const timer = setTimeout(() => void apply(), APPLY_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [deckHasTrack, draft.pendingApply, draft.regions, heard, failedHere, fits, apply]);

  const staged = deckHasTrack && draft.pendingApply && heard;

  // A version `view.editor` named opens once the list is known.
  useEffect(() => {
    if (!opening || opening.track !== track.track || versions.state !== "ready") return;
    const version = versions.list.find((one) => one.uid === opening.edit);
    store.update((state) => ({ ...state, opening: null }));
    if (!version) return say("That version is not one of this track's.", "refused");
    change((current) => commit(current, { version: version.uid, regions: version.regions, saved: version.regions, cursor: 0, selection: null }));
    say(`Opened ${version.name}.`);
  }, [opening, versions, track.track]);

  const list = versions.state === "ready" ? versions.list : [];
  const current = list.find((one) => one.uid === draft.version);
  const noChanges = blocks !== null && unchanged(blocks, bars);

  // The deck names the edit it plays ("Edit: name" in its header) once it has taken these regions.
  const deckEdit = useStudio((state) => (deck === null ? null : state.decks[deck].edit));
  const isUnsaved = unsaved(draft);
  useEffect(() => {
    if (deck === null || !deckHasTrack || draft.pendingApply) return;
    const regions = draft.regions;
    const named: DeckEdit | null = regions === null
      ? null
      : current && !isUnsaved
        ? { uid: current.uid, name: current.name, regions }
        : { uid: null, name: current ? `${current.name} (unsaved)` : "Unsaved", regions };
    if (deckEdit === named || (deckEdit && named && deckEdit.uid === named.uid && deckEdit.name === named.name && sameRegions(deckEdit.regions, named.regions))) return;
    studio.state.update((state) => (state.decks[deck].trackUid === track.track
      ? { ...state, decks: { ...state.decks, [deck]: { ...state.decks[deck], edit: named } } }
      : state));
  }, [deck, deckHasTrack, draft.pendingApply, draft.regions, current, isUnsaved, deckEdit, studio, track.track]);

  const openVersion = (uid: Uid | null) => {
    const version = list.find((one) => one.uid === uid);
    const regions = version ? version.regions : null;
    change((now) => commit(now, { version: version?.uid ?? null, regions, saved: regions, cursor: 0, selection: null }));
    say(version ? `Opened ${version.name}: ${plural(version.regions.length, "region")}.` : "Opened Original: the track as it is.");
  };

  const put = async (edit: EditList, done: string): Promise<EditList | null> => {
    setBusy(true);
    const response = await commands.run("track.edit.put", { edit });
    setBusy(false);
    if (!response.ok) {
      say(`Library refused the version (${failureText(response)})`, "failed");
      return null;
    }
    reload();
    say(done);
    return response.result as EditList;
  };

  const workingRegions = (): readonly EditRegion[] => draft.regions ?? regionsOf(wholeTrack(bars), bars);
  const stamp = () => new Date().toISOString();

  const save = async () => {
    if (!current) return;
    if (noChanges) return say(NOTHING_CHANGED, "refused");
    const regions = workingRegions();
    const saved = await put({ ...current, regions, beats_per_bar: bars.perBar, updated_at: stamp() }, `Saved ${current.name}.`);
    if (saved) change((now) => ({ ...now, saved: regions }));
  };
  const saveAs = async (name: string) => {
    if (noChanges) return say(NOTHING_CHANGED, "refused");
    const regions = workingRegions();
    const edit: EditList = {
      uid: newUid(), track: track.track, name, position: list.length, beats_per_bar: bars.perBar, regions, created_at: stamp(), updated_at: stamp(),
    };
    const saved = await put(edit, `Saved as ${name}.`);
    if (saved) change((now) => ({ ...now, version: saved.uid, regions, saved: regions }));
  };
  const rename = async (name: string) => {
    if (current) await put({ ...current, name, updated_at: stamp() }, `Renamed to ${name}.`);
  };
  const deleteVersion = async () => {
    if (!current) return;
    setBusy(true);
    const response = await commands.run("track.edit.delete", { uid: current.uid });
    setBusy(false);
    if (!response.ok) return say(`Library could not delete ${current.name} (${failureText(response)})`, "failed");
    change((now) => ({ ...now, version: null, saved: null, past: [], future: [] }));
    reload();
    say(`Deleted ${current.name}. Its regions stay open, unsaved.`);
  };

  /** Asks where to write the open version, then renders it at the chosen bit depth; its progress and result have their own line. */
  const render = async () => {
    if (!current || rendering?.state === "running") return;
    const path = await system.pickSaveFile({
      title: `Render ${current.name} to a ${renderDepth}-bit WAV file`, defaultName: `${track.artist ? `${track.artist} - ` : ""}${track.title} (${current.name}).wav`,
      filters: [{ name: "WAV audio", extensions: ["wav"] }],
    });
    if (!path) return;
    const name = current.name;
    setRendering({ state: "running", name, path });
    const response = await commands.run("export.track", { track: track.track, edit: current.uid, path, bit_depth: renderDepth });
    if (!response.ok) return setRendering({ state: "failed", name, message: failureText(response) });
    const report = response.result as { readonly path: string; readonly seconds: number; readonly sample_rate: number; readonly bit_depth: number };
    setRendering({ state: "done", name, path: report.path, seconds: report.seconds, sampleRate: report.sample_rate, bitDepth: report.bit_depth });
  };

  const play = async () => {
    if (deck === null) return say("Load the track on a deck to audition it.", "refused");
    if (playing) {
      await commands.run("deck.pause", { deck });
      return;
    }
    if (draft.pendingApply && !(await apply())) return;
    const start = acting?.kind === "source" ? acting.spans[0]?.from : selection?.from;
    const from = Math.min(start ?? cursor, Math.max(0, total - 1));
    const edited = draft.regions !== null;
    const sought = await commands.run("deck.seek", edited
      ? { deck, to: { beat: from * bars.perBar }, timeline: true }
      : { deck, to: { beat: bars.first + from * bars.perBar } });
    if (!sought.ok) return say(`Deck ${DECK_LETTER[deck]} did not seek (${failureText(sought)})`, "failed");
    const response = await commands.run("deck.play", { deck });
    if (!response.ok) say(`Deck ${DECK_LETTER[deck]} did not play (${failureText(response)})`, "failed");
  };

  const audition = async () => {
    const response = await commands.run("deck.load", { deck: auditionDeck, track: track.track });
    if (!response.ok) return say(`Deck ${DECK_LETTER[auditionDeck]} could not load the track (${failureText(response)})`, "failed");
    change((now) => ({ ...now, pendingApply: now.regions !== null }));
    store.update((state) => ({ ...state, target: { kind: "deck", deck: auditionDeck } }));
    say(`Loaded on deck ${DECK_LETTER[auditionDeck]} for audition.`);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.defaultPrevented) return;
    const element = event.target as HTMLElement;
    if (element.closest("input, select, textarea, form")) return;
    const primary = event.ctrlKey || event.metaKey;
    const inStrip = element.getAttribute("role") === "listbox";
    const onTimeline = inStrip || element.getAttribute("role") === "slider";
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    let handled = true;
    if (primary && key === "z") (event.shiftKey ? ops.redo : ops.undo)();
    else if (primary && key === "y") ops.redo();
    else if (primary && key === "x") ops.cut();
    else if (primary && key === "k") ops.split();
    else if (primary && key === "d") ops.duplicate();
    else if (primary && key === "e") ops.repeat();
    else if (primary && key === "i") ops.insert();
    else if (primary && key === "s") void save();
    else if (inStrip && (key === "Delete" || key === "Backspace")) ops.remove();
    else if (inStrip && event.altKey && key === "ArrowLeft") ops.move(-1);
    else if (inStrip && event.altKey && key === "ArrowRight") ops.move(1);
    else if (inStrip && !primary && event.code === "BracketLeft") ops.trim(event.shiftKey ? "end" : "start", -1);
    else if (inStrip && !primary && event.code === "BracketRight") ops.trim(event.shiftKey ? "end" : "start", 1);
    else if (onTimeline && key === " ") void play();
    else handled = false;
    if (handled) event.preventDefault();
  };

  const barSeconds = barTime(bars, bars.count) - barTime(bars, 0);
  const editSeconds = blocks ? lengthSeconds(blocks, bars) : 0;
  const delta = total - bars.count;
  const canEdit = blocks !== null;
  const followedTarget = target === null;

  return (
    <div className="editor" onKeyDown={onKeyDown}>
      <header className="editor-head">
        {deck === null ? (
          <span className="studio-badge editor-badge-muted" title="Opened from the library; load it on a deck to audition">Library track</span>
        ) : (
          <DeckPicker current={deck} following={followedTarget} onPick={(next) => store.update((state) => ({ ...state, target: { kind: "deck", deck: next } }))} />
        )}
        <div className="editor-title" title={`${track.title}${track.artist ? ` — ${track.artist}` : ""}`}>
          <strong>{track.title}</strong>
          {track.artist ? <span>{track.artist}</span> : null}
        </div>
        <VersionsBar
          versions={versions}
          open={draft.version}
          unsaved={unsaved(draft)}
          noChanges={noChanges}
          perBar={bars.perBar}
          busy={busy}
          onOpen={openVersion}
          onSave={() => void save()}
          onSaveAs={(name) => void saveAs(name)}
          onRename={(name) => void rename(name)}
          onDelete={() => void deleteVersion()}
          onRetry={reload}
        />
        <span className="editor-render">
          <select className="studio-input" aria-label="Render format" value={renderDepth} onChange={(event) => setRenderDepth(Number(event.target.value) as RenderDepth)}
            title="WAV bit depth: 24-bit keeps the headroom; 16-bit plays on older players">
            {RENDER_DEPTHS.map((depth) => <option key={depth} value={depth}>WAV {depth}-bit</option>)}
          </select>
          <button
            type="button"
            className="studio-button"
            disabled={!current || unsaved(draft) || rendering?.state === "running"}
            aria-busy={rendering?.state === "running" || undefined}
            onClick={() => void render()}
            title={!current ? "Save the edit as a version first, then render it" : unsaved(draft) ? "Save the changes first, then render" : `Render the open version to a ${renderDepth}-bit WAV file`}
          >
            {rendering?.state === "running" ? "Rendering…" : "Render to file…"}
          </button>
        </span>
      </header>

      <div className="editor-tools" role="toolbar" aria-label="Edit operations">
        {deck === null ? (
          <div className="editor-tool-group">
            <label className="editor-inline">
              <span>Audition on</span>
              <select className="studio-input" value={auditionDeck} onChange={(event) => setAuditionDeck(Number(event.target.value) as DeckId)}>
                {visible.map((one) => <option key={one} value={one}>Deck {DECK_LETTER[one]}</option>)}
              </select>
            </label>
            <HoldButton required={deckAudible(auditionDeck)} className="studio-button studio-button-primary" onConfirm={() => void audition()}>
              Load to audition
            </HoldButton>
          </div>
        ) : null}
        <div className="editor-tool-group" aria-label="Cut and copy">
          <button type="button" className="studio-button" disabled={!canEdit} onClick={ops.split} aria-keyshortcuts="Control+K" title={`Split the region at timeline bar ${cursor + 1} (Ctrl+K)`}>Split</button>
          <button type="button" className="studio-button" disabled={!canEdit} onClick={ops.cut} aria-keyshortcuts="Control+X" aria-describedby={selected ? "editor-target" : "editor-cut-need"} title={`${cutText} (Ctrl+X)`}>Cut</button>
          <button type="button" className="studio-button" disabled={!canEdit} onClick={ops.remove} aria-keyshortcuts="Delete" aria-describedby="editor-target" title={`Delete ${targetLabel.charAt(0).toLowerCase()}${targetLabel.slice(1)} (Delete)`}>Delete</button>
          <button type="button" className="studio-button" disabled={!canEdit} onClick={ops.duplicate} aria-keyshortcuts="Control+D" aria-describedby="editor-target" title={`Duplicate ${targetLabel.charAt(0).toLowerCase()}${targetLabel.slice(1)} (Ctrl+D)`}>Duplicate</button>
        </div>
        <div className="editor-tool-group" aria-label="Repeat">
          <button type="button" className="studio-button" disabled={!canEdit} onClick={ops.repeat} aria-keyshortcuts="Control+E" title="Repeat the selection (Ctrl+E)">Repeat</button>
          <span className="editor-times" aria-hidden="true">×</span>
          <NumberField label="Repeat count" value={repeatTimes} max={16} onChange={setRepeatTimes} />
        </div>
        <div className="editor-tool-group" aria-label="Extend">
          <NumberField label="Bars to extend by" value={extendBars} max={64} onChange={setExtendBars} />
          <span className="editor-unit" aria-hidden="true">bars</span>
          <button type="button" className="studio-button" disabled={!canEdit} onClick={ops.intro} aria-label={`Extend intro by ${plural(extendBars, "bar")}`}>+ Intro</button>
          <button type="button" className="studio-button" disabled={!canEdit} onClick={ops.outro} aria-label={`Extend outro by ${plural(extendBars, "bar")}`}>+ Outro</button>
        </div>
        <div className="editor-tool-group" aria-label="Region">
          <button type="button" className="studio-button editor-icon-button" disabled={!canEdit} onClick={() => ops.move(-1)} aria-label="Move region left" aria-keyshortcuts="Alt+ArrowLeft" title="Move region left (Alt+←)">◂</button>
          <button type="button" className="studio-button editor-icon-button" disabled={!canEdit} onClick={() => ops.move(1)} aria-label="Move region right" aria-keyshortcuts="Alt+ArrowRight" title="Move region right (Alt+→)">▸</button>
          <span className="editor-trim" aria-hidden="true">Start</span>
          <button type="button" className="studio-button editor-icon-button" disabled={!canEdit} onClick={() => ops.trim("start", -1)} aria-label="Start one bar earlier" aria-keyshortcuts="[" title="Start one bar earlier ([)">−</button>
          <button type="button" className="studio-button editor-icon-button" disabled={!canEdit} onClick={() => ops.trim("start", 1)} aria-label="Start one bar later" aria-keyshortcuts="]" title="Start one bar later (])">+</button>
          <span className="editor-trim" aria-hidden="true">End</span>
          <button type="button" className="studio-button editor-icon-button" disabled={!canEdit} onClick={() => ops.trim("end", -1)} aria-label="End one bar earlier" aria-keyshortcuts="Shift+[" title="End one bar earlier (Shift+[)">−</button>
          <button type="button" className="studio-button editor-icon-button" disabled={!canEdit} onClick={() => ops.trim("end", 1)} aria-label="End one bar later" aria-keyshortcuts="Shift+]" title="End one bar later (Shift+])">+</button>
        </div>
      </div>

      <div className="editor-lane-head">
        <span className="section-label">Source</span>
        <span className="editor-figures" title={`Bars 1–${bars.count} span ${formatTime(barSeconds)} of the ${formatTime(track.duration)} track`}>
          {plural(bars.count, "bar")} · {formatTime(track.duration)} · {Math.round(bars.bpm * 10) / 10} BPM · {bars.perBar}/4
        </span>
        <WaveLegend wave={wave.state} hash={track.hash} />
        <span className="editor-spacer" />
        <span className="editor-figures">
          {sourceSelection ? `Bars ${sourceSelection.from + 1}–${sourceSelection.to} selected` : `Bar ${Math.min(draft.source, bars.count - 1) + 1}`}
        </span>
        <button type="button" className="studio-button" disabled={!canEdit || !sourceSelection} onClick={ops.insert} aria-keyshortcuts="Control+I" title="Insert the selected source bars at the timeline cursor (Enter on the ruler, Ctrl+I)">
          Insert at cursor
        </button>
      </div>
      <SourceView
        track={track}
        blocks={blocks}
        active={blocks && activeIndex >= 0 ? blocks[activeIndex]! : null}
        wave={wave}
        cursor={draft.source}
        selection={sourceSelection}
        onChange={(next, picked, announce) => {
          change((now) => ({ ...now, source: next, sourceSelection: picked, selection: picked ? null : now.selection }));
          if (announce && picked && blocks) say(sourceText(blocks, picked));
        }}
        onInsert={ops.insert}
      />

      {/* The edit lane and the status line stay in view at the panel's foot, so a short panel scrolls the source, never an edit's result. */}
      <div className="editor-edit">
        <div className="editor-lane-head">
          <span className="section-label">Edit</span>
          {blocks ? (
            <span className="editor-figures editor-result">
              <strong>{formatTime(editSeconds)}</strong> · {plural(total, "bar")} · {plural(blocks.length, "region")}
              {delta !== 0 ? <span className="editor-delta"> ({delta > 0 ? "+" : "−"}{plural(Math.abs(delta), "bar")})</span> : null}
              {noChanges && draft.regions !== null ? <span> · unchanged</span> : null}
            </span>
          ) : null}
          <span className="editor-spacer" />
          <span className="editor-target" data-kind={acting?.kind} title={`Cut, Delete, Duplicate and Repeat act on: ${targetLabel}`}>
            <span className="editor-target-key" aria-hidden="true">{targetParts(acting).key}</span>
            <span className="editor-target-value" aria-hidden="true">{targetParts(acting).value}</span>
            <span className="visually-hidden" id="editor-target">{targetLabel}</span>
            <span className="visually-hidden" id="editor-cut-need">Select bars to cut</span>
          </span>
          {deck === null ? null : (
            <button type="button" className="studio-button studio-button-primary editor-play" aria-keyshortcuts="Space" onClick={() => void play()} disabled={!deckHasTrack || !canEdit}>
              <Icon name={playing ? "pause" : "play"} size={14} />
              {playing ? "Stop" : selection || acting?.kind === "source" ? "Play selection" : "Play from cursor"}
            </button>
          )}
          <span className="editor-history">
            <button type="button" className="studio-button studio-button-ghost" disabled={draft.past.length === 0} onClick={ops.undo} aria-keyshortcuts="Control+Z" title="Undo (Ctrl+Z)">Undo</button>
            <button type="button" className="studio-button studio-button-ghost" disabled={draft.future.length === 0} onClick={ops.redo} aria-keyshortcuts="Control+Shift+Z" title="Redo (Ctrl+Shift+Z)">Redo</button>
          </span>
          <ApplyState deck={deck} hasTrack={deckHasTrack} staged={staged} pending={draft.pendingApply} failed={failedHere} onApply={() => void apply()} />
        </div>
        {blocks ? (
          <RegionStrip
            track={track}
            blocks={blocks}
            wave={wave}
            sections={sections}
            cursor={cursor}
            selection={selection}
            live={deckHasTrack && !draft.pendingApply}
            echoes={acting?.kind === "source" ? acting.spans : []}
            onChange={(next, picked, announce) => {
              change((now) => ({ ...now, cursor: next, selection: picked, sourceSelection: picked ? null : now.sourceSelection }));
              if (announce) say(timelineText(blocks, next, picked));
            }}
            onMove={(index, to) => run((list) => moveTo(list, index, to))}
          />
        ) : (
          <div className="editor-strip-state">
            <StateBlock kind="unavailable" title="This version does not fit the current grid" detail={`${typeof fitted === "string" ? fitted : ""} Open Original or another version, or set the grid it was cut on.`} />
          </div>
        )}
        <div className="editor-foot">
          <EditorStatus notice={notice} versions={versions} />
          {rendering ? <RenderLine render={rendering} onReveal={(path) => void system.reveal(path)} onDismiss={() => setRendering(null)} /> : null}
        </div>
      </div>
    </div>
  );
}

function WaveLegend({ wave, hash }: { wave: ReturnType<typeof useWaveform>["state"]; hash: string | null }) {
  if (hash === null) return <span className="editor-legend editor-legend-note">No waveform: the track is not analysed yet</span>;
  switch (wave) {
    case "pending":
      return <span className="editor-legend editor-legend-note" role="status">Waveform loading…</span>;
    case "failed":
      return <span className="editor-legend editor-legend-failed" role="status">Waveform failed; editing still works</span>;
    case "stems":
      return <span className="editor-legend" aria-label="Waveform: stems"><i data-tone="voice" />Vocals<i data-tone="drums" />Drums<i data-tone="bass" />Bass<i data-tone="rest" />Music</span>;
    case "mix":
      return <span className="editor-legend" aria-label="Waveform: three-band"><i data-tone="bass" />Low<i data-tone="drums" />Mid<i data-tone="text" />High</span>;
  }
}

function ApplyState({ deck, hasTrack, staged, pending, failed, onApply }: {
  deck: DeckId | null; hasTrack: boolean; staged: boolean; pending: boolean; failed: boolean; onApply: () => void;
}) {
  if (deck === null) return <span className="studio-badge editor-badge-muted">Not on a deck</span>;
  const letter = DECK_LETTER[deck]!;
  if (!hasTrack) return <span className="studio-badge editor-badge-muted">Deck {letter} has another track</span>;
  if (failed) {
    return (
      <span className="editor-apply">
        <span className="studio-badge editor-badge-failed">Deck {letter} refused</span>
        <button type="button" className="studio-button" onClick={onApply}>Retry</button>
      </span>
    );
  }
  if (staged) {
    return (
      <span className="editor-apply">
        <span className="studio-badge editor-badge-warn">Staged, not playing</span>
        <HoldButton required className="studio-button studio-button-primary" onConfirm={onApply} aria-label={`Apply to deck ${letter}`}>Apply to deck {letter}</HoldButton>
      </span>
    );
  }
  if (pending) return <span className="studio-badge editor-badge-muted" role="status">Applying to deck {letter}…</span>;
  return <span className="studio-badge editor-badge-live" title={`Deck ${letter} plays this edit`}><Icon name="check" size={12} />On deck {letter}</span>;
}

/** The last render beside the status line, so an edit's result is never replaced: running, written (with Show in folder), or failed. */
function RenderLine({ render, onReveal, onDismiss }: { render: RenderState; onReveal: (path: string) => void; onDismiss: () => void }) {
  switch (render.state) {
    case "running":
      return (
        <span className="editor-render-state" role="status" title={render.path}>
          <span className="editor-render-text">Rendering {render.name} to {fileName(render.path)}…</span>
        </span>
      );
    case "done":
      return (
        <span className="editor-render-state" role="status" title={render.path}>
          <Icon name="check" size={12} />
          <span className="editor-render-text">Rendered {render.name}: {fileName(render.path)} · {formatTime(render.seconds)} · {render.bitDepth}-bit, {render.sampleRate / 1000} kHz</span>
          <button type="button" className="studio-button studio-button-ghost" onClick={() => onReveal(render.path)}>Show in folder</button>
          <button type="button" className="studio-button studio-button-ghost editor-icon-button" aria-label="Dismiss the render result" onClick={onDismiss}><Icon name="x" size={12} /></button>
        </span>
      );
    case "failed":
      return (
        <span className="editor-render-state" data-tone="failed" role="alert">
          <span className="editor-render-text">Render of {render.name} failed ({render.message})</span>
          <button type="button" className="studio-button studio-button-ghost editor-icon-button" aria-label="Dismiss the render failure" onClick={onDismiss}><Icon name="x" size={12} /></button>
        </span>
      );
  }
}

function EditorStatus({ notice, versions }: { notice: EditorState["notice"]; versions: Versions }) {
  const tone = notice?.tone ?? "info";
  return (
    <p className="editor-status" data-tone={tone} role={tone === "failed" ? "alert" : "status"}>
      {notice ? (
        <>
          {tone === "info" ? null : <span className="editor-status-icon" aria-hidden="true">⚠</span>}
          {notice.text}
        </>
      ) : versions.state === "ready" && versions.list.length === 0 ? (
        "Select bars by dragging on either lane, with Shift+arrows, or double-click a section; then cut, duplicate or move them. Save as a version to keep the edit."
      ) : (
        "Space plays from the cursor · Ctrl+K split · Ctrl+Z undo · drag a region's label row or Alt+←/→ to move it · [ ] trim its start, Shift+[ ] its end"
      )}
    </p>
  );
}
