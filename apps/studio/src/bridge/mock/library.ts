import { beatTime, type ClipRef } from "../engine";
import {
  LibraryError, primaryLocation, type CrateNode, type EditList, type ExportReport, type ExportReportItem, type ExportScope, type ExportWarningCode, type HistorySession,
  type JobCounts, type LibraryArea, type LibraryBridge, type LibraryClip, type LibraryEvent, type LibraryGrid, type LibraryJobKind, type LibrarySet, type LibraryTrack,
  type OverrideField, type PadPreset, type RekordboxReport, type SortKey, type StoredCue, type TagCatalog, type TrackCues, type TrackMeta, type Uid,
} from "../library";
import { demoLibraryData, freshLocalTracks } from "./demoLibrary";
import { uidSource } from "./ids";
import { matches, pageQuery, runQuery, sortQuery, validateRules, type RuleContext, type SortedQuery } from "./query";

export interface MockLibraryOptions {
  /** Milliseconds each call takes; 0 in tests. */
  readonly latencyMs?: number;
  readonly now?: () => number;
  /** Loads the prepared demo collection (catalog tracks, crates, tags, cues, clips, sets, history). */
  readonly demo?: boolean;
  /**
   * With `demo`, a first run instead: the collection starts empty, and the first scan of Local files adds the demo's local songs as new,
   * not yet analysed or split. Kept apart from the demo's saved changes.
   */
  readonly firstRun?: boolean;
  /** Keeps cues, loops, grids and edit lists across reloads (the browser's localStorage). */
  readonly storage?: Pick<Storage, "getItem" | "setItem">;
}

const CLIP_STORE = "mock-library/clips";
const STORAGE_KEY = "mint-studio.mock-library.v1";
const FIRST_RUN_STORAGE_KEY = "mint-studio.mock-library.first-run.v1";
const SESSION_GAP_MS = 2 * 3_600_000;
const iso = (ms: number) => new Date(ms).toISOString();
/** The app's own plugin id for a file no source lists (docs/library.md). */
const FILE_PLUGIN = "app.mint.studio.file";
const ABSOLUTE_PATH = /^(\/|[A-Za-z]:[\\/])/;
/** A location naming a file on this computer, as the rekordbox export takes it: a file location, or a source's with its file. */
const isFileLocation = (location: LibraryTrack["locations"][number]) => location.plugin_id === FILE_PLUGIN || location.file !== undefined;
const sleep = (ms: number) => (ms > 0 ? new Promise((done) => setTimeout(done, ms)) : Promise.resolve());
const DEFAULT_SORT: readonly SortKey[] = [{ field: "date_added", dir: "desc" }];
/** How many sorted queries the mock keeps (the views on screen and the last few searches). */
const SORTED_QUERIES = 8;

/** A keyed area as saved: what differs from the prepared state, null where a prepared entry was removed. */
type Delta<V> = Record<Uid, V | null>;

/** What the browser keeps between page loads: every keyed area as a delta over the prepared state, tags and history whole. */
interface Stored {
  readonly tracks?: Delta<LibraryTrack>;
  readonly sourceMeta?: Delta<TrackMeta>;
  readonly cues?: Delta<readonly StoredCue[]>;
  readonly grids?: Delta<LibraryGrid>;
  readonly edits?: Delta<EditList>;
  readonly clips?: Delta<LibraryClip>;
  readonly presets?: Delta<PadPreset>;
  readonly sets?: Delta<LibrarySet>;
  readonly nodes?: Delta<CrateNode>;
  readonly entries?: Delta<Uid[]>;
  readonly tags?: TagCatalog;
  readonly sessions?: readonly HistorySession[];
}

/** The keyed areas a save compares with the prepared state; values are replaced, never changed in place, so identity tells a change. */
const AREAS = ["tracks", "sourceMeta", "cues", "grids", "edits", "clips", "presets", "sets", "nodes", "entries"] as const;
type Area = (typeof AREAS)[number];

function delta<V>(current: ReadonlyMap<Uid, V>, prepared: ReadonlyMap<Uid, V>): Delta<V> {
  const out: Delta<V> = {};
  for (const [key, value] of current) if (prepared.get(key) !== value) out[key] = value;
  for (const key of prepared.keys()) if (!current.has(key)) out[key] = null;
  return out;
}

function applyDelta<V>(target: Map<Uid, V>, saved: Delta<V> | undefined): void {
  for (const [key, value] of Object.entries(saved ?? {})) {
    if (value === null) target.delete(key);
    else target.set(key, value);
  }
}

/**
 * An in-memory library (docs/library.md) for the browser and tests, answering in the contract's shapes. It holds no audio: jobs walk
 * through their progress and write realistic reports about the tracks it knows. With `demo` it starts from the prepared demo collection.
 */
export class MockLibrary implements LibraryBridge {
  private readonly listeners = new Set<(event: LibraryEvent) => void>();
  private readonly tracks = new Map<Uid, LibraryTrack>();
  /** Source values of fields the user overrode, so clearing an override restores them. */
  private readonly sourceMeta = new Map<Uid, TrackMeta>();
  private readonly cues = new Map<Uid, readonly StoredCue[]>();
  private readonly grids = new Map<Uid, LibraryGrid>();
  private readonly edits = new Map<Uid, EditList>();
  private readonly clips = new Map<Uid, LibraryClip>();
  private readonly presets = new Map<Uid, PadPreset>();
  private readonly sets = new Map<Uid, LibrarySet>();
  private readonly nodes = new Map<Uid, CrateNode>();
  private readonly entries = new Map<Uid, Uid[]>();
  private readonly sessions: HistorySession[] = [];
  private readonly reports = new Map<string, ExportReport | RekordboxReport>();
  private readonly jobs = new Map<Uid, { readonly key: string; cancelled: boolean }>();
  /** Targets a club export wrote to, and the tracks it copied there. */
  private readonly exported = new Map<string, Set<Uid>>();
  private openSession: Uid | null = null;
  private lastPlayAt = 0;
  private tags: TagCatalog;
  private revision = 0;
  private readonly latencyMs: number;
  private readonly now: () => number;
  private readonly uid: () => string;
  private readonly storage: Pick<Storage, "getItem" | "setItem"> | undefined;
  private readonly storageKey: string;
  /** A first run's songs that the music folder holds and no scan has found yet. */
  private readonly unscanned = new Map<Uid, LibraryTrack>();
  /** The prepared state (demo or empty) a save is measured against. */
  private readonly prepared = new Map<Area, Map<Uid, unknown>>();
  private saveQueued = false;

  constructor(options: MockLibraryOptions = {}) {
    this.latencyMs = options.latencyMs ?? 60;
    this.now = options.now ?? (() => Date.now());
    this.uid = uidSource(this.now);
    this.storage = options.storage;
    const firstRun = options.demo === true && options.firstRun === true;
    this.storageKey = firstRun ? FIRST_RUN_STORAGE_KEY : STORAGE_KEY;
    this.tags = { categories: ["Genre", "Components", "Situation"].map((name, position) => ({ uid: this.uid(), name, position, tags: [] })) };
    if (firstRun) for (const track of freshLocalTracks(this.now())) this.unscanned.set(track.uid, track);
    else if (options.demo) this.loadDemo();
    for (const area of AREAS) this.prepared.set(area, new Map(this.area(area)));
    this.restore();
    for (const uid of this.tracks.keys()) this.unscanned.delete(uid);
  }

  private area(area: Area): Map<Uid, unknown> {
    return this[area] as Map<Uid, unknown>;
  }

  private loadDemo(): void {
    const data = demoLibraryData(this.now());
    for (const track of data.tracks) this.tracks.set(track.uid, track);
    this.tags = data.tags;
    for (const node of data.nodes) this.nodes.set(node.uid, node);
    for (const [crate, list] of data.entries) this.entries.set(crate, [...list]);
    for (const [track, list] of data.cues) this.cues.set(track, list);
    for (const grid of data.grids) this.grids.set(grid.track, grid);
    for (const edit of data.edits) this.edits.set(edit.uid, edit);
    for (const clip of data.clips) this.clips.set(clip.uid, clip);
    for (const preset of data.presets) this.presets.set(preset.uid, preset);
    for (const set of data.sets) this.sets.set(set.uid, set);
    this.sessions.push(...data.sessions);
  }

  /** Applies what an earlier page load saved over the prepared state. */
  private restore(): void {
    const text = this.storage?.getItem(this.storageKey);
    if (!text) return;
    let saved: Stored;
    try {
      saved = JSON.parse(text) as Stored;
    } catch {
      return;
    }
    for (const area of AREAS) applyDelta(this.area(area), saved[area]);
    if (saved.tags) this.tags = saved.tags;
    if (saved.sessions) this.sessions.splice(0, this.sessions.length, ...saved.sessions);
    for (const track of this.cues.keys()) if (!this.tracks.has(track)) this.cues.delete(track);
    for (const track of this.grids.keys()) if (!this.tracks.has(track)) this.grids.delete(track);
    for (const [uid, edit] of this.edits) if (!this.tracks.has(edit.track)) this.edits.delete(uid);
    for (const track of this.tracks.values()) this.reflag(track.uid);
  }

  /** Saves the library once the current change is done, as the desktop app's library is on disk after every write. */
  private persist(): void {
    if (!this.storage || this.saveQueued) return;
    this.saveQueued = true;
    queueMicrotask(() => {
      this.saveQueued = false;
      const saved: Record<string, unknown> = { tags: this.tags, sessions: this.sessions };
      for (const area of AREAS) saved[area] = delta(this.area(area), this.prepared.get(area)!);
      this.storage!.setItem(this.storageKey, JSON.stringify(saved));
    });
  }

  /** Demo and test control: puts a whole track record in the collection, as prepared state (a reload does not keep it). */
  addTrack(track: LibraryTrack): void {
    this.tracks.set(track.uid, track);
    this.prepared.get("tracks")!.set(track.uid, track);
    this.sortedQueries.clear();
  }

  /** Demo control for the mock analyser: stores a finished analysis on the track (identity `content`). */
  applyAnalysis(uid: Uid, change: { readonly analysis: NonNullable<LibraryTrack["analysis"]>; readonly content_hash: string }): void {
    const track = this.tracks.get(uid);
    if (!track) return;
    const grid = this.grids.get(uid);
    const bpm = grid ? ("bpm" in grid ? grid.bpm : grid.markers[0]?.bpm ?? null) : change.analysis.bpm;
    const key = track.overrides.includes("key") ? track.meta.key : change.analysis.key;
    this.put({ ...track, identity: "content", content_hash: change.content_hash, analysis: change.analysis, meta: { ...track.meta, bpm, key } });
  }

  /** Demo control for the mock host: a finished stem split marks the track. */
  markStems(uid: Uid): void {
    const track = this.tracks.get(uid);
    if (track && !track.flags.has_stems) this.put({ ...track, flags: { ...track.flags, has_stems: true } });
  }

  private async answer<T>(value: () => T): Promise<T> {
    await sleep(this.latencyMs);
    return value();
  }

  private emit(event: LibraryEvent): void {
    for (const listener of [...this.listeners]) listener(event);
  }

  private changed(areas: readonly LibraryArea[], tracks?: { added?: Uid[]; updated?: Uid[]; removed?: Uid[] }): void {
    this.revision += 1;
    this.persist();
    this.emit({
      type: "library.changed", revision: this.revision, external: false, areas,
      ...(tracks ? { tracks: { added: tracks.added ?? [], updated: tracks.updated ?? [], removed: tracks.removed ?? [] } } : {}),
    });
  }

  private track(uid: Uid): LibraryTrack {
    const track = this.tracks.get(uid);
    if (!track) throw new LibraryError("not_found", `No track ${uid} in the library.`);
    return track;
  }

  private put(track: LibraryTrack, quiet = false): LibraryTrack {
    const next = { ...track, updated_at: iso(this.now()) };
    this.tracks.set(next.uid, next);
    if (!quiet) this.changed([], { updated: [next.uid] });
    return next;
  }

  /** Keeps `has_cues`, `has_edits` and `grid_locked` in step with the stored lists. */
  private reflag(uid: Uid): void {
    const track = this.tracks.get(uid);
    if (!track) return;
    const flags = {
      ...track.flags, has_cues: (this.cues.get(uid)?.length ?? 0) > 0, grid_locked: this.grids.get(uid)?.locked ?? false,
      has_edits: [...this.edits.values()].some((edit) => edit.track === uid),
    };
    if (flags.has_cues !== track.flags.has_cues || flags.has_edits !== track.flags.has_edits || flags.grid_locked !== track.flags.grid_locked) {
      this.tracks.set(uid, { ...track, flags });
    }
  }

  // Rules and scopes

  private tagNames(): Map<Uid, string> {
    return new Map(this.tags.categories.flatMap((category) => category.tags.map((tag) => [tag.uid, tag.name] as const)));
  }

  private context(): RuleContext {
    return { now: this.now(), tagNames: this.tagNames(), crateMembers: (uid) => this.members(uid, false) };
  }

  /** The tracks a node holds: a crate's entries, a smart crate's matches, a folder's distinct tracks below it. */
  private members(uid: Uid, allowSmart = true): Set<Uid> | "smart" | undefined {
    const node = this.nodes.get(uid);
    if (!node) return undefined;
    if (node.kind === "smart") return allowSmart ? new Set(this.smartRows(node).map((track) => track.uid)) : "smart";
    if (node.kind === "crate") return new Set(this.entries.get(uid) ?? []);
    const out = new Set<Uid>();
    for (const child of this.nodes.values()) {
      if (child.parent !== uid) continue;
      const below = this.members(child.uid, allowSmart);
      if (below instanceof Set) for (const one of below) out.add(one);
    }
    return out;
  }

  private smartRows(node: CrateNode): LibraryTrack[] {
    if (!node.smart) return [];
    const context = this.context();
    const rows = [...this.tracks.values()].filter((track) => matches(track, node.smart!.rules, context));
    const limit = node.smart.limit;
    return limit ? this.firstOf(rows, limit.sort, limit.count, context) : rows;
  }

  /** The first `count` rows in a sort order, paging through `runQuery` (500 a page). */
  private firstOf(rows: readonly LibraryTrack[], sort: readonly SortKey[], count: number, context: RuleContext): LibraryTrack[] {
    const out: LibraryTrack[] = [];
    let cursor: string | undefined;
    while (out.length < count) {
      const page = runQuery(rows, { limit: 500, sort, ...(cursor ? { cursor } : {}) }, context, this.revision, DEFAULT_SORT);
      out.push(...page.tracks);
      if (!page.next) break;
      cursor = page.next;
    }
    return out.slice(0, count);
  }

  private scoped(query: Parameters<LibraryBridge["tracksQuery"]>[0]): { rows: LibraryTrack[]; sort: readonly SortKey[] } {
    const scope = query.scope;
    const all = [...this.tracks.values()];
    if (!scope) return { rows: all, sort: DEFAULT_SORT };
    if ("tracks" in scope) return { rows: scope.tracks.map((uid) => this.tracks.get(uid)).filter((track): track is LibraryTrack => !!track), sort: [{ field: "position", dir: "asc" }] };
    if ("source" in scope) return { rows: all.filter((track) => track.locations.some((location) => location.plugin_id === scope.source)), sort: DEFAULT_SORT };
    if ("history_session" in scope) {
      const session = this.sessions.find((one) => one.uid === scope.history_session);
      if (!session) throw new LibraryError("not_found", "No such history session.");
      const seen = new Set<Uid>();
      const rows = session.plays.filter((play) => play.counted && !seen.has(play.track) && seen.add(play.track)).map((play) => this.tracks.get(play.track)).filter((track): track is LibraryTrack => !!track);
      return { rows, sort: [{ field: "position", dir: "asc" }] };
    }
    const node = this.nodes.get(scope.crate);
    if (!node) throw new LibraryError("not_found", "No such crate.");
    if (node.kind === "crate") {
      const rows = (this.entries.get(node.uid) ?? []).map((uid) => this.tracks.get(uid)).filter((track): track is LibraryTrack => !!track);
      return { rows, sort: [{ field: "position", dir: "asc" }] };
    }
    if (node.kind === "smart") return { rows: this.smartRows(node), sort: node.smart?.limit?.sort ?? DEFAULT_SORT };
    const members = this.members(node.uid);
    return { rows: members instanceof Set ? [...members].map((uid) => this.tracks.get(uid)).filter((track): track is LibraryTrack => !!track) : [], sort: DEFAULT_SORT };
  }

  // Tracks

  /**
   * Pages read the query's sorted rows from here while the library and the minute (relative date rules) are unchanged, so scrolling
   * and the follow-up pages of a search slice one sort instead of sorting the collection again.
   */
  private readonly sortedQueries = new Map<string, SortedQuery>();

  tracksQuery: LibraryBridge["tracksQuery"] = (query) => this.answer(() => {
    const { cursor: _cursor, limit: _limit, facets: _facets, ...shape } = query;
    const key = `${this.revision}/${Math.floor(this.now() / 60_000)}/${JSON.stringify(shape)}`;
    let sorted = this.sortedQueries.get(key);
    if (!sorted) {
      const { rows, sort } = this.scoped(query);
      if (query.sort?.some((one) => one.field === "position") && sort[0]?.field !== "position") throw new LibraryError("invalid_query", "Sorting by position needs a crate or track list scope.");
      sorted = sortQuery(rows, query, this.context(), sort);
      if (this.sortedQueries.size >= SORTED_QUERIES) this.sortedQueries.delete(this.sortedQueries.keys().next().value!);
      this.sortedQueries.set(key, sorted);
    }
    return pageQuery(sorted, query, this.revision);
  });

  tracksGet: LibraryBridge["tracksGet"] = (uids) => this.answer(() => ({ tracks: uids.map((uid) => this.tracks.get(uid)).filter((track): track is LibraryTrack => !!track) }));

  tracksLookup: LibraryBridge["tracksLookup"] = (ref) => this.answer(() => {
    const found = [...this.tracks.values()].find((track) =>
      "content_hash" in ref ? track.content_hash === ref.content_hash : track.locations.some((location) => location.plugin_id === ref.plugin_id && location.track_id === ref.track_id));
    if (!found) throw new LibraryError("not_found", "That track is not in the library.");
    return found;
  });

  tracksEnsure: LibraryBridge["tracksEnsure"] = ({ plugin_id, track, file }) => this.answer(() => {
    const known = [...this.tracks.values()].find((one) => one.locations.some((location) => location.plugin_id === plugin_id && location.track_id === track.id));
    if (known) return known;
    const at = iso(this.now());
    const added: LibraryTrack = {
      uid: this.uid(), identity: "provisional", content_hash: null,
      locations: [{ plugin_id, track_id: track.id, status: "ok", primary: true, seen_at: at, ...(file ? { file } : {}) }],
      meta: {
        title: track.title, artist: track.artist, bpm: null, key: null, ...(track.album ? { album: track.album } : {}),
        ...(track.durationSec ? { duration_ms: Math.round(track.durationSec * 1000) } : {}), ...(track.bpm ? { bpm_hint: track.bpm } : {}), ...(track.key ? { key_hint: track.key } : {}),
      },
      overrides: [], analysis: null, user: { rating: 0, colour: null, comment: "", tags: [] }, stats: { play_count: 0, last_played_at: null },
      flags: { has_stems: false, has_cues: false, has_edits: false, grid_locked: false, missing: false }, added_at: at, updated_at: at,
    };
    this.tracks.set(added.uid, added);
    this.changed([], { added: [added.uid] });
    return added;
  });

  tracksUpdate: LibraryBridge["tracksUpdate"] = (change) => this.answer(() => {
    const track = this.track(change.uid);
    if (change.rating !== undefined && (!Number.isInteger(change.rating) || change.rating < 0 || change.rating > 5)) throw new LibraryError("invalid_argument", "A rating is 0 to 5.");
    if (change.comment !== undefined && change.comment.length > 1024) throw new LibraryError("invalid_argument", "A comment is at most 1024 characters.");
    let meta = track.meta;
    let overrides = [...track.overrides];
    for (const [field, value] of Object.entries(change.overrides ?? {}) as [OverrideField, string | number | { tonic: number; mode: "major" | "minor" } | null][]) {
      if (!this.sourceMeta.has(track.uid)) this.sourceMeta.set(track.uid, track.meta);
      const source = this.sourceMeta.get(track.uid)!;
      if (value === null) {
        overrides = overrides.filter((one) => one !== field);
        meta = { ...meta, [field]: field === "key" ? track.analysis?.key ?? null : source[field] };
      } else {
        if (!overrides.includes(field)) overrides.push(field);
        meta = { ...meta, [field]: value };
      }
    }
    return this.put({
      ...track, meta, overrides,
      user: {
        ...track.user, ...(change.rating !== undefined ? { rating: change.rating } : {}), ...(change.colour !== undefined ? { colour: change.colour } : {}),
        ...(change.comment !== undefined ? { comment: change.comment } : {}),
      },
    });
  });

  tracksTag: LibraryBridge["tracksTag"] = (change) => this.answer(() => {
    const names = this.tagNames();
    const unknown = [...change.add, ...change.remove].find((tag) => !names.has(tag));
    if (unknown) throw new LibraryError("not_found", `No tag ${unknown}.`);
    const updated: Uid[] = [];
    for (const uid of change.uids) {
      const track = this.track(uid);
      const tags = [...track.user.tags.filter((tag) => !change.remove.includes(tag)), ...change.add.filter((tag) => !track.user.tags.includes(tag))];
      this.put({ ...track, user: { ...track.user, tags } }, true);
      updated.push(uid);
    }
    this.changed(["tags"], { updated });
    return { updated: updated.length };
  });

  tracksSetContentHash: LibraryBridge["tracksSetContentHash"] = (change) => this.answer(() => {
    const track = this.track(change.uid);
    const twins = [...this.tracks.values()].filter((one) => one.uid !== change.uid && one.content_hash === change.content_hash);
    for (const twin of twins) {
      this.tracks.delete(twin.uid);
      for (const [crate, list] of this.entries) if (list.includes(twin.uid)) this.entries.set(crate, list.map((uid) => (uid === twin.uid ? change.uid : uid)));
    }
    const locations = [...track.locations, ...twins.flatMap((twin) => twin.locations.map((location) => ({ ...location, primary: false })))];
    this.put({ ...track, content_hash: change.content_hash, identity: "content", locations });
    if (twins.length > 0) {
      this.revision += 1;
      this.emit({ type: "library.changed", revision: this.revision, external: false, merged: twins.map((twin) => ({ from: twin.uid, into: change.uid })), tracks: { added: [], updated: [change.uid], removed: twins.map((twin) => twin.uid) } });
    }
    return { uid: change.uid, merged_from: twins.map((twin) => twin.uid) };
  });

  /**
   * As the app shell's: a `track_id` that is an absolute path is the file the user chose and the location keeps its facts; a file
   * location needs one.
   */
  tracksRelocate: LibraryBridge["tracksRelocate"] = (change) => this.answer(() => {
    const track = this.track(change.uid);
    const chosen = ABSOLUTE_PATH.test(change.track_id);
    if (!chosen && change.plugin_id === FILE_PLUGIN) throw new LibraryError("invalid_argument", `${change.track_id} is not a file you chose`);
    const file = chosen ? { path: change.track_id, size_bytes: change.file?.size_bytes ?? Math.round((track.meta.duration_ms ?? 0) * 40) } : change.file;
    const location = {
      plugin_id: change.plugin_id, track_id: change.track_id, status: "ok" as const, primary: true, seen_at: iso(this.now()), ...(file ? { file } : {}),
    };
    const rest = track.locations.filter((one) => !(one.plugin_id === change.plugin_id && one.track_id === change.track_id)).map((one) => ({ ...one, primary: false }));
    return this.put({ ...track, locations: [location, ...rest], flags: { ...track.flags, missing: false } });
  });

  tracksRemove: LibraryBridge["tracksRemove"] = (uids) => this.answer(() => {
    const removed = uids.filter((uid) => this.tracks.delete(uid));
    for (const [crate, list] of this.entries) this.entries.set(crate, list.filter((uid) => !removed.includes(uid)));
    for (const uid of removed) {
      this.cues.delete(uid);
      this.grids.delete(uid);
    }
    this.changed(["crates"], { removed });
    return { removed: removed.length };
  });

  // Crates

  cratesTree: LibraryBridge["cratesTree"] = () => this.answer(() => ({
    revision: this.revision,
    nodes: [...this.nodes.values()]
      .sort((a, b) => a.position - b.position)
      .map((node) => {
        const members = this.members(node.uid);
        return { ...node, count: members instanceof Set ? members.size : 0 };
      }),
  }));

  private siblings(parent: Uid | null, except?: Uid): CrateNode[] {
    return [...this.nodes.values()].filter((node) => node.parent === parent && node.uid !== except).sort((a, b) => a.position - b.position);
  }

  private checkParent(parent: Uid | null, moving?: Uid): void {
    if (parent === null) return;
    const node = this.nodes.get(parent);
    if (!node) throw new LibraryError("not_found", "No such folder.");
    if (node.kind !== "folder") throw new LibraryError("not_a_folder", `"${node.name}" is not a folder.`);
    for (let at: CrateNode | undefined = node; at && moving; at = at.parent ? this.nodes.get(at.parent) : undefined) {
      if (at.uid === moving) throw new LibraryError("cycle", "A folder cannot move into itself.");
    }
  }

  private checkName(parent: Uid | null, name: string, except?: Uid): void {
    if (!name.trim()) throw new LibraryError("invalid_argument", "A name cannot be empty.");
    if (this.siblings(parent, except).some((node) => node.name.toLowerCase() === name.toLowerCase())) throw new LibraryError("duplicate_name", `"${name}" already exists here.`);
  }

  /** Renumbers a parent's children densely, putting `uid` at `position`. */
  private place(parent: Uid | null, uid: Uid, position: number): void {
    const others = this.siblings(parent, uid);
    others.splice(Math.max(0, Math.min(position, others.length)), 0, this.nodes.get(uid)!);
    others.forEach((node, at) => this.nodes.set(node.uid, { ...node, position: at }));
  }

  cratesCreate: LibraryBridge["cratesCreate"] = (input) => this.answer(() => {
    this.checkParent(input.parent);
    this.checkName(input.parent, input.name);
    if (input.kind === "smart" && !input.smart) throw new LibraryError("invalid_argument", "A smart crate needs rules.");
    if (input.smart) validateRules(input.smart.rules, this.context());
    const node: CrateNode = { uid: this.uid(), parent: input.parent, kind: input.kind, name: input.name.trim(), position: 0, count: 0, ...(input.smart ? { smart: input.smart } : {}) };
    this.nodes.set(node.uid, node);
    if (node.kind === "crate") this.entries.set(node.uid, []);
    this.place(node.parent, node.uid, input.position ?? Number.MAX_SAFE_INTEGER);
    this.changed(["crates"]);
    return this.nodes.get(node.uid)!;
  });

  cratesUpdate: LibraryBridge["cratesUpdate"] = (change) => this.answer(() => {
    const node = this.nodes.get(change.uid);
    if (!node) throw new LibraryError("not_found", "No such crate.");
    const parent = change.parent !== undefined ? change.parent : node.parent;
    if (change.parent !== undefined) this.checkParent(change.parent, node.uid);
    if (change.name !== undefined || parent !== node.parent) this.checkName(parent, change.name ?? node.name, node.uid);
    if (change.smart !== undefined) {
      if (node.kind !== "smart") throw new LibraryError("invalid_argument", "Only a smart crate has rules.");
      validateRules(change.smart.rules, this.context());
    }
    const next: CrateNode = { ...node, ...(change.name !== undefined ? { name: change.name.trim() } : {}), parent, ...(change.smart !== undefined ? { smart: change.smart } : {}) };
    this.nodes.set(next.uid, next);
    if (parent !== node.parent) this.siblings(node.parent).forEach((one, at) => this.nodes.set(one.uid, { ...one, position: at }));
    this.place(parent, next.uid, change.position ?? (parent !== node.parent ? Number.MAX_SAFE_INTEGER : node.position));
    this.changed(["crates"]);
    return this.nodes.get(next.uid)!;
  });

  cratesDelete: LibraryBridge["cratesDelete"] = (uid) => this.answer(() => {
    const node = this.nodes.get(uid);
    if (!node) throw new LibraryError("not_found", "No such crate.");
    const doomed = [uid];
    for (let at = 0; at < doomed.length; at += 1) for (const one of this.nodes.values()) if (one.parent === doomed[at]) doomed.push(one.uid);
    for (const one of doomed) {
      this.nodes.delete(one);
      this.entries.delete(one);
    }
    this.siblings(node.parent).forEach((one, at) => this.nodes.set(one.uid, { ...one, position: at }));
    this.changed(["crates"]);
    return { deleted: doomed.length };
  });

  private crate(uid: Uid): Uid[] {
    const node = this.nodes.get(uid);
    if (!node) throw new LibraryError("not_found", "No such crate.");
    if (node.kind !== "crate") throw new LibraryError("invalid_argument", node.kind === "folder" ? "A folder holds crates, not tracks." : "A smart crate fills itself from its rules.");
    return this.entries.get(uid) ?? [];
  }

  cratesAdd: LibraryBridge["cratesAdd"] = (change) => this.answer(() => {
    const list = [...this.crate(change.crate)];
    for (const uid of change.tracks) this.track(uid);
    const fresh = [...new Set(change.tracks)].filter((uid) => !list.includes(uid));
    list.splice(Math.min(change.position ?? list.length, list.length), 0, ...fresh);
    this.entries.set(change.crate, list);
    this.changed(["crates"]);
    return { added: fresh.length, already_present: change.tracks.length - fresh.length };
  });

  cratesRemove: LibraryBridge["cratesRemove"] = (change) => this.answer(() => {
    const list = this.crate(change.crate);
    const kept = list.filter((uid) => !change.tracks.includes(uid));
    this.entries.set(change.crate, kept);
    this.changed(["crates"]);
    return { removed: list.length - kept.length };
  });

  cratesReorder: LibraryBridge["cratesReorder"] = (change) => this.answer(() => {
    const list = this.crate(change.crate);
    if (list.length !== change.tracks.length || !list.every((uid) => change.tracks.includes(uid))) throw new LibraryError("invalid_argument", "The new order must hold the crate's tracks.");
    this.entries.set(change.crate, [...change.tracks]);
    this.changed(["crates"]);
  });

  // Tags

  tagsCatalog: LibraryBridge["tagsCatalog"] = () => this.answer(() => {
    const counts = new Map<Uid, number>();
    for (const track of this.tracks.values()) for (const tag of track.user.tags) counts.set(tag, (counts.get(tag) ?? 0) + 1);
    return { categories: this.tags.categories.map((category) => ({ ...category, tags: category.tags.map((tag) => ({ ...tag, count: counts.get(tag.uid) ?? 0 })) })) };
  });

  tagsCreateCategory: LibraryBridge["tagsCreateCategory"] = (input) => this.answer(() => {
    if (this.tags.categories.some((one) => one.name.toLowerCase() === input.name.toLowerCase())) throw new LibraryError("duplicate_name", `"${input.name}" already exists.`);
    const category = { uid: this.uid(), name: input.name, position: input.position ?? this.tags.categories.length, tags: [] };
    this.tags = { categories: [...this.tags.categories, category] };
    this.changed(["tags"]);
    return category;
  });

  tagsCreate: LibraryBridge["tagsCreate"] = (input) => this.answer(() => {
    const category = this.tags.categories.find((one) => one.uid === input.category);
    if (!category) throw new LibraryError("not_found", "No such tag category.");
    if (category.tags.some((tag) => tag.name.toLowerCase() === input.name.toLowerCase())) throw new LibraryError("duplicate_name", `"${input.name}" is already a ${category.name} tag.`);
    const tag = { uid: this.uid(), name: input.name, position: input.position ?? category.tags.length, count: 0 };
    this.tags = { categories: this.tags.categories.map((one) => (one === category ? { ...one, tags: [...one.tags, tag] } : one)) };
    this.changed(["tags"]);
    return tag;
  });

  tagsUpdate: LibraryBridge["tagsUpdate"] = (change) => this.answer(() => {
    const home = this.tags.categories.find((category) => category.tags.some((tag) => tag.uid === change.uid));
    const tag = home?.tags.find((one) => one.uid === change.uid);
    if (!home || !tag) throw new LibraryError("not_found", "No such tag.");
    const target = change.category ?? home.uid;
    const into = this.tags.categories.find((category) => category.uid === target);
    if (!into) throw new LibraryError("not_found", "No such tag category.");
    const name = change.name ?? tag.name;
    if (into.tags.some((one) => one.uid !== tag.uid && one.name.toLowerCase() === name.toLowerCase())) throw new LibraryError("duplicate_name", `"${name}" is already a ${into.name} tag.`);
    const next = { ...tag, name, ...(change.position !== undefined ? { position: change.position } : {}) };
    this.tags = {
      categories: this.tags.categories.map((category) => {
        const tags = category.tags.filter((other) => other.uid !== change.uid);
        return { ...category, tags: category.uid === target ? [...tags, next].sort((a, b) => a.position - b.position) : tags };
      }),
    };
    this.changed(["tags"]);
    return next;
  });

  tagsDelete: LibraryBridge["tagsDelete"] = (uid) => this.answer(() => {
    const category = this.tags.categories.find((one) => one.uid === uid);
    const doomed = new Set(category ? category.tags.map((tag) => tag.uid) : [uid]);
    if (!category && !this.tagNames().has(uid)) throw new LibraryError("not_found", "No such tag or category.");
    this.tags = { categories: this.tags.categories.filter((one) => one.uid !== uid).map((one) => ({ ...one, tags: one.tags.filter((tag) => !doomed.has(tag.uid)) })) };
    for (const track of this.tracks.values()) {
      if (track.user.tags.some((tag) => doomed.has(tag))) this.tracks.set(track.uid, { ...track, user: { ...track.user, tags: track.user.tags.filter((tag) => !doomed.has(tag)) } });
    }
    this.changed(["tags"]);
    return { deleted: doomed.size + (category ? 1 : 0) };
  });

  // Cues

  cuesGet: LibraryBridge["cuesGet"] = (track) => this.answer(() => ({ track, cues: this.cues.get(track) ?? [] }));

  cuesPut: LibraryBridge["cuesPut"] = (input) => this.answer(() => {
    const track = this.track(input.track);
    if (input.cues.filter((cue) => cue.active_loop).length > 1) throw new LibraryError("invalid_argument", "Only one loop can be the active loop.");
    if (input.cues.some((cue) => cue.active_loop && !cue.loop)) throw new LibraryError("invalid_argument", "The active loop must be a loop.");
    const duration = track.meta.duration_ms;
    if (duration !== undefined && input.cues.some((cue) => cue.position_ms > duration)) throw new LibraryError("invalid_argument", "A cue lies beyond the end of the track.");
    const keys = new Set<string>();
    for (const cue of input.cues) {
      const key = `${cue.kind}/${cue.index ?? cue.uid}`;
      if (keys.has(key)) throw new LibraryError("invalid_argument", `Two ${cue.kind} cues share index ${cue.index}.`);
      keys.add(key);
    }
    return this.storeCues(input);
  });

  private storeCues(input: TrackCues): TrackCues {
    this.cues.set(input.track, input.cues);
    this.reflag(input.track);
    this.changed(["cues"], { updated: [input.track] });
    return input;
  }

  cuesSaveDeck: LibraryBridge["cuesSaveDeck"] = ({ track, cues_changed, beat_grid }) => this.answer(() => {
    const stored = this.cues.get(track) ?? [];
    const keep = (kind: StoredCue["kind"], index: number | undefined) => stored.find((cue) => cue.kind === kind && cue.index === index);
    const msAt = (beat: number) => (beat_grid ? beatTime(beat_grid, beat) * 1000 : 0);
    const next: StoredCue[] = stored.filter((cue) => cue.kind === "memory");
    const point = keep("cue", undefined);
    if (point || cues_changed.cue_point.ms > 0) {
      next.push({ uid: point?.uid ?? this.uid(), kind: "cue", name: point?.name ?? "", colour: point?.colour ?? null, position_ms: cues_changed.cue_point.ms, position_beats: cues_changed.cue_point.beat, loop: null, active_loop: false });
    }
    for (const hot of cues_changed.hot_cues) {
      const was = keep("hot", hot.index);
      next.push({ uid: was?.uid ?? this.uid(), kind: "hot", index: hot.index, name: was?.name ?? "", colour: was?.colour ?? null, position_ms: hot.ms, position_beats: hot.beat, loop: null, active_loop: false });
    }
    for (const loop of cues_changed.saved_loops) {
      const was = keep("loop", loop.index);
      next.push({
        uid: was?.uid ?? this.uid(), kind: "loop", index: loop.index, name: was?.name ?? "", colour: was?.colour ?? null, position_ms: loop.start_ms, position_beats: loop.start_beat,
        loop: { length_ms: msAt(loop.start_beat + loop.beats) - msAt(loop.start_beat), length_beats: loop.beats }, active_loop: was?.active_loop ?? false,
      });
    }
    return this.storeCues({ track, cues: next });
  });

  cuesForDeck: LibraryBridge["cuesForDeck"] = (track) => this.answer(() => {
    const cues = this.cues.get(track) ?? [];
    const point = cues.find((cue) => cue.kind === "cue");
    return {
      ...(point ? { cue_point: { ms: point.position_ms } } : {}),
      hot_cues: cues.filter((cue) => cue.kind === "hot" && cue.index !== undefined).map((cue) => ({ index: cue.index!, position: { ms: cue.position_ms } })),
      saved_loops: cues
        .filter((cue) => cue.kind === "loop" && cue.index !== undefined && cue.loop !== null && cue.loop.length_beats !== null)
        .map((cue) => ({ index: cue.index!, start: { ms: cue.position_ms }, beats: cue.loop!.length_beats! })),
    };
  });

  // Grids

  gridGet: LibraryBridge["gridGet"] = (track) => this.answer(() => this.grids.get(track) ?? null);

  private storeGrid(grid: LibraryGrid): LibraryGrid {
    this.grids.set(grid.track, grid);
    const track = this.tracks.get(grid.track);
    if (track) {
      const bpm = "bpm" in grid ? grid.bpm : grid.markers[0]?.bpm ?? track.meta.bpm;
      this.tracks.set(track.uid, { ...track, meta: { ...track.meta, bpm }, flags: { ...track.flags, grid_locked: grid.locked } });
    }
    this.changed(["grids"], { updated: [grid.track] });
    return grid;
  }

  private unlocked(track: Uid): void {
    if (this.grids.get(track)?.locked) throw new LibraryError("grid_locked", "Grid is locked");
  }

  gridPut: LibraryBridge["gridPut"] = (grid) => this.answer(() => {
    this.track(grid.track);
    if (grid.beats_per_bar < 2 || grid.beats_per_bar > 12) throw new LibraryError("invalid_argument", "beats_per_bar is 2 to 12.");
    this.unlocked(grid.track);
    return this.storeGrid({ ...grid, updated_at: iso(this.now()) });
  });

  gridLock: LibraryBridge["gridLock"] = ({ track, locked, beat_grid }) => this.answer(() => {
    const stored = this.grids.get(track);
    if (stored) return this.storeGrid({ ...stored, locked, updated_at: iso(this.now()) });
    if (!beat_grid) throw new LibraryError("invalid_argument", "Locking a track without an override needs its grid.");
    return this.storeGrid({
      track, beats_per_bar: beat_grid.beats_per_bar, locked, origin: "analysis", updated_at: iso(this.now()),
      beats: beat_grid.beats, bpm: beat_grid.bpm, downbeat_index: beat_grid.downbeat_index,
    });
  });

  gridClear: LibraryBridge["gridClear"] = (track) => this.answer(() => {
    this.unlocked(track);
    this.grids.delete(track);
    const entry = this.tracks.get(track);
    if (entry) this.tracks.set(track, { ...entry, meta: { ...entry.meta, bpm: entry.analysis?.bpm ?? null }, flags: { ...entry.flags, grid_locked: false } });
    this.changed(["grids"], { updated: [track] });
  });

  gridSaveDeck: LibraryBridge["gridSaveDeck"] = ({ track, beat_grid }) => this.answer(() => {
    this.unlocked(track);
    if (beat_grid === null) {
      this.grids.delete(track);
      this.changed(["grids"], { updated: [track] });
      return null;
    }
    return this.storeGrid({
      track, beats_per_bar: beat_grid.beats_per_bar, locked: false, origin: "user", updated_at: iso(this.now()),
      beats: beat_grid.beats, bpm: beat_grid.bpm, downbeat_index: beat_grid.downbeat_index,
    });
  });

  // Edit lists

  editsList: LibraryBridge["editsList"] = (track) => this.answer(() => ({ edit_lists: [...this.edits.values()].filter((edit) => edit.track === track).sort((a, b) => a.position - b.position) }));

  editsPut: LibraryBridge["editsPut"] = (edit) => this.answer(() => {
    this.track(edit.track);
    if (edit.regions.length < 1 || edit.regions.length > 512) throw new LibraryError("invalid_argument", "An edit list has 1 to 512 regions.");
    const bar = edit.beats_per_bar;
    const off = edit.regions.find((region) => region.source_beat % bar !== 0 || region.beats % bar !== 0 || region.beats < 1);
    if (off) throw new LibraryError("invalid_argument", `Regions start on a downbeat and last whole bars (bar of ${bar} beats).`);
    const next = { ...edit, updated_at: iso(this.now()) };
    this.edits.set(next.uid, next);
    this.reflag(next.track);
    this.changed(["edits"], { updated: [next.track] });
    return next;
  });

  editsDelete: LibraryBridge["editsDelete"] = (uid) => this.answer(() => {
    const edit = this.edits.get(uid);
    const deleted = this.edits.delete(uid) ? 1 : 0;
    if (edit) this.reflag(edit.track);
    this.changed(["edits"]);
    return { deleted };
  });

  // Clips and pad presets

  clipsList: LibraryBridge["clipsList"] = () => this.answer(() => ({ clips: [...this.clips.values()] }));

  clipsImport: LibraryBridge["clipsImport"] = (input) => this.answer(() => {
    const name = input.name ?? input.path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, "") ?? "Imported clip";
    if (!/\.(wav|aiff?|flac|mp3)$/i.test(input.path)) throw new LibraryError("invalid_argument", "Clips import from WAV, AIFF, FLAC or MP3.");
    if (input.bpm === undefined || input.beats === undefined) throw new LibraryError("invalid_argument", "Give the clip's tempo and length in beats.");
    const uid = this.uid();
    const clip: LibraryClip = {
      uid, name: name.slice(0, 64), colour: null, file: `${uid}.flac`, format: "flac", sample_rate: 44100, channels: 2, frames: Math.round(((input.beats * 60) / input.bpm) * 44100),
      bpm: input.bpm, beats: input.beats, start_ms: 0, beats_per_bar: 4, key: null, origin: "imported", imported_name: input.path.split(/[\\/]/).pop() ?? input.path,
      gain_db: 0, created_at: iso(this.now()),
    };
    this.clips.set(uid, clip);
    this.changed(["clips"]);
    return clip;
  });

  clipsIncomingPath: LibraryBridge["clipsIncomingPath"] = () => this.answer(() => `${CLIP_STORE}/.incoming/${this.uid()}.wav`);

  clipsAddCaptured: LibraryBridge["clipsAddCaptured"] = ({ clip_captured, track, name, colour }) => this.answer(() => {
    const uid = this.uid();
    const source = this.track(track);
    const clip: LibraryClip = {
      uid, name: name ?? `${source.meta.title} ${clip_captured.clip.beats} beats`, colour: colour ?? null, file: `${uid}.wav`, format: "wav", sample_rate: 48000, channels: 2,
      frames: clip_captured.frames, bpm: clip_captured.clip.bpm, beats: clip_captured.clip.beats, start_ms: 0, beats_per_bar: 4, key: source.meta.key, origin: "captured",
      source: { track, content_hash: source.content_hash ?? "0".repeat(64), stems: clip_captured.stems, source_regions: clip_captured.source_regions }, gain_db: 0, created_at: iso(this.now()),
    };
    this.clips.set(uid, clip);
    this.changed(["clips"]);
    return clip;
  });

  clipsUpdate: LibraryBridge["clipsUpdate"] = (change) => this.answer(() => {
    const clip = this.clips.get(change.uid);
    if (!clip) throw new LibraryError("not_found", "No such clip.");
    const next: LibraryClip = {
      ...clip, ...(change.name !== undefined ? { name: change.name } : {}), ...(change.colour !== undefined ? { colour: change.colour } : {}),
      ...(change.gain_db !== undefined ? { gain_db: change.gain_db } : {}), ...(change.bpm !== undefined ? { bpm: change.bpm } : {}), ...(change.beats !== undefined ? { beats: change.beats } : {}),
    };
    this.clips.set(next.uid, next);
    this.changed(["clips"]);
    return next;
  });

  clipsDelete: LibraryBridge["clipsDelete"] = (uid) => this.answer(() => {
    const deleted = this.clips.delete(uid) ? 1 : 0;
    for (const preset of this.presets.values()) {
      if (preset.pads.some((pad) => pad.clip === uid)) this.presets.set(preset.uid, { ...preset, pads: preset.pads.filter((pad) => pad.clip !== uid) });
    }
    this.changed(["clips", "pad_presets"]);
    return { deleted };
  });

  clipRef = (clip: LibraryClip): Promise<ClipRef> =>
    this.answer(() => ({ path: `${CLIP_STORE}/${clip.file}`, bpm: clip.bpm, beats: clip.beats, start_ms: clip.start_ms, gain_db: clip.gain_db }));

  padsList: LibraryBridge["padsList"] = () => this.answer(() => ({ presets: [...this.presets.values()] }));
  padsPut: LibraryBridge["padsPut"] = (preset) => this.answer(() => {
    const unknown = preset.pads.find((pad) => !this.clips.has(pad.clip));
    if (unknown) throw new LibraryError("not_found", `Pad ${unknown.row}/${unknown.column} names a clip that is not in the library.`);
    const cells = new Set(preset.pads.map((pad) => `${pad.row}/${pad.column}`));
    if (cells.size !== preset.pads.length) throw new LibraryError("invalid_argument", "Two assignments share a pad.");
    const next = { ...preset, updated_at: iso(this.now()) };
    this.presets.set(preset.uid, next);
    this.changed(["pad_presets"]);
    return next;
  });
  padsDelete: LibraryBridge["padsDelete"] = (uid) => this.answer(() => {
    const deleted = this.presets.delete(uid) ? 1 : 0;
    this.changed(["pad_presets"]);
    return { deleted };
  });

  // Sets

  setsList: LibraryBridge["setsList"] = () => this.answer(() => ({
    sets: [...this.sets.values()].sort((a, b) => b.updated_at.localeCompare(a.updated_at)).map(({ uid, name, updated_at }) => ({ uid, name, updated_at })),
  }));
  setsGet: LibraryBridge["setsGet"] = (uid) => this.answer(() => {
    const set = this.sets.get(uid);
    if (!set) throw new LibraryError("not_found", "No such set.");
    return set;
  });
  setsPut: LibraryBridge["setsPut"] = (set) => this.answer(() => {
    if ([...this.sets.values()].some((one) => one.uid !== set.uid && one.name.toLowerCase() === set.name.toLowerCase())) throw new LibraryError("duplicate_name", `A set called "${set.name}" exists.`);
    const next = { ...set, updated_at: iso(this.now()) };
    this.sets.set(set.uid, next);
    this.changed(["sets"]);
    return next;
  });
  setsDelete: LibraryBridge["setsDelete"] = (uid) => this.answer(() => {
    const deleted = this.sets.delete(uid) ? 1 : 0;
    this.changed(["sets"]);
    return { deleted };
  });

  // History

  historySessions: LibraryBridge["historySessions"] = (page) => this.answer(() => {
    const before = page.before === undefined ? null : this.sessions.find((one) => one.uid === page.before);
    if (before === undefined) throw new LibraryError("not_found", `No history session ${page.before}.`);
    return {
      sessions: this.sessions
        .filter((session) => !before || session.started_at < before.started_at)
        .sort((a, b) => b.started_at.localeCompare(a.started_at))
        .slice(0, page.limit)
        .map((session) => ({ uid: session.uid, name: session.name, started_at: session.started_at, ended_at: session.ended_at, plays: session.plays.filter((play) => play.counted).length })),
    };
  });

  historyGet: LibraryBridge["historyGet"] = (uid) => this.answer(() => {
    const session = this.sessions.find((one) => one.uid === uid);
    if (!session) throw new LibraryError("not_found", "No such history session.");
    return session;
  });

  private session(uid: Uid): HistorySession {
    const at = this.sessions.findIndex((one) => one.uid === uid);
    if (at < 0) throw new LibraryError("not_found", "No such history session.");
    return this.sessions[at]!;
  }

  private replaceSession(next: HistorySession): void {
    this.sessions[this.sessions.findIndex((one) => one.uid === next.uid)] = next;
  }

  /** One play per deck and start: later calls for the same play update its audible time (a pause), `ended` closes it. */
  historyRecordPlay: LibraryBridge["historyRecordPlay"] = (input) => this.answer(() => {
    const track = this.track(input.track);
    const now = this.now();
    let session = this.openSession ? this.session(this.openSession) : null;
    const existing = session?.plays.find((one) => one.deck === input.deck && one.started_at === input.started_at && one.track === input.track);
    if (!existing && (!session || now - this.lastPlayAt > SESSION_GAP_MS)) {
      if (session) this.replaceSession({ ...session, ended_at: iso(this.lastPlayAt) });
      session = { uid: this.uid(), name: "", started_at: input.started_at, ended_at: null, plays: [] };
      this.sessions.push(session);
      this.openSession = session.uid;
    }
    this.lastPlayAt = now;
    const counted = input.played_ms >= 30_000;
    const play = { uid: existing?.uid ?? this.uid(), track: input.track, deck: input.deck, started_at: input.started_at, played_ms: Math.round(input.played_ms), counted, ...(input.edit_list ? { edit_list: input.edit_list } : {}) };
    const plays = existing ? session!.plays.map((one) => (one.uid === existing.uid ? play : one)) : [...session!.plays, play];
    this.replaceSession({ ...session!, plays });
    if (counted && !existing?.counted) this.put({ ...track, stats: { play_count: track.stats.play_count + 1, last_played_at: input.started_at } }, true);
    this.changed(["history"], counted && !existing?.counted ? { updated: [track.uid] } : undefined);
    return { play: play.uid, counted };
  });

  historyEndSession: LibraryBridge["historyEndSession"] = () => this.answer(() => {
    if (!this.openSession) return;
    const session = this.session(this.openSession);
    this.replaceSession({ ...session, ended_at: iso(this.now()) });
    this.openSession = null;
    this.changed(["history"]);
  });

  historyRename: LibraryBridge["historyRename"] = (change) => this.answer(() => {
    if (change.name.length > 128) throw new LibraryError("invalid_argument", "A session name is at most 128 characters.");
    this.replaceSession({ ...this.session(change.uid), name: change.name });
    this.changed(["history"]);
  });

  historyDelete: LibraryBridge["historyDelete"] = (uid) => this.answer(() => {
    this.session(uid);
    this.sessions.splice(this.sessions.findIndex((one) => one.uid === uid), 1);
    if (this.openSession === uid) this.openSession = null;
    this.changed(["history"]);
  });

  // Jobs

  /** Milliseconds between progress events of a job (at most 4 a second, as the contract allows). */
  private get step(): number {
    return this.latencyMs > 0 ? 250 : 0;
  }

  /**
   * Runs a job: `running` events through `steps`, then `finish` gives the end (counts and report), or the job ends `cancelled`.
   * `key` refuses a second job of the same kind and source (`busy`).
   */
  private startJob(kind: LibraryJobKind, key: string, options: {
    readonly source?: string; readonly total: number; readonly steps: number; readonly totalKnownAt?: number;
    readonly counts?: (done: number) => JobCounts; readonly finish: () => { counts?: JobCounts; report?: string };
  }): { job: Uid } {
    if ([...this.jobs.values()].some((one) => one.key === key)) throw new LibraryError("busy", "That job is already running.");
    const job = this.uid();
    const state = { key, cancelled: false };
    this.jobs.set(job, state);
    const base = { type: "library.job" as const, job, kind, ...(options.source ? { source: options.source } : {}) };
    const run = async () => {
      for (let at = 0; at <= options.steps; at += 1) {
        await sleep(this.step);
        if (state.cancelled) {
          this.jobs.delete(job);
          this.emit({ ...base, state: "cancelled", done: Math.round((options.total * at) / options.steps), total: options.total });
          return;
        }
        if (at === options.steps) break;
        const done = Math.round((options.total * at) / options.steps);
        const total = at < (options.totalKnownAt ?? 0) ? null : options.total;
        this.emit({ ...base, state: "running", done, total, ...(options.counts ? { counts: options.counts(done) } : {}) });
      }
      this.jobs.delete(job);
      try {
        const end = options.finish();
        this.emit({ ...base, state: "done", done: options.total, total: options.total, ...(end.counts ? { counts: end.counts } : {}), ...(end.report ? { report: end.report } : {}) });
      } catch (error) {
        const failure = error instanceof LibraryError ? error : new LibraryError("io_failed", String(error));
        this.emit({ ...base, state: "failed", done: 0, total: options.total, error: { code: failure.code, message: failure.message } });
      }
    };
    void run();
    return { job };
  }

  scanStart: LibraryBridge["scanStart"] = (input) => this.answer(() => {
    const located = [...this.tracks.values()].filter((track) => track.locations.some((location) => location.plugin_id === input.plugin_id));
    if (!input.plugin_id.endsWith("local-files")) throw new LibraryError("invalid_argument", "This source has no index: its tracks enter the library as you use them.");
    // A first run's folder: songs no scan has found yet are added; the rest are the scan of a library that already holds them.
    const found = [...this.unscanned.values()].filter((track) => track.locations.some((location) => location.plugin_id === input.plugin_id));
    const missing = located.filter((track) => track.flags.missing).length;
    const total = located.length + found.length;
    const updated = input.full ? located.length - missing : Math.min(12, located.length);
    const share = (count: number, seen: number) => Math.round((count * seen) / Math.max(1, total));
    const counts = (seen: number): JobCounts => ({
      seen, added: share(found.length, seen), updated: share(updated, seen), unchanged: Math.max(0, seen - share(found.length, seen) - share(updated, seen)), missing: 0, failed: 0,
    });
    return this.startJob("scan", `scan/${input.plugin_id}`, {
      source: input.plugin_id, total, steps: 12, totalKnownAt: 2, counts,
      finish: () => {
        const at = iso(this.now());
        for (const track of found) {
          this.tracks.set(track.uid, { ...track, added_at: at, updated_at: at });
          this.unscanned.delete(track.uid);
        }
        this.changed([], { added: found.map((track) => track.uid), updated: located.slice(0, updated).map((track) => track.uid) });
        return { counts: { seen: total, added: found.length, updated, unchanged: located.length - updated - missing, missing, relinked: 0, failed: 0 } };
      },
    });
  });

  jobCancel: LibraryBridge["jobCancel"] = (job) => this.answer(() => {
    const state = this.jobs.get(job);
    if (!state) throw new LibraryError("not_found", "That job is not running.");
    state.cancelled = true;
  });

  private reportPath(direction: string): string {
    return `mock-library/reports/${direction}-${iso(this.now()).replace(/[:.]/g, "-")}.json`;
  }

  /**
   * A saved set's songs as library track uids in song order (a song played twice is listed twice): by source location, else content
   * hash. A song whose track is not in the library refuses the export, as the library does.
   */
  private setSongs(uid: Uid): Uid[] {
    const set = this.sets.get(uid);
    if (!set) throw new LibraryError("not_found", `No set ${uid}.`);
    const tracks = set.arrangement.songs.map((song) => [...this.tracks.values()].find((track) =>
      track.locations.some((location) => location.plugin_id === song.track.plugin_id && location.track_id === song.track.track_id))
      ?? [...this.tracks.values()].find((track) => track.content_hash === song.track_hash));
    const missing = tracks.filter((track) => !track).length;
    if (missing > 0) throw new LibraryError("not_found", `${missing} song(s) of the set "${set.name}" are not in the library; add them first.`);
    return tracks.map((track) => track!.uid);
  }

  /** The tracks of an export scope: all, the members of crate-tree nodes, listed tracks, or a saved set's songs (once each). */
  private scopeTracks(scope: ExportScope): LibraryTrack[] {
    if (scope === "all") return [...this.tracks.values()];
    if ("tracks" in scope) return scope.tracks.map((uid) => this.track(uid));
    if ("set" in scope) return [...new Set(this.setSongs(scope.set))].map((uid) => this.track(uid));
    const uids = new Set<Uid>();
    for (const node of scope.nodes) {
      const members = this.members(node);
      if (members === undefined) throw new LibraryError("not_found", "No such crate.");
      if (members instanceof Set) for (const uid of members) uids.add(uid);
    }
    return [...uids].map((uid) => this.track(uid));
  }

  rekordboxImport: LibraryBridge["rekordboxImport"] = (input) => this.answer(() => {
    if (!/\.xml$/i.test(input.path)) throw new LibraryError("xml_invalid", `${input.path} is not a rekordbox XML file.`);
    if (input.into_folder) this.checkParent(input.into_folder);
    const local = [...this.tracks.values()].filter((track) => track.locations.some((location) => location.file) && !track.flags.missing);
    const matched = local.filter((_, at) => at % 4 === 1).slice(0, 380);
    const started = iso(this.now());
    return this.startJob("rekordbox_import", "rekordbox_import", {
      total: matched.length + 8, steps: 10,
      finish: () => {
        const at = iso(this.now());
        const created: LibraryTrack[] = Array.from({ length: 8 }, (_, n) => ({
          uid: this.uid(), identity: "provisional", content_hash: null,
          locations: [{ plugin_id: "app.mint.studio.file", track_id: `D:/Old Laptop/Music/Promo ${n + 1}.mp3`, status: "missing", primary: true, seen_at: at }],
          meta: { title: `Promo ${n + 1}`, artist: "", bpm: null, key: null, bpm_hint: 122 + n, duration_ms: 360_000 + n * 7_000 },
          overrides: [], analysis: null, user: { rating: 0, colour: null, comment: "Imported from rekordbox", tags: [] }, stats: { play_count: 0, last_played_at: null },
          flags: { has_stems: false, has_cues: true, has_edits: false, grid_locked: false, missing: true }, added_at: at, updated_at: at,
        }));
        for (const track of created) this.tracks.set(track.uid, track);
        // The mock XML marks the promos only (the matched songs come with playlists, no marks): three hot cues, a memory cue and a grid
        // each, from the XML's tempo. The report counts what was stored.
        for (const track of created) {
          const beatMs = 60_000 / track.meta.bpm_hint!;
          const cue = (kind: "hot" | "memory", beat: number, index?: number): StoredCue => ({
            uid: this.uid(), kind, ...(index !== undefined ? { index } : {}), name: "", colour: null, position_ms: Math.round(beat * beatMs), position_beats: beat, loop: null, active_loop: false,
          });
          this.cues.set(track.uid, [cue("hot", 16, 1), cue("hot", 64, 2), cue("hot", 128, 3), cue("memory", 32)]);
          if (input.grids !== "keep_analysis") {
            const beats = Array.from({ length: Math.floor(track.meta.duration_ms! / beatMs) }, (_, at) => Math.round(at * beatMs) / 1000);
            this.grids.set(track.uid, { track: track.uid, beats_per_bar: 4, locked: false, origin: "rekordbox", updated_at: at, beats, bpm: track.meta.bpm_hint!, downbeat_index: 0 });
          }
        }
        const importedCues = created.flatMap((track) => this.cues.get(track.uid) ?? []);
        const folderName = (() => {
          // As the library names it: "rekordbox YYYY-MM-DD HH:MM" in local time.
          const when = new Date(this.now());
          const two = (n: number) => String(n).padStart(2, "0");
          const stamp = `rekordbox ${when.getFullYear()}-${two(when.getMonth() + 1)}-${two(when.getDate())} ${two(when.getHours())}:${two(when.getMinutes())}`;
          let name = stamp;
          for (let n = 2; this.siblings(input.into_folder ?? null).some((node) => node.name.toLowerCase() === name.toLowerCase()); n += 1) name = `${stamp} (${n})`;
          return name;
        })();
        const folder: CrateNode = { uid: this.uid(), parent: input.into_folder ?? null, kind: "folder", name: folderName, position: 0, count: 0 };
        this.nodes.set(folder.uid, folder);
        this.place(folder.parent, folder.uid, Number.MAX_SAFE_INTEGER);
        const lists = [["Club classics", 0], ["Warm-up 2025", 1], ["Promos", 2]] as const;
        for (const [name, offset] of lists) {
          const crate: CrateNode = { uid: this.uid(), parent: folder.uid, kind: "crate", name, position: offset, count: 0 };
          this.nodes.set(crate.uid, crate);
          this.entries.set(crate.uid, offset === 2 ? created.map((track) => track.uid) : matched.filter((_, at2) => at2 % 3 === offset).slice(0, 60).map((track) => track.uid));
        }
        const playlistEntries = lists.reduce((sum, [, offset]) => sum + (offset === 2 ? created.length : Math.min(60, matched.filter((_, at2) => at2 % 3 === offset).length)), 0);
        const report: RekordboxReport = {
          schema_version: 1, direction: "import", file: input.path, product: "rekordbox 7.0.4", started_at: started, finished_at: iso(this.now()),
          counts: {
            tracks: matched.length + created.length, tracks_created: created.length, tracks_matched: matched.length, tracks_file_missing: created.length, folders: 1, playlists: 3,
            playlist_entries: playlistEntries, hot_cues: importedCues.filter((cue) => cue.kind === "hot").length, memory_cues: importedCues.filter((cue) => cue.kind === "memory").length,
            loops: importedCues.filter((cue) => cue.kind === "loop").length, memory_cues_deduplicated: 0, grids: created.filter((track) => this.grids.has(track.uid)).length,
          },
          lost: [{ what: "fade_marks", count: 12 }, { what: "load_marks", count: 7 }, { what: "non_4_4_meter", count: 1 }],
          warnings: [
            ...created.map((track, n) => ({ code: "file_missing" as const, message: `${primaryLocation(track).track_id} was not found; the track is kept as missing.`, xml_track_id: String(9000 + n), track: track.uid })),
            { code: "key_unparsable", message: "Tonality \"Fm/Ab\" is not a key; the track keeps its analysed key.", xml_track_id: "4127" },
            { code: "cue_out_of_range", message: `A memory cue at 7:41 lies past the end of the 6:00 "${created[0]!.meta.title}" and was dropped.`, xml_track_id: "9000", track: created[0]!.uid },
          ],
          into_folder: folder.uid,
        };
        const path = this.reportPath("rekordbox-import");
        this.reports.set(path, report);
        for (const track of created) this.reflag(track.uid);
        this.changed(["crates", "cues", "grids"], { added: created.map((track) => track.uid), updated: matched.map((track) => track.uid) });
        return { counts: { seen: report.counts.tracks, added: created.length, updated: matched.length, missing: created.length }, report: path };
      },
    });
  });

  rekordboxExport: LibraryBridge["rekordboxExport"] = (input) => this.answer(() => {
    if (!/\.xml$/i.test(input.path)) throw new LibraryError("invalid_argument", "Export to a file ending in .xml.");
    const tracks = this.scopeTracks(input.scope);
    const started = iso(this.now());
    return this.startJob("rekordbox_export", "rekordbox_export", {
      total: tracks.length, steps: 8,
      finish: () => {
        const cues = tracks.flatMap((track) => this.cues.get(track.uid) ?? []);
        const remote = tracks.filter((track) => !track.locations.some(isFileLocation)).length;
        const scope = input.scope;
        const nodes = scope === "all" ? [...this.nodes.values()] : "nodes" in scope ? scope.nodes.map((uid) => this.nodes.get(uid)).filter((node): node is CrateNode => !!node) : [];
        const lost = [
          { what: "tags" as const, count: input.tags_to_comment ? 0 : tracks.filter((track) => track.user.tags.length > 0).length },
          { what: "smart_crate_rules" as const, count: nodes.filter((node) => node.kind === "smart").length },
          { what: "edit_lists" as const, count: [...this.edits.values()].filter((edit) => tracks.some((track) => track.uid === edit.track)).length },
          { what: "clips" as const, count: this.clips.size }, { what: "pad_presets" as const, count: this.presets.size }, { what: "sets" as const, count: this.sets.size },
          { what: "history" as const, count: this.sessions.length }, { what: "energy" as const, count: tracks.filter((track) => track.analysis).length },
          { what: "stems" as const, count: tracks.filter((track) => track.flags.has_stems).length }, { what: "remote_tracks" as const, count: remote },
          { what: "hot_cues_over_8" as const, count: cues.filter((cue) => cue.kind === "hot" && (cue.index ?? 0) > 8).length },
        ].filter((one) => one.count > 0);
        const report: RekordboxReport = {
          schema_version: 1, direction: "export", file: input.path, started_at: started, finished_at: iso(this.now()),
          counts: {
            tracks: tracks.length - remote, tracks_created: 0, tracks_matched: 0, tracks_file_missing: tracks.filter((track) => track.flags.missing).length,
            folders: nodes.filter((node) => node.kind === "folder").length, playlists: nodes.filter((node) => node.kind !== "folder").length,
            playlist_entries: nodes.reduce((sum, node) => sum + (this.entries.get(node.uid)?.length ?? 0), 0), hot_cues: cues.filter((cue) => cue.kind === "hot").length,
            memory_cues: cues.filter((cue) => cue.kind === "memory" || cue.kind === "cue").length, loops: cues.filter((cue) => cue.kind === "loop").length, memory_cues_deduplicated: 0,
            grids: tracks.filter((track) => track.meta.bpm !== null).length,
          },
          lost,
          warnings: cues.some((cue) => cue.kind === "hot" && (cue.index ?? 0) > 8) ? [{ code: "hot_cue_demoted", message: "Hot cues 9 to 16 were written as memory cues." }] : [],
        };
        const path = this.reportPath("rekordbox-export");
        this.reports.set(path, report);
        return { counts: { seen: tracks.length }, report: path };
      },
    });
  });

  clubExport: LibraryBridge["clubExport"] = (input) => this.answer(() => {
    if (!/^(\/|[A-Za-z]:[\\/])/.test(input.target)) throw new LibraryError("target_invalid", `${input.target || "The target"} is not a folder or drive.`);
    const tracks = this.scopeTracks(input.scope);
    if (tracks.length === 0) throw new LibraryError("invalid_argument", "Nothing to export in that scope.");
    const profile = input.profile ?? "cdj-safe";
    const fat32 = /usb|stick|sd card/i.test(input.target);
    const before = this.exported.get(input.target);
    const started = iso(this.now());
    return this.startJob("club_export", `club_export/${input.target}`, {
      total: tracks.length, steps: Math.min(40, Math.max(6, Math.ceil(tracks.length / 10))),
      counts: (done) => ({ seen: done }),
      finish: () => {
        const items: ExportReportItem[] = [];
        const copied = new Set<Uid>();
        let bytes = 0;
        for (const track of tracks) {
          const location = primaryLocation(track);
          const ext = location.file?.path.split(".").pop()?.toLowerCase() ?? "";
          const name = `${track.meta.artist} - ${track.meta.title}`.replace(/[<>:"/\\|?*]/g, "_");
          const warnings: ExportWarningCode[] = [];
          if (name !== `${track.meta.artist} - ${track.meta.title}`) warnings.push("name_sanitized");
          if (profile === "cdj-safe" && ext === "flac") warnings.push("format_limited_cdj");
          if (!track.flags.has_cues) warnings.push("no_cues");
          if (track.meta.bpm === null) warnings.push("no_grid");
          const base = { track: track.uid, title: track.meta.title, artist: track.meta.artist };
          if (track.flags.missing) items.push({ ...base, action: "skipped", reason: "source_missing", warnings });
          else if (!location.file) items.push({ ...base, action: "skipped", reason: "not_resolvable", warnings });
          else {
            const target_path = `MintStudio/Music/${track.meta.artist.replace(/[<>:"/\\|?*]/g, "_")}/${name}.${ext}`;
            const fresh = !before?.has(track.uid);
            items.push({ ...base, action: fresh ? "copied" : "up_to_date", target_path, warnings });
            if (fresh) bytes += location.file.size_bytes;
            copied.add(track.uid);
          }
          if (input.render_edits) {
            for (const edit of [...this.edits.values()].filter((one) => one.track === track.uid)) {
              // From the stems when the track is split, else from its full mix (docs/library.md, Export for club).
              items.push({
                ...base, edit_list: edit.uid, title: `${track.meta.title} (${edit.name})`, action: "rendered", target_path: `MintStudio/Edits/${name} (${edit.name}).wav`, warnings: [],
                rendered_from: track.flags.has_stems ? { model_id: "htdemucs", sample_rate: 44100 } : { sample_rate: 44100 },
              });
            }
          }
        }
        this.exported.set(input.target, new Set([...(before ?? []), ...copied]));
        const count = (action: ExportReportItem["action"]) => items.filter((item) => item.action === action).length;
        const report: ExportReport = {
          schema_version: 1, target: input.target, profile, started_at: started, finished_at: iso(this.now()), xml: "MintStudio/rekordbox.xml",
          totals: {
            tracks: items.length, copied: count("copied"), rendered: count("rendered"), up_to_date: count("up_to_date"), skipped: count("skipped"), bytes_copied: bytes,
            playlists: input.scope !== "all" && "nodes" in input.scope ? input.scope.nodes.length : 0,
          },
          items,
          warnings: [
            ...(fat32 ? [{ code: "filesystem_fat32" as const, message: "The target is FAT32: files over 4 GiB cannot be copied." }] : []),
            ...(before ? [{ code: "existing_xml_replaced" as const, message: "The rekordbox.xml from the last export was replaced." }] : []),
            ...(tracks.some((track) => track.user.tags.length > 0) ? [{ code: "tags_not_exported" as const, message: "Tags are not part of rekordbox XML; they stay in Mint Studio." }] : []),
          ],
        };
        const path = `${input.target.replace(/[\\/]$/, "")}/MintStudio/export-report.json`;
        this.reports.set(path, report);
        return { counts: { seen: tracks.length, added: report.totals.copied, unchanged: report.totals.up_to_date, failed: report.totals.skipped }, report: path };
      },
    });
  });

  reportRead: LibraryBridge["reportRead"] = (path) => this.answer(() => {
    const report = this.reports.get(path);
    if (!report) throw new LibraryError("not_found", `No report at ${path}.`);
    return report;
  });

  subscribe(listener: (event: LibraryEvent) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}
