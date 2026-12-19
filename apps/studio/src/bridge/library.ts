// Typed mirror of docs/library.md and its schemas (library-*.schema.json, rekordbox-report.schema.json).
import type { AutomixArrangement } from "./host";
import type { BeatGrid, ChangedBeatGrid, CuesChangedEvent, ClipCapturedEvent, ClipRef, EditRegion, LaunchMode, Position, Quantize, StemName } from "./engine";

/** A ULID (`library-track#/$defs/uid`). */
export type Uid = string;
export type IsoDateTime = string;

export type TrackColour = "pink" | "red" | "orange" | "yellow" | "green" | "aqua" | "blue" | "purple";
export const TRACK_COLOURS: readonly TrackColour[] = ["pink", "red", "orange", "yellow", "green", "aqua", "blue", "purple"];
export type Rating = 0 | 1 | 2 | 3 | 4 | 5;
export interface MusicalKey {
  /** 0 = C. */
  readonly tonic: number;
  readonly mode: "major" | "minor";
}

export interface TrackLocation {
  readonly plugin_id: string;
  readonly track_id: string;
  readonly status: "ok" | "missing" | "unavailable";
  readonly primary: boolean;
  readonly change_token?: string;
  readonly file?: { readonly path: string; readonly size_bytes: number };
  readonly seen_at: IsoDateTime;
}

export interface TrackMeta {
  readonly title: string;
  readonly artist: string;
  readonly album?: string;
  readonly genre?: string;
  readonly year?: number;
  readonly label?: string;
  readonly source_comment?: string;
  readonly duration_ms?: number;
  readonly bpm: number | null;
  readonly key: MusicalKey | null;
  readonly artwork?: string;
  readonly bpm_hint?: number;
  readonly key_hint?: string;
  readonly extra?: {
    readonly composer?: string; readonly remixer?: string; readonly grouping?: string; readonly mix?: string;
    readonly track_number?: number; readonly disc_number?: number;
  };
}

export type OverrideField = "title" | "artist" | "album" | "genre" | "year" | "label" | "key";

export interface AnalysisSummary {
  readonly bpm: number | null;
  readonly key: MusicalKey | null;
  /** The analysed key's confidence, 0–1; null exactly when `key` is. */
  readonly key_confidence: number | null;
  readonly energy: number | null;
  readonly loudness_lufs: number | null;
  readonly grid_trust: number | null;
  readonly beats_per_bar: number | null;
  /** Index into the grid's beats of the first downbeat; null exactly when `beats_per_bar` is null. */
  readonly downbeat_index: number | null;
  readonly analyzed_at: IsoDateTime;
  readonly analysis_version: number;
}

/** `library-track`. */
export interface LibraryTrack {
  readonly uid: Uid;
  readonly identity: "provisional" | "content" | "stale";
  readonly content_hash: string | null;
  readonly locations: readonly TrackLocation[];
  readonly meta: TrackMeta;
  readonly overrides: readonly OverrideField[];
  readonly analysis: AnalysisSummary | null;
  readonly user: { readonly rating: Rating; readonly colour: TrackColour | null; readonly comment: string; readonly tags: readonly Uid[] };
  readonly stats: { readonly play_count: number; readonly last_played_at: IsoDateTime | null };
  readonly flags: { readonly has_stems: boolean; readonly has_cues: boolean; readonly has_edits: boolean; readonly grid_locked: boolean; readonly missing: boolean };
  readonly added_at: IsoDateTime;
  readonly updated_at: IsoDateTime;
}

// library-rule
export type TextField = "title" | "artist" | "album" | "genre" | "label" | "comment" | "file_name" | "any_text";
export type NumberField = "bpm" | "energy" | "loudness_lufs" | "duration_s" | "year" | "rating" | "play_count";
export type Rule =
  | { readonly field: TextField; readonly op: "contains" | "not_contains" | "is" | "is_not" | "starts_with"; readonly value: string }
  | { readonly field: "title" | "artist" | "album" | "genre" | "label" | "comment" | "year" | "bpm" | "key" | "energy" | "colour"; readonly op: "is_empty" | "is_not_empty" }
  | { readonly field: NumberField; readonly op: "eq" | "ne" | "lt" | "lte" | "gt" | "gte"; readonly value: number }
  | { readonly field: NumberField; readonly op: "between"; readonly value: readonly [number, number] }
  | { readonly field: "bpm"; readonly op: "near"; readonly value: { readonly bpm: number; readonly pct: number; readonly half_double: boolean } }
  | { readonly field: "key"; readonly op: "is" | "is_not" | "compatible_with"; readonly value: MusicalKey }
  | { readonly field: "tag"; readonly op: "has_any" | "has_all" | "has_none"; readonly value: readonly Uid[] }
  | { readonly field: "colour"; readonly op: "in" | "not_in"; readonly value: readonly TrackColour[] }
  | { readonly field: "date_added" | "last_played"; readonly op: "in_last_days" | "not_in_last_days"; readonly value: number }
  | { readonly field: "date_added" | "last_played"; readonly op: "before" | "after"; readonly value: string }
  | { readonly field: "has_stems" | "has_cues" | "has_edits" | "analyzed" | "missing" | "grid_locked"; readonly op: "is"; readonly value: boolean }
  | { readonly field: "source"; readonly op: "is" | "is_not"; readonly value: string }
  | { readonly field: "crate"; readonly op: "in" | "not_in"; readonly value: Uid };
export interface RuleGroup {
  readonly match: "all" | "any";
  readonly rules: readonly (Rule | RuleGroup)[];
}

// library-query / library-page
export type SortField =
  | "relevance" | "position" | "title" | "artist" | "album" | "genre" | "label" | "year" | "bpm" | "key" | "energy" | "loudness_lufs" | "rating"
  | "colour" | "duration_s" | "date_added" | "last_played" | "play_count";
export type FacetField = "artist" | "genre" | "label" | "year" | "bpm" | "key" | "rating" | "colour" | "tag" | "source";
export interface SortKey {
  readonly field: SortField;
  readonly dir: "asc" | "desc";
}
export type QueryScope =
  | { readonly crate: Uid }
  | { readonly history_session: Uid }
  | { readonly source: string }
  | { readonly tracks: readonly Uid[] };
export interface LibraryQuery {
  readonly text?: string;
  readonly filter?: RuleGroup;
  readonly scope?: QueryScope;
  readonly sort?: readonly SortKey[];
  /** 1–500. */
  readonly limit: number;
  readonly cursor?: string;
  readonly facets?: readonly FacetField[];
}
export interface FacetValue {
  readonly value: string | number | null;
  readonly count: number;
}
export interface LibraryPage {
  readonly revision: number;
  readonly total: number;
  readonly tracks: readonly LibraryTrack[];
  readonly next: string | null;
  readonly facets?: Partial<Readonly<Record<FacetField, readonly FacetValue[]>>>;
}

// library-crates
export interface SmartRules {
  readonly rules: RuleGroup;
  readonly limit?: { readonly count: number; readonly sort: readonly SortKey[] };
}
export type CrateKind = "folder" | "crate" | "smart";
export interface CrateNode {
  readonly uid: Uid;
  readonly parent: Uid | null;
  readonly kind: CrateKind;
  readonly name: string;
  readonly position: number;
  readonly count: number;
  readonly smart?: SmartRules;
}
export interface CrateTree {
  readonly revision: number;
  readonly nodes: readonly CrateNode[];
}

// library-tags
export interface Tag {
  readonly uid: Uid;
  readonly name: string;
  readonly position: number;
  readonly count: number;
}
export interface TagCategory {
  readonly uid: Uid;
  readonly name: string;
  readonly position: number;
  readonly tags: readonly Tag[];
}
export interface TagCatalog {
  readonly categories: readonly TagCategory[];
}

// library-cues
export type CueKind = "cue" | "hot" | "loop" | "memory";
export interface StoredCue {
  readonly uid: Uid;
  readonly kind: CueKind;
  readonly index?: number;
  readonly name: string;
  /** `#rrggbb` or null. */
  readonly colour: string | null;
  readonly position_ms: number;
  readonly position_beats: number | null;
  readonly loop: { readonly length_ms: number; readonly length_beats: number | null } | null;
  readonly active_loop: boolean;
}
export interface TrackCues {
  readonly track: Uid;
  readonly cues: readonly StoredCue[];
}
/** `cues_for_deck`: the stored cues in `deck.load`'s shapes. */
export interface DeckCues {
  readonly cue_point?: Position;
  readonly hot_cues: readonly { readonly index: number; readonly position: Position }[];
  readonly saved_loops: readonly { readonly index: number; readonly start: Position; readonly beats: number }[];
}

// library-grid
export type GridOrigin = "user" | "analysis" | "rekordbox";
export interface GridMarker {
  readonly position_ms: number;
  readonly bpm: number;
  readonly beat_in_bar: number;
}
interface GridBase {
  readonly track: Uid;
  readonly beats_per_bar: number;
  readonly locked: boolean;
  readonly origin: GridOrigin;
  readonly updated_at: IsoDateTime;
}
export type LibraryGrid =
  | (GridBase & { readonly markers: readonly GridMarker[] })
  | (GridBase & { readonly beats: readonly number[]; readonly bpm: number; readonly downbeat_index: number });
/** What `grid_put` takes: either form without `updated_at`. */
export type GridInput =
  | (Omit<GridBase, "updated_at"> & { readonly markers: readonly GridMarker[] })
  | (Omit<GridBase, "updated_at"> & { readonly beats: readonly number[]; readonly bpm: number; readonly downbeat_index: number });

// library-edit-list
export interface EditList {
  readonly uid: Uid;
  readonly track: Uid;
  readonly name: string;
  readonly position: number;
  readonly beats_per_bar: number;
  readonly regions: readonly EditRegion[];
  readonly created_at: IsoDateTime;
  readonly updated_at: IsoDateTime;
}

// library-clip
export interface LibraryClip {
  readonly uid: Uid;
  readonly name: string;
  readonly colour: TrackColour | null;
  /** `<uid>.flac` or `<uid>.wav` in the clip store. */
  readonly file: string;
  readonly format: "flac" | "wav";
  readonly sample_rate: number;
  readonly channels: 1 | 2;
  readonly frames: number;
  readonly bpm: number;
  readonly beats: number;
  readonly start_ms: number;
  readonly beats_per_bar: number;
  readonly key: MusicalKey | null;
  readonly origin: "captured" | "imported";
  readonly source?: { readonly track: Uid; readonly content_hash: string; readonly stems: "mix" | readonly StemName[]; readonly source_regions: readonly EditRegion[] };
  readonly imported_name?: string;
  readonly gain_db: number;
  readonly created_at: IsoDateTime;
}

// library-pad-preset
export interface PadAssignment {
  readonly row: number;
  readonly column: number;
  readonly clip: Uid;
  readonly launch_mode: LaunchMode;
  readonly quantize?: Quantize;
  readonly gain_db?: number;
  readonly colour?: TrackColour;
}
export interface PadPreset {
  readonly uid: Uid;
  readonly name: string;
  readonly quantize: Quantize;
  readonly pads: readonly PadAssignment[];
  readonly created_at: IsoDateTime;
  readonly updated_at: IsoDateTime;
}

// library-history
export interface HistoryPlay {
  readonly uid: Uid;
  readonly track: Uid;
  readonly deck: 1 | 2 | 3 | 4;
  readonly started_at: IsoDateTime;
  readonly played_ms: number;
  readonly counted: boolean;
  readonly edit_list?: Uid;
}
export interface HistorySession {
  readonly uid: Uid;
  readonly name: string;
  readonly started_at: IsoDateTime;
  readonly ended_at: IsoDateTime | null;
  readonly plays: readonly HistoryPlay[];
}
export interface HistorySessionSummary {
  readonly uid: Uid;
  readonly name: string;
  readonly started_at: IsoDateTime;
  readonly ended_at: IsoDateTime | null;
  readonly plays: number;
}

// library-set
export interface LibrarySet {
  readonly uid: Uid;
  readonly name: string;
  readonly arrangement: AutomixArrangement;
  readonly created_at: IsoDateTime;
  readonly updated_at: IsoDateTime;
}

// library-error-code / library-event
export type LibraryErrorCode =
  | "not_found" | "invalid_argument" | "invalid_rule" | "invalid_query" | "invalid_cursor" | "duplicate_name" | "cycle" | "not_a_folder" | "grid_locked"
  | "busy" | "read_only" | "schema_too_new" | "corrupt" | "io_failed" | "source_unavailable" | "not_resolvable" | "xml_invalid" | "no_space"
  | "target_invalid" | "cancelled" | "not_open";
export type LibraryArea = "crates" | "tags" | "cues" | "grids" | "edits" | "clips" | "pad_presets" | "sets" | "history";
export type LibraryJobKind = "scan" | "hash" | "rekordbox_import" | "rekordbox_export" | "club_export" | "clip_import";
export interface JobCounts {
  readonly seen?: number; readonly added?: number; readonly updated?: number; readonly unchanged?: number;
  readonly missing?: number; readonly relinked?: number; readonly failed?: number;
}
export type LibraryEvent =
  | {
      readonly type: "library.changed"; readonly revision: number; readonly external: boolean;
      readonly tracks?: { readonly added: readonly Uid[]; readonly updated: readonly Uid[]; readonly removed: readonly Uid[] };
      readonly merged?: readonly { readonly from: Uid; readonly into: Uid }[];
      readonly areas?: readonly LibraryArea[];
    }
  | {
      readonly type: "library.job"; readonly job: Uid; readonly kind: LibraryJobKind; readonly state: "running" | "done" | "failed" | "cancelled";
      readonly source?: string; readonly done: number; readonly total: number | null; readonly counts?: JobCounts; readonly report?: string;
      readonly error?: { readonly code: LibraryErrorCode; readonly message: string };
    }
  | {
      readonly type: "library.recovered"; readonly corrupt_copy: string;
      readonly restored_from: { readonly file: string; readonly created_at: IsoDateTime } | null;
    };
export type LibraryJobEvent = Extract<LibraryEvent, { type: "library.job" }>;

// library-export-report
export type ExportSkipReason =
  | "source_missing" | "not_resolvable" | "source_unavailable" | "file_too_large_fat32" | "format_unsupported_cdj" | "render_failed"
  | "io_failed" | "cancelled";
export type ExportWarningCode =
  | "format_unsupported_cdj" | "format_limited_cdj" | "sample_rate_unsupported_cdj" | "name_sanitized" | "path_truncated" | "hot_cue_demoted"
  | "cue_dropped_by_edit" | "tags_not_exported" | "filesystem_fat32" | "no_cues" | "no_grid" | "existing_xml_replaced";
export interface ExportReportItem {
  readonly track: Uid;
  readonly edit_list?: Uid;
  readonly title: string;
  readonly artist: string;
  readonly action: "copied" | "rendered" | "up_to_date" | "skipped";
  readonly target_path?: string;
  readonly reason?: ExportSkipReason;
  readonly warnings: readonly ExportWarningCode[];
  /** `model_id` when the edit was rendered from the track's stems; absent when it was rendered from its full mix. */
  readonly rendered_from?: { readonly model_id?: string; readonly sample_rate: number };
}
export interface ExportReport {
  readonly schema_version: 1;
  readonly target: string;
  readonly profile: "cdj-safe" | "any";
  readonly started_at: IsoDateTime;
  readonly finished_at: IsoDateTime;
  readonly xml: "MintStudio/rekordbox.xml";
  readonly totals: {
    readonly tracks: number; readonly copied: number; readonly rendered: number; readonly up_to_date: number; readonly skipped: number;
    readonly bytes_copied: number; readonly playlists: number;
  };
  readonly items: readonly ExportReportItem[];
  readonly warnings: readonly { readonly code: ExportWarningCode; readonly message: string }[];
}

// rekordbox-report
export type RekordboxLost =
  | "fade_marks" | "load_marks" | "hot_cues_over_8" | "tags" | "smart_crate_rules" | "edit_lists" | "clips" | "pad_presets" | "sets" | "history" | "active_loop"
  | "energy" | "loudness" | "sections" | "stems" | "cue_beats" | "grid_lock" | "non_4_4_meter" | "unresolved_playlist_entries" | "remote_tracks";
export type RekordboxWarningCode =
  | "location_unparsable" | "file_missing" | "duplicate_location" | "grid_locked" | "cue_out_of_range" | "rating_nonstandard" | "colour_nonstandard"
  | "key_unparsable" | "tempo_unordered" | "playlist_entry_unknown" | "duplicate_name_renamed" | "hot_cue_index_conflict" | "hot_cue_demoted"
  | "meter_unsupported" | "cue_point_conflict";
export interface RekordboxReport {
  readonly schema_version: 1;
  readonly direction: "import" | "export";
  readonly file: string;
  readonly product?: string;
  readonly started_at: IsoDateTime;
  readonly finished_at: IsoDateTime;
  readonly counts: {
    readonly tracks: number; readonly tracks_created: number; readonly tracks_matched: number; readonly tracks_file_missing: number; readonly folders: number;
    readonly playlists: number; readonly playlist_entries: number; readonly hot_cues: number; readonly memory_cues: number; readonly loops: number;
    readonly memory_cues_deduplicated: number; readonly grids: number;
  };
  readonly lost: readonly { readonly what: RekordboxLost; readonly count: number }[];
  readonly warnings: readonly { readonly code: RekordboxWarningCode; readonly message: string; readonly xml_track_id?: string; readonly track?: Uid }[];
  readonly into_folder?: Uid;
}

/** Export scope: everything, crate-tree nodes, tracks, or a saved set (one playlist in its song order). */
export type ExportScope = "all" | { readonly nodes: readonly Uid[] } | { readonly tracks: readonly Uid[] } | { readonly set: Uid };

/** The plugin-api `Track` a source reports, as `tracks_ensure` takes it. */
export interface SourceTrackInput {
  readonly id: string;
  readonly title: string;
  readonly artist: string;
  readonly album?: string;
  readonly durationSec?: number;
  readonly bpm?: number;
  readonly key?: string;
}

export class LibraryError extends Error {
  constructor(readonly code: LibraryErrorCode, message: string) {
    super(message);
    this.name = "LibraryError";
  }
}

/** The DJ's collection (docs/library.md). Every method may reject with `LibraryError`. */
export interface LibraryBridge {
  tracksQuery(query: LibraryQuery): Promise<LibraryPage>;
  tracksGet(uids: readonly Uid[]): Promise<{ readonly tracks: readonly LibraryTrack[] }>;
  tracksLookup(ref: { readonly plugin_id: string; readonly track_id: string } | { readonly content_hash: string }): Promise<LibraryTrack>;
  /** Adds a provisional track when new (deck load, crate add, analysis); answers the stored one otherwise. */
  tracksEnsure(input: { readonly plugin_id: string; readonly track: SourceTrackInput; readonly file?: { readonly path: string; readonly size_bytes: number } }): Promise<LibraryTrack>;
  tracksUpdate(change: {
    readonly uid: Uid; readonly rating?: Rating; readonly colour?: TrackColour | null; readonly comment?: string;
    readonly overrides?: Partial<Readonly<Record<OverrideField, string | number | MusicalKey | null>>>;
  }): Promise<LibraryTrack>;
  tracksTag(change: { readonly uids: readonly Uid[]; readonly add: readonly Uid[]; readonly remove: readonly Uid[] }): Promise<{ readonly updated: number }>;
  tracksSetContentHash(change: { readonly uid: Uid; readonly content_hash: string }): Promise<{ readonly uid: Uid; readonly merged_from: readonly Uid[] }>;
  tracksRelocate(change: { readonly uid: Uid; readonly plugin_id: string; readonly track_id: string; readonly file?: { readonly path: string; readonly size_bytes: number } }): Promise<LibraryTrack>;
  tracksRemove(uids: readonly Uid[]): Promise<{ readonly removed: number }>;

  cratesTree(): Promise<CrateTree>;
  cratesCreate(node: { readonly parent: Uid | null; readonly kind: CrateKind; readonly name: string; readonly position?: number; readonly smart?: SmartRules }): Promise<CrateNode>;
  cratesUpdate(change: { readonly uid: Uid; readonly name?: string; readonly parent?: Uid | null; readonly position?: number; readonly smart?: SmartRules }): Promise<CrateNode>;
  cratesDelete(uid: Uid): Promise<{ readonly deleted: number }>;
  cratesAdd(change: { readonly crate: Uid; readonly tracks: readonly Uid[]; readonly position?: number }): Promise<{ readonly added: number; readonly already_present: number }>;
  cratesRemove(change: { readonly crate: Uid; readonly tracks: readonly Uid[] }): Promise<{ readonly removed: number }>;
  cratesReorder(change: { readonly crate: Uid; readonly tracks: readonly Uid[] }): Promise<void>;

  tagsCatalog(): Promise<TagCatalog>;
  tagsCreateCategory(category: { readonly name: string; readonly position?: number }): Promise<TagCategory>;
  tagsCreate(tag: { readonly category: Uid; readonly name: string; readonly position?: number }): Promise<Tag>;
  tagsUpdate(change: { readonly uid: Uid; readonly name?: string; readonly category?: Uid; readonly position?: number }): Promise<Tag>;
  tagsDelete(uid: Uid): Promise<{ readonly deleted: number }>;

  cuesGet(track: Uid): Promise<TrackCues>;
  cuesPut(cues: TrackCues): Promise<TrackCues>;
  /** Merges a deck's `deck.cues.changed` into the stored list (names and colours are kept). */
  /** `beat_grid`: the deck's grid in `deck.load` shape, absent on a gridless deck (which has no saved loops to measure). */
  cuesSaveDeck(input: { readonly track: Uid; readonly cues_changed: CuesChangedEvent; readonly beat_grid?: BeatGrid }): Promise<TrackCues>;
  cuesForDeck(track: Uid): Promise<DeckCues>;

  gridGet(track: Uid): Promise<LibraryGrid | null>;
  gridPut(grid: GridInput): Promise<LibraryGrid>;
  gridLock(change: { readonly track: Uid; readonly locked: boolean; readonly beat_grid?: ChangedBeatGrid }): Promise<LibraryGrid>;
  gridClear(track: Uid): Promise<void>;
  /**
   * Stores a deck's `deck.beatgrid.changed` grid verbatim (beats form, origin user); `grid_locked` when locked. A null grid (the deck was
   * reset to the gridless state it loaded in) removes the override and answers null.
   */
  gridSaveDeck(input: { readonly track: Uid; readonly beat_grid: ChangedBeatGrid | null }): Promise<LibraryGrid | null>;

  editsList(track: Uid): Promise<{ readonly edit_lists: readonly EditList[] }>;
  editsPut(edit: EditList): Promise<EditList>;
  editsDelete(uid: Uid): Promise<{ readonly deleted: number }>;

  clipsList(): Promise<{ readonly clips: readonly LibraryClip[] }>;
  clipsImport(input: { readonly path: string; readonly name?: string; readonly bpm?: number; readonly beats?: number }): Promise<LibraryClip>;
  /** Where the next capture writes: `<library>/clips/.incoming/<new uid>.wav`. */
  clipsIncomingPath(): Promise<string>;
  clipsAddCaptured(input: { readonly clip_captured: ClipCapturedEvent; readonly track: Uid; readonly name?: string; readonly colour?: TrackColour }): Promise<LibraryClip>;
  clipsUpdate(change: { readonly uid: Uid; readonly name?: string; readonly colour?: TrackColour | null; readonly gain_db?: number; readonly bpm?: number; readonly beats?: number }): Promise<LibraryClip>;
  clipsDelete(uid: Uid): Promise<{ readonly deleted: number }>;
  /** The engine's reference to a stored clip: `{path: <clip store>/<file>, bpm, beats, start_ms, gain_db}`. */
  clipRef(clip: LibraryClip): Promise<ClipRef>;

  padsList(): Promise<{ readonly presets: readonly PadPreset[] }>;
  padsPut(preset: PadPreset): Promise<PadPreset>;
  padsDelete(uid: Uid): Promise<{ readonly deleted: number }>;

  setsList(): Promise<{ readonly sets: readonly { readonly uid: Uid; readonly name: string; readonly updated_at: IsoDateTime }[] }>;
  setsGet(uid: Uid): Promise<LibrarySet>;
  setsPut(set: LibrarySet): Promise<LibrarySet>;
  setsDelete(uid: Uid): Promise<{ readonly deleted: number }>;

  /** Newest first; `before` is a session uid: the sessions that started before it. */
  historySessions(page: { readonly limit: number; readonly before?: Uid }): Promise<{ readonly sessions: readonly HistorySessionSummary[] }>;
  historyGet(uid: Uid): Promise<HistorySession>;
  historyRecordPlay(play: {
    readonly track: Uid; readonly deck: 1 | 2 | 3 | 4; readonly started_at: IsoDateTime; readonly played_ms: number; readonly ended: boolean; readonly edit_list?: Uid;
  }): Promise<{ readonly play: Uid; readonly counted: boolean }>;
  historyEndSession(): Promise<void>;
  historyRename(change: { readonly uid: Uid; readonly name: string }): Promise<void>;
  historyDelete(uid: Uid): Promise<void>;

  scanStart(input: { readonly plugin_id: string; readonly full?: boolean }): Promise<{ readonly job: Uid }>;
  jobCancel(job: Uid): Promise<void>;
  rekordboxImport(input: {
    readonly path: string; readonly on_conflict?: "merge" | "prefer_xml" | "keep_library"; readonly path_map?: readonly { readonly from: string; readonly to: string }[];
    readonly offset_ms?: number; readonly grids?: "import" | "keep_analysis"; readonly into_folder?: Uid;
  }): Promise<{ readonly job: Uid }>;
  rekordboxExport(input: { readonly path: string; readonly scope: ExportScope; readonly tags_to_comment?: boolean }): Promise<{ readonly job: Uid }>;
  clubExport(input: {
    readonly target: string; readonly scope: ExportScope; readonly profile?: "cdj-safe" | "any"; readonly render_edits?: boolean; readonly skip_unsupported?: boolean;
  }): Promise<{ readonly job: Uid }>;
  /** Reads the report JSON a finished job named in `library.job.report`. */
  reportRead(path: string): Promise<ExportReport | RekordboxReport>;

  /** `library-event`s, pushed. Returns an unsubscribe. */
  subscribe(listener: (event: LibraryEvent) => void): () => void;
}

/** Camelot number and letter of a key (docs/library.md, Key notation). */
export function camelot(key: MusicalKey): string {
  const tonic = key.mode === "major" ? key.tonic : (key.tonic + 3) % 12;
  const number = (((7 * tonic) % 12) + 7) % 12 + 1;
  return `${number}${key.mode === "major" ? "B" : "A"}`;
}

const TONICS = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"] as const;
/** Musical notation: C … B, minor with `m`. */
export function musicalKey(key: MusicalKey): string {
  return `${TONICS[((key.tonic % 12) + 12) % 12]}${key.mode === "minor" ? "m" : ""}`;
}

/** The primary location of a track (exactly one is primary). */
export function primaryLocation(track: LibraryTrack): TrackLocation {
  return track.locations.find((location) => location.primary) ?? track.locations[0]!;
}

/** A beats-form grid as the engine's `deck.load` beat grid; markers-form grids are converted by analysis, not here. */
export function gridAsBeatGrid(grid: LibraryGrid): ChangedBeatGrid | null {
  return "beats" in grid ? { beats: grid.beats, bpm: grid.bpm, downbeat_index: grid.downbeat_index, beats_per_bar: grid.beats_per_bar } : null;
}

