import { readdir, realpath, stat } from "node:fs/promises";
import { basename, isAbsolute, join, relative, resolve, sep } from "node:path";
import { performance } from "node:perf_hooks";
import { artworkResult, PluginError } from "@mint-studio/plugin-sdk";
import type { ArtworkResult, LibraryChangedParams, LibraryScanResult, Track, TreeNode } from "@mint-studio/plugin-sdk";
import { idOf, isInside, locate, rootIdOf } from "./paths.ts";
import type { Located, Root } from "./paths.ts";
import { IndexStore } from "./store.ts";
import type { Change, RootRecord } from "./store.ts";
import { formatOf, isAudio, readCover, readMeta } from "./tags.ts";
import { FolderWatcher, QUIET_MS } from "./watch.ts";

const MAX_ID_LENGTH = 512;
const TAG_READS_AT_ONCE = 8;
/** `library.changed` carries at most 1000 ids per list; a bigger batch is sent bare and the host rescans. */
const MAX_IDS = 1000;
/** Longest the host waits for news while a long indexing run keeps changing things. */
const MAX_NOTIFY_WAIT_MS = 2000;
const SAVE_AFTER_MS = 1000;
/** How often granted folders are checked for having gone away or come back. */
const POLL_MS = 2000;
const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

interface Entry {
  name: string;
  real: string;
  directory: boolean;
  /** Reached through a symbolic link (or junction). */
  linked: boolean;
}

interface Page<T> {
  items: T[];
  next?: string;
}

/** A granted folder while the plugin runs: its index record, whether it can be read now, and its watcher. */
interface LiveRoot {
  record: RootRecord;
  online: boolean;
  watcher?: FolderWatcher;
  /** Reindexing of this folder runs one task at a time. */
  queue: Promise<void>;
}

export interface LibraryEvents {
  /** Debounced: id lists, or none when there are too many and the host should rescan. */
  changed(change: LibraryChangedParams): void;
  /** Granted folders that cannot be read right now (none: everything is readable). */
  unreadable(folders: string[]): void;
  log(level: "info" | "warn" | "error", message: string): void;
}

async function mapLimit<T, R>(items: T[], limit: number, work: (item: T) => Promise<R>): Promise<R[]> {
  const out = new Array<R>(items.length);
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(limit, items.length) }, async () => {
      while (next < items.length) {
        const i = next++;
        out[i] = await work(items[i] as T);
      }
    }),
  );
  return out;
}

function offsetOf(cursor: string | undefined): number {
  if (cursor === undefined) return 0;
  const offset = Number(cursor);
  if (!Number.isSafeInteger(offset) || offset < 0) throw new PluginError("invalid_params", "The cursor is not one this plugin issued.");
  return offset;
}

function paginate<T>(all: T[], cursor: string | undefined, limit: number): Page<T> {
  const start = offsetOf(cursor);
  const items = all.slice(start, start + limit);
  return start + limit < all.length ? { items, next: String(start + limit) } : { items };
}

const isDirectory = (path: string) => stat(path).then((s) => s.isDirectory(), () => false);
const hidden = (rel: string) => rel.split("/").some((segment) => segment.startsWith("."));
const under = (rel: string, prefix: string) => prefix === "" || rel === prefix || rel.startsWith(`${prefix}/`);
const errorCode = (error: unknown) => (error as NodeJS.ErrnoException).code ?? "unknown error";

/**
 * The granted folders, indexed. The index (store.ts) lives in plugin-data and is kept current by a watcher on every
 * folder, so search reads memory instead of the disk. Browsing still lists folders from the disk and only reads the
 * tags of files that changed. A folder that cannot be read (an unplugged drive) keeps its tracks in the index, reported
 * as unavailable rather than removed, and is reindexed when it comes back; only a folder the user revokes loses them.
 */
export class LocalLibrary {
  readonly #store: IndexStore;
  readonly #events: LibraryEvents;
  readonly #roots = new Map<string, LiveRoot>();
  #granted: string[] = [];
  #invalid: string[] = [];
  #configuring: Promise<void> = Promise.resolve();
  readonly #pending = { added: new Set<string>(), changed: new Set<string>(), removed: new Set<string>() };
  #notifyQuiet: NodeJS.Timeout | undefined;
  #notifyDeadline: NodeJS.Timeout | undefined;
  #saveTimer: NodeJS.Timeout | undefined;
  readonly #poll: NodeJS.Timeout;
  #closed = false;

  private constructor(store: IndexStore, events: LibraryEvents) {
    this.#store = store;
    this.#events = events;
    this.#poll = setInterval(() => void this.#check(), POLL_MS);
    this.#poll.unref();
  }

  /** Opens the index kept in `dataDir`, or one in memory for this run when the plugin has no data folder. */
  static async open(dataDir: string | undefined, events: LibraryEvents): Promise<LocalLibrary> {
    const { store, recovered } = await IndexStore.open(dataDir);
    if (recovered) events.log("warn", "The saved index could not be read, so the folders are being indexed again.");
    return new LocalLibrary(store, events);
  }

  get signedIn() {
    return this.#roots.size > 0;
  }

  /** Granted folders that are not absolute paths, or cannot be read now. */
  get unreadable() {
    return [...this.#invalid, ...[...this.#roots.values()].filter((r) => !r.online).map((r) => r.record.given)];
  }

  /** Grants exactly `paths`. Revoked folders leave the index; new and returning ones are indexed in the background. */
  configure(paths: string[]): Promise<void> {
    this.#configuring = this.#configuring.then(() => this.#configure(paths));
    return this.#configuring;
  }

  async #configure(paths: string[]) {
    if (this.#closed) return;
    this.#granted = paths;
    this.#invalid = [];
    const wanted = new Map<string, { given: string; real?: string }>();
    for (const given of paths) {
      if (!isAbsolute(given)) {
        this.#invalid.push(given);
        continue;
      }
      const real = await realpath(given).catch(() => undefined);
      const readable = real !== undefined && (await isDirectory(real));
      const known = [...this.#store.roots.values()].find((r) => r.given === given);
      const id = readable ? rootIdOf(real) : (known?.id ?? rootIdOf(resolve(given)));
      if (!wanted.has(id)) wanted.set(id, readable ? { given, real } : { given });
    }
    for (const [id, live] of this.#roots) {
      if (wanted.has(id)) continue;
      live.watcher?.close();
      this.#roots.delete(id);
    }
    for (const id of [...this.#store.roots.keys()]) {
      if (!wanted.has(id)) for (const removed of this.#store.dropRoot(id)) this.#note("removed", removed);
    }
    for (const [id, { given, real }] of wanted) {
      const record = this.#store.addRoot(id, given, real ?? this.#store.roots.get(id)?.real ?? resolve(given));
      let live = this.#roots.get(id);
      if (!live) {
        live = { record, online: false, queue: Promise.resolve() };
        this.#roots.set(id, live);
      }
      if (real !== undefined && !live.online) this.#bringOnline(live);
      else if (real === undefined) this.#goOffline(live);
    }
    this.#scheduleSave();
    this.#events.unreadable(this.unreadable);
  }

  #current(live: LiveRoot) {
    return !this.#closed && this.#roots.get(live.record.id) === live && live.online;
  }

  #enqueue(live: LiveRoot, task: () => Promise<void>) {
    live.queue = live.queue.then(task).catch((error: unknown) => this.#events.log("error", `Indexing ${live.record.given} failed: ${String(error)}`));
  }

  /** Watches the folder, then reindexes all of it: the watcher first, so nothing that changes meanwhile is missed. */
  #bringOnline(live: LiveRoot) {
    try {
      live.watcher = new FolderWatcher(
        live.record.real,
        (paths) => this.#enqueue(live, () => this.#syncPaths(live, paths)),
        () => this.#lost(live),
      );
    } catch {
      return;
    }
    live.online = true;
    this.#enqueue(live, async () => {
      const started = performance.now();
      if (await this.#sync(live, "")) {
        this.#notify();
        const ms = Math.round(performance.now() - started);
        this.#events.log("info", `Indexed ${live.record.files.size} tracks in ${live.record.given} in ${ms} ms.`);
      }
    });
  }

  #goOffline(live: LiveRoot) {
    const was = live.online;
    live.online = false;
    live.watcher?.close();
    live.watcher = undefined;
    if (was) this.#events.unreadable(this.unreadable);
  }

  /** The watch ended on its own: treat the folder as gone until the next check finds it again. */
  #lost(live: LiveRoot) {
    if (this.#roots.get(live.record.id) !== live) return;
    live.watcher = undefined;
    this.#goOffline(live);
  }

  /** Notices folders that went away and brings back those that returned. */
  async #check() {
    if (this.#closed) return;
    let returned = false;
    for (const live of [...this.#roots.values()]) {
      if (live.online) {
        if (!(await isDirectory(live.record.real))) this.#goOffline(live);
      } else if (await isDirectory(live.record.given)) {
        returned = true;
      }
    }
    if (returned) await this.configure(this.#granted);
  }

  async #syncPaths(live: LiveRoot, paths: string[]) {
    // Only the topmost of nested paths: syncing a folder covers everything below it.
    const wanted = new Set(paths);
    if (wanted.has("")) {
      await this.#sync(live, "");
      return;
    }
    const top = [...wanted].filter((rel) => !rel.split("/").some((_, i, parts) => i > 0 && wanted.has(parts.slice(0, i).join("/"))));
    for (const rel of top) if (!(await this.#sync(live, rel))) return;
  }

  /**
   * Brings the index of one path below the root (`""`: all of it) in line with the disk. Returns false, changing
   * nothing, when the root itself cannot be read: then the folder is offline, not empty.
   */
  async #sync(live: LiveRoot, rel: string): Promise<boolean> {
    const root = live.record;
    if (!(await isDirectory(root.real))) {
      this.#goOffline(live);
      return false;
    }
    if (rel !== "" && hidden(rel)) return true;
    let real: string;
    let directory: boolean;
    try {
      real = await realpath(join(root.real, ...rel.split("/")));
      directory = (await stat(real)).isDirectory();
      if (!isInside(root.real, real)) throw new Error("outside");
    } catch {
      this.#removeUnder(live, rel);
      return true;
    }
    const found = new Set<string>();
    const failed: string[] = [];
    if (directory) {
      const files: [string, string][] = [];
      const seen = new Set<string>();
      // Linked folders are walked after every real one, so a folder reachable both ways is indexed under its own path,
      // the one track.locate derives from a file's canonical path.
      const linked: [string, string][] = [];
      const walk = async (dir: string, at: string) => {
        if (seen.has(dir)) return;
        seen.add(dir);
        let entries: Entry[];
        try {
          entries = await this.#entries(root.real, dir);
        } catch (error) {
          if (at === "") throw error;
          failed.push(at);
          return;
        }
        for (const entry of entries) {
          const below = at === "" ? entry.name : `${at}/${entry.name}`;
          if (idOf(rootOf(root), below.split("/")).length > MAX_ID_LENGTH) continue;
          if (entry.directory && entry.linked) linked.push([entry.real, below]);
          else if (entry.directory) await walk(entry.real, below);
          else files.push([below, entry.real]);
        }
      };
      try {
        await walk(real, rel);
        for (let next = linked.shift(); next; next = linked.shift()) await walk(...next);
      } catch {
        if (!(await isDirectory(root.real))) {
          this.#goOffline(live);
          return false;
        }
        failed.push(rel);
      }
      await mapLimit(files, TAG_READS_AT_ONCE, async ([fileRel, fileReal]) => {
        if (await this.#refresh(live, fileRel, fileReal).catch(() => undefined)) found.add(fileRel);
      });
    } else if (isAudio(real) && rel !== "") {
      if (await this.#refresh(live, rel, real).catch(() => undefined)) found.add(rel);
    }
    if (!this.#current(live)) return false;
    for (const indexed of [...root.files.keys()]) {
      if (under(indexed, rel) && !found.has(indexed) && !failed.some((f) => under(indexed, f))) this.#forget(live, indexed);
    }
    return true;
  }

  #removeUnder(live: LiveRoot, rel: string) {
    if (!this.#current(live)) return;
    for (const indexed of [...live.record.files.keys()]) if (under(indexed, rel)) this.#forget(live, indexed);
  }

  #forget(live: LiveRoot, rel: string) {
    if (this.#store.remove(live.record, rel)) this.#note("removed", `${live.record.id}/${rel}`);
  }

  /**
   * The track of an audio file, from the index when its change token still matches, else from its tags (and then
   * indexed). A file that changes while its tags are read is read again.
   */
  async #refresh(live: LiveRoot, rel: string, real: string): Promise<Track | undefined> {
    const root = live.record;
    if (!this.#current(live)) return undefined;
    for (let attempt = 0; ; attempt++) {
      const before = await stat(real, { bigint: true });
      const token = `${before.mtimeNs}-${before.size}`;
      if (root.files.get(rel)?.token === token) return this.#store.track(root, rel);
      const meta = await readMeta(real);
      const after = await stat(real, { bigint: true });
      if (`${after.mtimeNs}-${after.size}` !== token && attempt < 2) continue;
      if (!this.#current(live)) return undefined;
      const change = this.#store.put(root, rel, token, Number(before.size), meta, new Date());
      if (change) this.#note(change, `${root.id}/${rel}`);
      return this.#store.track(root, rel);
    }
  }

  #note(kind: Change | "removed", id: string) {
    const { added, changed, removed } = this.#pending;
    if (kind === "added") {
      if (removed.delete(id)) changed.add(id);
      else added.add(id);
    } else if (kind === "changed") {
      if (!added.has(id)) changed.add(id);
    } else if (!added.delete(id)) {
      changed.delete(id);
      removed.add(id);
    }
    this.#scheduleSave();
    clearTimeout(this.#notifyQuiet);
    this.#notifyQuiet = setTimeout(() => this.#notify(), QUIET_MS);
    this.#notifyDeadline ??= setTimeout(() => this.#notify(), MAX_NOTIFY_WAIT_MS);
  }

  #notify() {
    clearTimeout(this.#notifyQuiet);
    clearTimeout(this.#notifyDeadline);
    this.#notifyQuiet = this.#notifyDeadline = undefined;
    const lists = Object.entries(this.#pending).map(([key, ids]) => [key, [...ids]] as const);
    for (const ids of Object.values(this.#pending)) ids.clear();
    if (this.#closed || lists.every(([, ids]) => ids.length === 0)) return;
    if (lists.some(([, ids]) => ids.length > MAX_IDS)) return this.#events.changed({});
    this.#events.changed(Object.fromEntries(lists.filter(([, ids]) => ids.length > 0)));
  }

  #scheduleSave() {
    if (this.#saveTimer || this.#closed) return;
    this.#saveTimer = setTimeout(() => {
      this.#saveTimer = undefined;
      this.#store.save().catch((error: unknown) => this.#events.log("warn", `Cannot save the index: ${errorCode(error)}.`));
    }, SAVE_AFTER_MS);
  }

  /** Stops watching and writes the index. */
  async close() {
    if (this.#closed) return;
    await this.#configuring;
    this.#closed = true;
    clearInterval(this.#poll);
    clearTimeout(this.#notifyQuiet);
    clearTimeout(this.#notifyDeadline);
    clearTimeout(this.#saveTimer);
    for (const live of this.#roots.values()) live.watcher?.close();
    await this.#store.save();
  }

  async #requireRoots() {
    if (this.#roots.size === 0) {
      if (this.#invalid.length > 0) throw new PluginError("unavailable", `None of the chosen folders can be read: ${this.#invalid.join(", ")}.`);
      throw new PluginError("unauthenticated", "Choose a folder with music to browse.");
    }
    if (![...this.#roots.values()].some((r) => r.online)) await this.#check();
    if (![...this.#roots.values()].some((r) => r.online)) throw new PluginError("unavailable", `None of the chosen folders can be read: ${this.unreadable.join(", ")}.`);
  }

  /** The folders and audio files directly inside `dir`; symlinks that lead outside the root and hidden files are left out. */
  async #entries(rootPath: string, dir: string): Promise<Entry[]> {
    const found: Entry[] = [];
    for (const dirent of await readdir(dir, { withFileTypes: true })) {
      if (dirent.name.startsWith(".")) continue;
      let real = join(dir, dirent.name);
      let directory = dirent.isDirectory();
      if (dirent.isSymbolicLink()) {
        try {
          real = await realpath(real);
          if (!isInside(rootPath, real)) continue;
          directory = (await stat(real)).isDirectory();
        } catch {
          continue;
        }
      } else if (!directory && !dirent.isFile()) {
        continue;
      }
      if (directory || isAudio(dirent.name)) found.push({ name: dirent.name, real, directory, linked: dirent.isSymbolicLink() });
    }
    return found.sort((a, b) => Number(b.directory) - Number(a.directory) || names.compare(a.name, b.name));
  }

  /** The live root a node id belongs to; an offline root is `unavailable`, not an empty folder. */
  async #rootFor(id: string): Promise<LiveRoot> {
    await this.#requireRoots();
    const live = this.#roots.get(id.split("/", 1)[0] as string);
    if (!live) throw new PluginError("not_found", "That item is not in a folder you granted.");
    if (!live.online) await this.#check();
    if (!live.online) throw new PluginError("unavailable", `${live.record.given} cannot be read right now.`);
    return live;
  }

  /** Locates a node id on disk. A missing file in a readable root leaves the index; a missing root goes offline instead. */
  async #locate(live: LiveRoot, id: string): Promise<Located> {
    try {
      return await locate([rootOf(live.record)], id);
    } catch (error) {
      if (!(error instanceof PluginError) || error.code !== "not_found") throw error;
      if (!(await isDirectory(live.record.real))) {
        this.#goOffline(live);
        throw new PluginError("unavailable", `${live.record.given} cannot be read right now.`);
      }
      this.#removeUnder(live, id.slice(id.indexOf("/") + 1));
      throw error;
    }
  }

  async list(node: string | undefined, cursor: string | undefined, limit: number): Promise<{ nodes: TreeNode[]; next?: string }> {
    await this.#requireRoots();
    if (node === undefined) {
      const online = [...this.#roots.values()].filter((r) => r.online).map((r) => r.record);
      const page = paginate(online, cursor, limit);
      return { nodes: page.items.map((root) => ({ id: root.id, kind: "folder", title: basename(root.real) || root.real })), ...(page.next ? { next: page.next } : {}) };
    }
    const live = await this.#rootFor(node);
    const at = await this.#locate(live, node);
    if (!at.stats.isDirectory()) throw new PluginError("invalid_params", "That item is a file, not a folder.");
    let entries: Entry[];
    try {
      entries = await this.#entries(live.record.real, at.real);
    } catch (error) {
      throw new PluginError("unavailable", `Cannot read that folder: ${errorCode(error)}.`);
    }
    const page = paginate(entries, cursor, limit);
    const nodes = await mapLimit(page.items, TAG_READS_AT_ONCE, async (entry): Promise<TreeNode | undefined> => {
      const segments = [...at.segments, entry.name];
      const id = idOf(at.root, segments);
      if (id.length > MAX_ID_LENGTH) return undefined;
      if (entry.directory) return { id, kind: "folder", title: entry.name };
      const track = await this.#refresh(live, segments.join("/"), entry.real).catch(() => undefined);
      return track && { id, kind: "track", title: track.title, track };
    });
    return { nodes: nodes.filter((n): n is TreeNode => n !== undefined), ...(page.next ? { next: page.next } : {}) };
  }

  /** Matches each word of the query against the path below the root and the tags, in the index of the readable folders. */
  async search(query: string, cursor: string | undefined, limit: number): Promise<{ tracks: Track[]; next?: string }> {
    await this.#requireRoots();
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const online = new Set([...this.#roots.values()].filter((r) => r.online).map((r) => r.record.id));
    const page = paginate(this.#store.search(words, online), cursor, limit);
    return { tracks: page.items, ...(page.next ? { next: page.next } : {}) };
  }

  /** An audio file the source holds as a track: not a folder, not hidden, not another kind of file. */
  async #file(id: string): Promise<{ live: LiveRoot; at: Located }> {
    const live = await this.#rootFor(id);
    const at = await this.#locate(live, id);
    if (!at.stats.isFile() || !isAudio(at.real) || at.segments.length === 0 || hidden(at.segments.join("/"))) {
      throw new PluginError("not_found", "That item is not an audio file.");
    }
    return { live, at };
  }

  async get(id: string): Promise<Track> {
    const { live, at } = await this.#file(id);
    const track = await this.#refresh(live, at.segments.join("/"), at.real).catch(() => undefined);
    if (!track) throw new PluginError("not_found", "That file can no longer be read.");
    return track;
  }

  async resolve(id: string): Promise<{ kind: "file"; path: string; format: string }> {
    const { at } = await this.#file(id);
    return { kind: "file", path: at.real, format: formatOf(at.real) };
  }

  async artwork(id: string): Promise<ArtworkResult> {
    const { at } = await this.#file(id);
    const cover = await readCover(at.real).catch(() => undefined);
    if (!cover) throw new PluginError("not_found", "That file has no embedded cover.");
    return artworkResult(cover);
  }

  /**
   * The track id of the file at an absolute path, as the host's import read it: the id the index walk gives that file,
   * which is its canonical path below the root (symlinks resolved, letter case as stored on disk). A file the walk only
   * reaches through a linked folder keeps that indexed id. A file not indexed yet is indexed on demand under its
   * canonical id; a path through a link is never indexed as a second track.
   */
  async locate(path: string): Promise<{ id: string }> {
    if (!isAbsolute(path)) throw new PluginError("invalid_params", "The path is not absolute.");
    if (this.#roots.size === 0) throw new PluginError("permission_denied", "No folder is granted.");
    const target = resolve(path);
    const real = await realpath(target).catch(() => undefined);
    for (const live of this.#roots.values()) {
      const root = live.record;
      // As typed, or (when the letters' case differs from the granted folder's) as the file system resolves it.
      const base = [root.real, root.given].find((folder) => isInside(folder, target) && relative(folder, target) !== "");
      if (base === undefined && (real === undefined || !isInside(root.real, real))) continue;
      if (real === undefined) throw new PluginError("not_found", "No such file.");
      if (!isInside(root.real, real)) throw new PluginError("permission_denied", "The path leads outside the folders you granted.");
      if (real === root.real) throw new PluginError("not_found", "A folder is not a track.");
      const canonical = relative(root.real, real).split(sep).join("/");
      const typed = base === undefined ? canonical : relative(base, target).split(sep).join("/");
      const viaLink = typed !== canonical && !root.files.has(canonical) && root.files.has(typed);
      if (viaLink && (await realpath(join(root.real, ...typed.split("/"))).catch(() => undefined)) === real) {
        return { id: `${root.id}/${typed}` };
      }
      const id = idOf(rootOf(root), canonical.split("/"));
      if (id.length > MAX_ID_LENGTH) throw new PluginError("not_found", "The path is too long for this source.");
      await this.get(id);
      return { id };
    }
    throw new PluginError("permission_denied", "The path is outside the folders you granted.");
  }

  scan(cursor: string | undefined, since: string | undefined, limit: number): Promise<LibraryScanResult> {
    return this.#store.scan(cursor, since, limit);
  }
}

const rootOf = (record: RootRecord): Root => ({ id: record.id, path: record.real });
