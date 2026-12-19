import type { DeckId } from "../bridge/engine";
import type { Track } from "../bridge/host";
import type { Uid } from "../bridge/library";
import { Store } from "./store";

/** What the user has selected, for commands whose keys bind `{"$from": "selection.tracks" | "selection.crate"}` (docs/control.md). */
export interface Selection {
  /** Library tracks selected in the library panel, in list order. */
  readonly tracks: readonly Uid[];
  readonly crate: Uid | null;
  /** The source song under the cursor, for loading straight from a source plugin's listing. */
  readonly source: { readonly pluginId: string; readonly track: Track } | null;
}

/** Window-local view state shared by panels: not saved, never sent to the engine. */
export interface ViewState {
  readonly selection: Selection;
  /** The deck that keys bound to `{"$from": "focus.deck"}` act on: the last deck panel or lane focused. */
  readonly focusDeck: DeckId | null;
  /** Beats the scrolling waveforms show across, per deck (`view.waveform.zoom`). */
  readonly zoomBeats: Readonly<Record<DeckId, number>>;
  /** The source plugin the browser lists, kept here so Studio's and Booth's browsers show the same one. */
  readonly browseSource: string | null;
  /** The deck a held library key is loading onto (hold to load onto an audible deck), so the deck shows the hold filling too. */
  readonly loadHold: DeckId | null;
}

export const DEFAULT_ZOOM_BEATS = 16;

export const createViewStore = () =>
  new Store<ViewState>({
    selection: { tracks: [], crate: null, source: null },
    focusDeck: null,
    zoomBeats: { 1: DEFAULT_ZOOM_BEATS, 2: DEFAULT_ZOOM_BEATS, 3: DEFAULT_ZOOM_BEATS, 4: DEFAULT_ZOOM_BEATS },
    browseSource: null,
    loadHold: null,
  });
