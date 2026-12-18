import type { DeckId, EditRegion } from "../../bridge/engine";
import type { Uid } from "../../bridge/library";
import { Store } from "../../state/store";
import { sameRegions, type Span } from "./model";

/** What the editor edits: the track on a deck (edit-on-deck), or a library track opened by `view.editor` that is on no deck yet. */
export type Target = { readonly kind: "deck"; readonly deck: DeckId } | { readonly kind: "track"; readonly track: Uid };

/** The working copy of one track's edit list. Staged changes live here, not in the panel, so they survive a workspace switch. */
export interface Draft {
  readonly track: Uid;
  /** The open version; null is Original (no edit list). */
  readonly version: Uid | null;
  /** The working regions; null plays the track as it is. */
  readonly regions: readonly EditRegion[] | null;
  /** The open version's regions as last loaded or saved, to tell unsaved changes. */
  readonly saved: readonly EditRegion[] | null;
  readonly past: readonly Snapshot[];
  readonly future: readonly Snapshot[];
  /** Timeline bar of the cursor (between bars: 0 is before the first). */
  readonly cursor: number;
  readonly selection: Span | null;
  /** Source bar of the ruler's cursor, and the source bars selected on it. */
  readonly source: number;
  readonly sourceSelection: Span | null;
  /** The working regions changed since the deck last took them. */
  readonly pendingApply: boolean;
}

export interface Snapshot {
  readonly version: Uid | null;
  readonly regions: readonly EditRegion[] | null;
  readonly saved: readonly EditRegion[] | null;
}

export interface Notice {
  readonly text: string;
  readonly tone: "info" | "refused" | "failed";
}

export interface EditorState {
  /** Null follows the focused deck. */
  readonly target: Target | null;
  readonly drafts: Readonly<Record<Uid, Draft>>;
  /** A version `view.editor` asked to open once the track's versions are known. */
  readonly opening: { readonly track: Uid; readonly edit: Uid } | null;
  readonly notice: Notice | null;
}

const HISTORY = 100;

const stores = new WeakMap<object, Store<EditorState>>();

/** The editor's store for one app (keyed by its `Studio`), so its state outlives the panel. */
export function editorStore(owner: object): Store<EditorState> {
  let store = stores.get(owner);
  if (!store) {
    store = new Store<EditorState>({ target: null, drafts: {}, opening: null, notice: null });
    stores.set(owner, store);
  }
  return store;
}

/**
 * Points the editor at a track (`view.editor`): the deck that holds it, else the library track, and the version to open once its versions
 * are known. The store outlives the panel, so the panel shows it when it opens.
 */
export function openTrack(store: Store<EditorState>, decks: Readonly<Record<DeckId, { readonly trackUid: Uid | null }>>, track: Uid, edit?: Uid | null): void {
  const deck = ([1, 2, 3, 4] as const).find((one) => decks[one].trackUid === track);
  store.update((state) => ({ ...state, target: deck ? { kind: "deck", deck } : { kind: "track", track }, opening: edit ? { track, edit } : null }));
}

export const freshDraft = (track: Uid): Draft => ({
  track, version: null, regions: null, saved: null, past: [], future: [], cursor: 0, selection: null, source: 0, sourceSelection: null, pendingApply: false,
});

export const draftOf = (state: EditorState, track: Uid): Draft => state.drafts[track] ?? freshDraft(track);

export const unsaved = (draft: Draft): boolean => !sameRegions(draft.regions, draft.saved);

export function updateDraft(store: Store<EditorState>, track: Uid, change: (draft: Draft) => Draft): void {
  store.update((state) => ({ ...state, drafts: { ...state.drafts, [track]: change(draftOf(state, track)) } }));
}

const snapshot = (draft: Draft): Snapshot => ({ version: draft.version, regions: draft.regions, saved: draft.saved });

/** A change of regions or version that undo can take back. */
export function commit(draft: Draft, next: Snapshot & { readonly cursor?: number; readonly selection?: Span | null }): Draft {
  return {
    ...draft, ...next, past: [...draft.past, snapshot(draft)].slice(-HISTORY), future: [],
    pendingApply: draft.pendingApply || !sameRegions(draft.regions, next.regions),
  };
}

export function undo(draft: Draft): Draft | null {
  const previous = draft.past[draft.past.length - 1];
  if (!previous) return null;
  return { ...draft, ...previous, past: draft.past.slice(0, -1), future: [snapshot(draft), ...draft.future], selection: null, pendingApply: true };
}

export function redo(draft: Draft): Draft | null {
  const next = draft.future[0];
  if (!next) return null;
  return { ...draft, ...next, past: [...draft.past, snapshot(draft)], future: draft.future.slice(1), selection: null, pendingApply: true };
}

export function notify(store: Store<EditorState>, notice: Notice | null): void {
  store.update((state) => ({ ...state, notice }));
}
