import { STEM_NAMES, type DeckId, type PadIndex, type StemName } from "../../bridge/engine";
import type { LibraryBridge, LibraryClip, PadPreset, Uid } from "../../bridge/library";
import type { AnalysisBridge } from "../../bridge/analysis";
import type { Studio } from "../../state/studio";
import { Store } from "../../state/store";
import { padKey, type PadCell, type PadKey } from "../../state/pads";
import { clipPeaks, type CaptureBars, type Cursor, type KeyMapMode, type PadAt } from "./padModel";

/** The capture strip's choices (DESIGN.md, Pad grid: Capture from a deck). `deck` null: the master deck when the strip opens. */
export interface CaptureChoice {
  readonly deck: DeckId | null;
  readonly stems: readonly StemName[];
  readonly bars: CaptureBars;
  readonly launch: boolean;
}

/**
 * Why the last capture did not happen, kept on the armed strip with a way on (DESIGN.md, Pad grid: Capture from a deck). `short`: the deck
 * has played fewer bars than asked, so the strip offers the bars there are or the next ones; `failed`: the engine or library refused.
 */
export type CaptureIssue =
  | { readonly kind: "short"; readonly row: PadIndex; readonly column: PadIndex; readonly deck: DeckId; readonly played: number; readonly bars: CaptureBars }
  | { readonly kind: "failed"; readonly row: PadIndex; readonly column: PadIndex; readonly message: string };

/**
 * A capture waiting for its deck to play the bars it takes: it fires once the deck's latest `deck.state` has `until` bars before the
 * playhead (the UI follows the engine's position; it never times this itself).
 */
export interface CaptureWait {
  readonly row: PadIndex;
  readonly column: PadIndex;
  readonly deck: DeckId;
  /** The library track on the deck when the wait began: a new load cancels the wait. */
  readonly track: Uid | null;
  readonly until: number;
  readonly choice: CaptureChoice;
}

/** A loaded pad waiting for a hold before it is replaced (DESIGN.md, Booth rules: Hold to confirm). */
export type Staged =
  | { readonly row: PadIndex; readonly column: PadIndex; readonly kind: "load"; readonly clip: Uid }
  | { readonly row: PadIndex; readonly column: PadIndex; readonly kind: "capture"; readonly choice: CaptureChoice };

/**
 * The pad grid's window-local view state, kept outside the panel so it survives the workspace switch and a closed tab (DESIGN.md,
 * Switching: local UI state lives in the store, not in panels). Never sent to the engine.
 */
export interface PadViewState {
  /** The last pad focused: the target of `Alt+C`, the drawer's Enter and the 4 × 4 key map's block. */
  readonly focus: PadAt;
  /** The grid's one tab stop (roving `tabindex`). */
  readonly cursor: Cursor;
  readonly keys: KeyMapMode;
  readonly drawer: boolean;
  readonly clipSearch: string;
  /** Capture is armed: the next pad pressed is the target. */
  readonly capturing: boolean;
  readonly choice: CaptureChoice;
  /** Pads a capture is writing into, for the "Capturing" label of their pending look. */
  readonly captures: Readonly<Partial<Record<PadKey, true>>>;
  readonly issue: CaptureIssue | null;
  readonly wait: CaptureWait | null;
  readonly staged: Staged | null;
  /** The Studio pad settings popover, open on this pad. */
  readonly settings: { readonly row: PadIndex; readonly column: PadIndex; readonly focusName: boolean } | null;
  /** The preset last loaded or saved, offered for "Update". */
  readonly preset: Uid | null;
}

const initial = (): PadViewState => ({
  focus: { row: 1, column: 1 }, cursor: { row: 1, col: 1 }, keys: "off", drawer: false, clipSearch: "", capturing: false,
  choice: { deck: null, stems: STEM_NAMES, bars: 4, launch: true }, captures: {}, issue: null, wait: null, staged: null, settings: null, preset: null,
});

const views = new WeakMap<Studio, Store<PadViewState>>();

export function padView(studio: Studio): Store<PadViewState> {
  let store = views.get(studio);
  if (!store) {
    store = new Store(initial());
    views.set(studio, store);
  }
  return store;
}

export const markCapture = (view: Store<PadViewState>, row: PadIndex, column: PadIndex, on: boolean): void =>
  view.update((state) => {
    const key = padKey(row, column);
    const { [key]: _gone, ...rest } = state.captures;
    return { ...state, captures: on ? { ...rest, [key]: true } : rest };
  });

export type Loadable<T> =
  | { readonly state: "pending" }
  | { readonly state: "ready"; readonly value: T }
  | { readonly state: "failed"; readonly message: string };

/**
 * A library list the grid shows (clips, pad presets), fetched once and again whenever the library says that area changed. Shared by the
 * grid, its drawer and its menus through `libraryList`.
 */
export class LibraryList<T> {
  readonly state = new Store<Loadable<T>>({ state: "pending" });
  private started = false;
  private stop: (() => void) | null = null;
  private users = 0;

  constructor(private readonly library: LibraryBridge, private readonly area: "clips" | "pad_presets", private readonly fetch: () => Promise<T>) {}

  /** Starts following the library while someone shows the list; answers the release. */
  use(): () => void {
    this.users += 1;
    if (!this.started) {
      this.started = true;
      this.stop = this.library.subscribe((event) => {
        if (event.type === "library.changed" && (event.areas?.includes(this.area) || event.external)) void this.reload();
      });
      void this.reload();
    }
    return () => {
      this.users -= 1;
      if (this.users > 0) return;
      this.stop?.();
      this.stop = null;
      this.started = false;
    };
  }

  async reload(): Promise<void> {
    if (this.state.get().state !== "ready") this.state.set({ state: "pending" });
    try {
      this.state.set({ state: "ready", value: await this.fetch() });
    } catch (error) {
      this.state.set({ state: "failed", message: error instanceof Error ? error.message : String(error) });
    }
  }
}

interface Lists {
  readonly clips: LibraryList<readonly LibraryClip[]>;
  readonly presets: LibraryList<readonly PadPreset[]>;
}

const lists = new WeakMap<LibraryBridge, Lists>();

export function libraryLists(library: LibraryBridge): Lists {
  let found = lists.get(library);
  if (!found) {
    found = {
      clips: new LibraryList(library, "clips", async () => (await library.clipsList()).clips),
      presets: new LibraryList(library, "pad_presets", async () => (await library.padsList()).presets),
    };
    lists.set(library, found);
  }
  return found;
}

/** Bars of a pad's mini waveform. */
export const WAVE_COLUMNS = 24;

/** A clip's mini waveform: peaks for a captured clip (from its source track's mix waveform), `null` when there is none to draw. */
export type Wave = readonly number[] | null;

const waves = new WeakMap<AnalysisBridge, Map<Uid, Promise<Wave>>>();

/**
 * The mini waveform of a clip, once per clip: a captured clip's source regions cut from its track's analysed mix waveform. An imported
 * clip has no waveform anywhere the UI can read (null), and neither has a capture whose track was never analysed.
 */
export function clipWave(analysis: AnalysisBridge, clip: LibraryClip): Promise<Wave> {
  let cache = waves.get(analysis);
  if (!cache) {
    cache = new Map();
    waves.set(analysis, cache);
  }
  const known = cache.get(clip.uid);
  if (known) return known;
  const source = clip.source;
  const pending: Promise<Wave> = source
    ? Promise.all([analysis.result(source.content_hash), analysis.waveformMix(source.content_hash)]).then(([result, wave]) => {
      if (!result?.grid || !result.bpm) return null;
      const peaks = clipPeaks({
        regions: source.source_regions, beats: result.grid.beats, bpm: result.bpm, peak: wave.detail.peak, binsPerSecond: wave.binsPerSecond, columns: WAVE_COLUMNS,
      });
      return peaks.length > 0 ? peaks : null;
    }, () => null)
    : Promise.resolve(null);
  cache.set(clip.uid, pending);
  return pending;
}

/** The clock beat at which each pad's latest `clip.state` arrived, for extrapolating its pass and countdown between events. */
export interface PadAnchor {
  readonly cell: PadCell;
  readonly beat: number;
}

const anchors = new WeakMap<Studio, Map<PadKey, PadAnchor>>();

/**
 * Follows every pad change from the moment the grid is first shown, so a pad that started playing while the panel was hidden is still
 * drawn at the right place in its pass. One follower per `Studio`, for its lifetime.
 */
export function padAnchors(studio: Studio): ReadonlyMap<PadKey, PadAnchor> {
  let found = anchors.get(studio);
  if (found) return found;
  const map = new Map<PadKey, PadAnchor>();
  anchors.set(studio, map);
  let pads = studio.state.get().pads;
  const stamp = () => {
    const beat = studio.liveClockBeat() ?? 0;
    for (const [key, cell] of Object.entries(pads) as [PadKey, PadCell][]) if (map.get(key)?.cell !== cell) map.set(key, { cell, beat });
  };
  stamp();
  studio.state.subscribe(() => {
    const next = studio.state.get().pads;
    if (next === pads) return;
    pads = next;
    stamp();
  });
  found = map;
  return found;
}
