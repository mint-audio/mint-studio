import { readdir, realpath, stat } from "node:fs/promises";
import { basename, extname, join } from "node:path";
import { PluginError } from "@mint-studio/plugin-sdk";
import type { Track, TreeNode } from "@mint-studio/plugin-sdk";
import { idOf, isInside, locate, openRoots } from "./paths.ts";
import type { Located, Root } from "./paths.ts";
import { isAudio, readMeta } from "./tags.ts";
import type { Meta } from "./tags.ts";

const MAX_ID_LENGTH = 512;
const TAG_READS_AT_ONCE = 8;
const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

interface Entry {
  name: string;
  real: string;
  directory: boolean;
}

interface Page<T> {
  items: T[];
  next?: string;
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

/** The granted folders as a browse tree. Every call reads the disk again, so there is nothing to watch or invalidate. */
export class LocalLibrary {
  #roots: Root[] = [];
  #skipped: string[] = [];
  #meta = new Map<string, { mtimeMs: number; size: number; meta: Meta }>();

  get signedIn() {
    return this.#roots.length > 0;
  }

  /** Granted folders that are not absolute paths to readable folders. */
  get skipped() {
    return this.#skipped;
  }

  async configure(paths: string[]) {
    const { roots, skipped } = await openRoots(paths);
    this.#roots = roots;
    this.#skipped = skipped;
    this.#meta.clear();
  }

  #requireRoots() {
    if (this.#roots.length > 0) return;
    if (this.#skipped.length > 0) throw new PluginError("unavailable", `None of the chosen folders can be read: ${this.#skipped.join(", ")}.`);
    throw new PluginError("unauthenticated", "Choose a folder with music to browse.");
  }

  async #metaFor(real: string, size: number, mtimeMs: number): Promise<Meta> {
    const cached = this.#meta.get(real);
    if (cached && cached.mtimeMs === mtimeMs && cached.size === size) return cached.meta;
    const meta = await readMeta(real);
    this.#meta.set(real, { mtimeMs, size, meta });
    return meta;
  }

  async #track(root: Root, segments: string[], real: string): Promise<Track> {
    const { size, mtimeMs } = await stat(real);
    return { id: idOf(root, segments), ...(await this.#metaFor(real, size, mtimeMs)) };
  }

  /** The folders and audio files directly inside `dir`; symlinks that lead outside the root and hidden files are left out. */
  async #entries(root: Root, dir: string): Promise<Entry[]> {
    const found: Entry[] = [];
    for (const dirent of await readdir(dir, { withFileTypes: true })) {
      if (dirent.name.startsWith(".")) continue;
      let real = join(dir, dirent.name);
      let directory = dirent.isDirectory();
      if (dirent.isSymbolicLink()) {
        try {
          real = await realpath(real);
          if (!isInside(root.path, real)) continue;
          directory = (await stat(real)).isDirectory();
        } catch {
          continue;
        }
      } else if (!directory && !dirent.isFile()) {
        continue;
      }
      if (directory || isAudio(dirent.name)) found.push({ name: dirent.name, real, directory });
    }
    return found.sort((a, b) => Number(b.directory) - Number(a.directory) || names.compare(a.name, b.name));
  }

  async list(node: string | undefined, cursor: string | undefined, limit: number): Promise<{ nodes: TreeNode[]; next?: string }> {
    this.#requireRoots();
    if (node === undefined) {
      const page = paginate(this.#roots, cursor, limit);
      return { nodes: page.items.map((root) => ({ id: root.id, kind: "folder", title: basename(root.path) || root.path })), next: page.next };
    }
    const at = await locate(this.#roots, node);
    if (!at.stats.isDirectory()) throw new PluginError("invalid_params", "That item is a file, not a folder.");
    let entries: Entry[];
    try {
      entries = await this.#entries(at.root, at.real);
    } catch (error) {
      throw new PluginError("unavailable", `Cannot read that folder: ${(error as NodeJS.ErrnoException).code ?? "unknown error"}.`);
    }
    const page = paginate(entries, cursor, limit);
    const nodes = await mapLimit(page.items, TAG_READS_AT_ONCE, async (entry): Promise<TreeNode | undefined> => {
      const segments = [...at.segments, entry.name];
      const id = idOf(at.root, segments);
      if (id.length > MAX_ID_LENGTH) return undefined;
      if (entry.directory) return { id, kind: "folder", title: entry.name };
      const track = await this.#track(at.root, segments, entry.real).catch(() => undefined);
      return track && { id, kind: "track", title: track.title, track };
    });
    return { nodes: nodes.filter((n): n is TreeNode => n !== undefined), ...(page.next ? { next: page.next } : {}) };
  }

  /** Rescans every granted folder and matches each word of the query against the path and the tags. */
  async search(query: string, cursor: string | undefined, limit: number): Promise<{ tracks: Track[]; next?: string }> {
    this.#requireRoots();
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const files: { root: Root; segments: string[]; real: string }[] = [];
    for (const root of this.#roots) {
      const seen = new Set<string>();
      const walk = async (dir: string, segments: string[]) => {
        if (seen.has(dir)) return;
        seen.add(dir);
        for (const entry of await this.#entries(root, dir)) {
          const below = [...segments, entry.name];
          if (entry.directory) await walk(entry.real, below);
          else if (idOf(root, below).length <= MAX_ID_LENGTH) files.push({ root, segments: below, real: entry.real });
        }
      };
      try {
        await walk(root.path, []);
      } catch (error) {
        throw new PluginError("unavailable", `Cannot read ${root.path}: ${(error as NodeJS.ErrnoException).code ?? "unknown error"}.`);
      }
    }
    const tracks = (await mapLimit(files, TAG_READS_AT_ONCE, (f) => this.#track(f.root, f.segments, f.real).catch(() => undefined)))
      .filter((t): t is Track => t !== undefined)
      .filter((t) => {
        const haystack = `${t.id.slice(t.id.indexOf("/") + 1)} ${t.title} ${t.artist} ${t.album ?? ""}`.toLowerCase();
        return words.every((w) => haystack.includes(w));
      })
      .sort((a, b) => names.compare(a.id, b.id));
    const page = paginate(tracks, cursor, limit);
    return { tracks: page.items, ...(page.next ? { next: page.next } : {}) };
  }

  async #file(id: string): Promise<Located> {
    this.#requireRoots();
    const at = await locate(this.#roots, id);
    if (!at.stats.isFile() || !isAudio(at.real) || at.segments.length === 0) throw new PluginError("not_found", "That item is not an audio file.");
    return at;
  }

  async get(id: string): Promise<Track> {
    const at = await this.#file(id);
    return this.#track(at.root, at.segments, at.real);
  }

  async resolve(id: string): Promise<{ kind: "file"; path: string; format: string }> {
    const at = await this.#file(id);
    return { kind: "file", path: at.real, format: extname(at.real).slice(1).toLowerCase() };
  }
}
