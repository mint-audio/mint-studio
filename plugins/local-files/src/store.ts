import { randomBytes } from "node:crypto";
import { mkdir, readFile, rename, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { PluginError } from "@mint-studio/plugin-sdk";
import type { IndexedTrack, LibraryScanResult } from "@mint-studio/plugin-sdk";
import type { Meta } from "./tags.ts";

const FILE = "index.json";
const VERSION = 2;
/**
 * Version 1 stored the placeholder "Unknown artist" for a file without one, where version 2 stores `artist: ""`. Its
 * entries are kept (ids, first-seen times, sequence) but their change tokens are cleared, so the next walk reads every
 * file's tags again and reports each as changed.
 */
const STALE_TAGS_VERSION = 1;
/** Removed ids kept for incremental scans; past this the oldest go, and a scan from before them is answered with `reset`. */
const MAX_TOMBSTONES = 100_000;
/** The contract allows at most 1000 removed ids per scan page. */
const REMOVED_PER_PAGE = 1000;
const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** One audio file as last read. `seq` is the store's change counter when it was added or last changed. */
export interface FileEntry {
  token: string;
  size: number;
  /** RFC 3339: when this plugin first saw the file. */
  added: string;
  seq: number;
  meta: Meta;
}

/** A granted folder and the audio files below it, keyed by their `/`-separated path below the root. */
export interface RootRecord {
  /** The root's part of every track id: a hash of `real`. */
  id: string;
  /** The folder as the host granted it. */
  given: string;
  /** Its canonical path when it was last readable. */
  real: string;
  files: Map<string, FileEntry>;
}

export type Change = "added" | "changed";

interface Saved {
  version: number;
  epoch: string;
  seq: number;
  horizon: number;
  roots: { id: string; given: string; real: string; files: [string, string, number, string, number, Meta][] }[];
  tombstones: [string, number][];
}

interface Searchable {
  id: string;
  rootId: string;
  rel: string;
  /** The path below the root and the searchable tags, lowercased. */
  haystack: string;
}

interface Cursor {
  /** Epoch of the store that issued it. */
  e: string;
  /** Watermark sequence, taken when the scan started. */
  w: number;
  /** Sequence of `since`, or -1 for a full scan. */
  s: number;
  /** Last track id and last removed id sent. */
  t: string | null;
  r: string | null;
}

const trackOf = (rootId: string, rel: string, entry: FileEntry): IndexedTrack => ({
  id: `${rootId}/${rel}`,
  ...entry.meta,
  dateAdded: entry.added,
  fileSize: entry.size,
  contentChangeToken: entry.token,
});

/** Code-unit order: the scan cursor compares ids with `<`, so the order must not treat two different ids as equal. */
const byId = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

/** The first index after `after` in a sorted list (all of it when `after` is null). */
function firstAfter(sorted: readonly string[], after: string | null): number {
  if (after === null) return 0;
  let low = 0;
  let high = sorted.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if ((sorted[mid] as string) <= after) low = mid + 1;
    else high = mid;
  }
  return low;
}

/**
 * The index of every audio file in the granted folders, kept in `plugin-data` so a restart neither rereads tags nor
 * forgets what the host was told. Every add, change and removal takes the next sequence number; a watermark is
 * `<epoch>.<sequence>`, and removals are remembered as tombstones so an incremental scan can report them.
 */
export class IndexStore {
  readonly #file: string | undefined;
  epoch: string;
  seq = 0;
  /** Tombstones at or below this sequence were dropped. */
  horizon = 0;
  readonly roots = new Map<string, RootRecord>();
  readonly tombstones = new Map<string, number>();
  #scanOrder: string[] | undefined;
  #searchOrder: Searchable[] | undefined;
  #dirty = false;
  /** Writes run one at a time, so awaiting `save` means everything changed before the call is on disk. */
  #writing: Promise<void> = Promise.resolve();

  private constructor(file: string | undefined, epoch: string) {
    this.#file = file;
    this.epoch = epoch;
  }

  /**
   * Opens the index in `dir` (none: kept in memory for this run only). An unreadable or foreign file starts a new
   * epoch, so the host's watermark no longer matches and its next scan is a reset. `recovered` says that happened.
   */
  static async open(dir: string | undefined): Promise<{ store: IndexStore; recovered: boolean }> {
    const fresh = () => new IndexStore(dir === undefined ? undefined : join(dir, FILE), randomBytes(8).toString("hex"));
    if (dir === undefined) return { store: fresh(), recovered: false };
    let text: string;
    try {
      text = await readFile(join(dir, FILE), "utf8");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return { store: fresh(), recovered: false };
      return { store: fresh(), recovered: true };
    }
    try {
      const saved = JSON.parse(text) as Saved;
      if ((saved.version !== VERSION && saved.version !== STALE_TAGS_VERSION) || typeof saved.epoch !== "string" || !Number.isSafeInteger(saved.seq)) throw new Error("unknown index");
      const staleTags = saved.version === STALE_TAGS_VERSION;
      const store = new IndexStore(join(dir, FILE), saved.epoch);
      store.seq = saved.seq;
      store.horizon = saved.horizon;
      for (const root of saved.roots) {
        const files = new Map<string, FileEntry>();
        for (const [rel, token, size, added, seq, meta] of root.files) files.set(rel, { token: staleTags ? "" : token, size, added, seq, meta });
        store.roots.set(root.id, { id: root.id, given: root.given, real: root.real, files });
      }
      for (const [id, seq] of saved.tombstones) store.tombstones.set(id, seq);
      return { store, recovered: false };
    } catch {
      return { store: fresh(), recovered: true };
    }
  }

  /**
   * Writes the index if it changed: to a temporary file first, then renamed over the old one, so a crash leaves one or
   * the other. Resolves once every change made before the call is on disk.
   */
  save(): Promise<void> {
    const write = this.#writing.then(() => this.#write());
    this.#writing = write.catch(() => undefined);
    return write;
  }

  async #write(): Promise<void> {
    if (!this.#file || !this.#dirty) return;
    this.#dirty = false;
    const saved: Saved = {
      version: VERSION,
      epoch: this.epoch,
      seq: this.seq,
      horizon: this.horizon,
      roots: [...this.roots.values()].map((r) => ({ id: r.id, given: r.given, real: r.real, files: [...r.files].map(([rel, e]) => [rel, e.token, e.size, e.added, e.seq, e.meta]) })),
      tombstones: [...this.tombstones],
    };
    const temporary = `${this.#file}.tmp`;
    try {
      await mkdir(join(this.#file, ".."), { recursive: true });
      await writeFile(temporary, JSON.stringify(saved));
      await rename(temporary, this.#file);
    } catch (error) {
      this.#dirty = true;
      throw error;
    }
  }

  #touch(membership: boolean) {
    this.#dirty = true;
    this.#searchOrder = undefined;
    if (membership) this.#scanOrder = undefined;
  }

  addRoot(id: string, given: string, real: string): RootRecord {
    const existing = this.roots.get(id);
    if (existing) {
      if (existing.given !== given || existing.real !== real) {
        existing.given = given;
        existing.real = real;
        this.#dirty = true;
      }
      return existing;
    }
    const record: RootRecord = { id, given, real, files: new Map() };
    this.roots.set(id, record);
    this.#dirty = true;
    return record;
  }

  /** Records a file as read; returns what that changed for the host, if anything. */
  put(root: RootRecord, rel: string, token: string, size: number, meta: Meta, now: Date): Change | undefined {
    const entry = root.files.get(rel);
    if (entry && entry.token === token) return undefined;
    this.seq += 1;
    const id = `${root.id}/${rel}`;
    this.tombstones.delete(id);
    root.files.set(rel, { token, size, meta, added: entry?.added ?? now.toISOString(), seq: this.seq });
    this.#touch(!entry);
    return entry ? "changed" : "added";
  }

  /** Forgets one file; returns whether it was indexed. */
  remove(root: RootRecord, rel: string): boolean {
    if (!root.files.delete(rel)) return false;
    this.seq += 1;
    this.tombstones.set(`${root.id}/${rel}`, this.seq);
    this.#prune();
    this.#touch(true);
    return true;
  }

  /** Forgets a revoked root and everything in it; returns the removed track ids. */
  dropRoot(id: string): string[] {
    const root = this.roots.get(id);
    if (!root) return [];
    const removed = [...root.files.keys()].map((rel) => `${id}/${rel}`);
    for (const rel of [...root.files.keys()]) this.remove(root, rel);
    this.roots.delete(id);
    this.#dirty = true;
    return removed;
  }

  #prune() {
    if (this.tombstones.size <= MAX_TOMBSTONES) return;
    for (const [id, seq] of this.tombstones) {
      if (this.tombstones.size <= MAX_TOMBSTONES) break;
      this.tombstones.delete(id);
      this.horizon = Math.max(this.horizon, seq);
    }
  }

  track(root: RootRecord, rel: string): IndexedTrack | undefined {
    const entry = root.files.get(rel);
    return entry && trackOf(root.id, rel, entry);
  }

  /** Every word must appear in the path below the root or in the tags; only roots in `online` are searched. Natural order by id. */
  search(words: string[], online: ReadonlySet<string>): IndexedTrack[] {
    if (!this.#searchOrder) {
      const all: Searchable[] = [];
      for (const root of this.roots.values()) {
        for (const [rel, e] of root.files) {
          const m = e.meta;
          all.push({ id: `${root.id}/${rel}`, rootId: root.id, rel, haystack: [rel, m.title, m.artist, m.album, m.genre, m.remixer, m.label].filter(Boolean).join(" ").toLowerCase() });
        }
      }
      this.#searchOrder = all.sort((a, b) => names.compare(a.id, b.id));
    }
    const found: IndexedTrack[] = [];
    for (const item of this.#searchOrder) {
      if (!online.has(item.rootId) || !words.every((w) => item.haystack.includes(w))) continue;
      const root = this.roots.get(item.rootId) as RootRecord;
      found.push(trackOf(root.id, item.rel, root.files.get(item.rel) as FileEntry));
    }
    return found;
  }

  get watermark(): string {
    return `${this.epoch}.${this.seq}`;
  }

  /** The sequence of a watermark this store can answer, or none (another epoch, dropped tombstones, or not one of ours). */
  #sinceSeq(since: string): number | undefined {
    const match = /^([0-9a-f]+)\.(\d+)$/.exec(since);
    if (!match || match[1] !== this.epoch) return undefined;
    const seq = Number(match[2]);
    return Number.isSafeInteger(seq) && seq >= this.horizon && seq <= this.seq ? seq : undefined;
  }

  #entry(id: string): FileEntry | undefined {
    const slash = id.indexOf("/");
    return this.roots.get(id.slice(0, slash))?.files.get(id.slice(slash + 1));
  }

  /**
   * One page of `library.scan`, as the contract describes it. The first page fixes the watermark the scan ends with,
   * so the index is saved before that page is answered: a plugin that is killed later restarts at or past that
   * sequence and never numbers a different change with one the host already holds.
   */
  async scan(cursorText: string | undefined, since: string | undefined, limit: number): Promise<LibraryScanResult> {
    const page = this.#page(cursorText, since, limit);
    if (cursorText === undefined) {
      await this.save().catch((error: unknown) => {
        throw new PluginError("unavailable", `Cannot save the index: ${(error as NodeJS.ErrnoException).code ?? "unknown error"}.`);
      });
    }
    return page;
  }

  #page(cursorText: string | undefined, since: string | undefined, limit: number): LibraryScanResult {
    let cursor: Cursor;
    let reset = false;
    if (cursorText !== undefined) {
      cursor = decodeCursor(cursorText, this.epoch);
    } else {
      const sinceSeq = since === undefined ? -1 : this.#sinceSeq(since);
      reset = since !== undefined && sinceSeq === undefined;
      cursor = { e: this.epoch, w: this.seq, s: sinceSeq ?? -1, t: null, r: null };
    }
    if (!this.#scanOrder) this.#scanOrder = [...this.roots.values()].flatMap((root) => [...root.files.keys()].map((rel) => `${root.id}/${rel}`)).sort(byId);
    const order = this.#scanOrder;

    const tracks: IndexedTrack[] = [];
    let i = firstAfter(order, cursor.t);
    for (; i < order.length && tracks.length < limit; i++) {
      const id = order[i] as string;
      const entry = this.#entry(id) as FileEntry;
      const slash = id.indexOf("/");
      if (entry.seq > cursor.s) tracks.push(trackOf(id.slice(0, slash), id.slice(slash + 1), entry));
    }
    while (i < order.length && (this.#entry(order[i] as string) as FileEntry).seq <= cursor.s) i++;
    const tracksDone = i >= order.length;

    const removed: string[] = [];
    let removedDone = true;
    if (cursor.s >= 0) {
      const gone = [...this.tombstones].filter(([, seq]) => seq > cursor.s && seq <= cursor.w).map(([id]) => id).sort(byId);
      const from = firstAfter(gone, cursor.r);
      removed.push(...gone.slice(from, from + REMOVED_PER_PAGE));
      removedDone = from + REMOVED_PER_PAGE >= gone.length;
    }

    const page = { tracks, ...(removed.length > 0 ? { removed } : {}), ...(reset ? { reset: true as const } : {}) };
    if (tracksDone && removedDone) return { ...page, watermark: `${this.epoch}.${cursor.w}` };
    const next: Cursor = { ...cursor, t: tracks.at(-1)?.id ?? cursor.t, r: removed.at(-1) ?? cursor.r };
    return { ...page, next: Buffer.from(JSON.stringify(next)).toString("base64url") };
  }
}

function decodeCursor(text: string, epoch: string): Cursor {
  let cursor: Cursor;
  try {
    cursor = JSON.parse(Buffer.from(text, "base64url").toString("utf8")) as Cursor;
  } catch {
    throw new PluginError("invalid_params", "The cursor is not one this plugin issued.");
  }
  const ids = (v: unknown) => v === null || typeof v === "string";
  if (cursor?.e !== epoch || !Number.isSafeInteger(cursor.w) || !Number.isSafeInteger(cursor.s) || !ids(cursor.t) || !ids(cursor.r)) {
    throw new PluginError("invalid_params", "The cursor is not one this plugin issued, or the index was rebuilt since.");
  }
  return cursor;
}
