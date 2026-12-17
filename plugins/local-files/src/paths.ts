import { createHash } from "node:crypto";
import { realpath, stat } from "node:fs/promises";
import type { Stats } from "node:fs";
import { basename, isAbsolute, join, relative, sep } from "node:path";
import { PluginError } from "@mint-studio/plugin-sdk";

export interface Root {
  id: string;
  /** Canonical path of the granted folder. */
  path: string;
}

export interface Located {
  root: Root;
  /** Canonical path, symlinks resolved, verified to lie inside the root. */
  real: string;
  stats: Stats;
  /** Path segments below the root. */
  segments: string[];
}

export const rootIdOf = (canonicalPath: string) => createHash("sha256").update(canonicalPath).digest("hex").slice(0, 10);

/** A node id is the root id, then the posix path below it: `<root>/<a>/<b>`. */
export const idOf = (root: Root, segments: string[]) => [root.id, ...segments].join("/");

export function isInside(root: string, candidate: string): boolean {
  const rel = relative(root, candidate);
  return rel === "" || (rel !== ".." && !rel.startsWith(`..${sep}`) && !isAbsolute(rel));
}

/** Canonicalises the granted folders. Returns the usable roots and the entries that are not absolute paths to readable folders. */
export async function openRoots(paths: string[]): Promise<{ roots: Root[]; skipped: string[] }> {
  const roots = new Map<string, Root>();
  const skipped: string[] = [];
  for (const path of paths) {
    try {
      if (!isAbsolute(path)) throw new Error("not absolute");
      const real = await realpath(path);
      if (!(await stat(real)).isDirectory()) throw new Error("not a folder");
      roots.set(real, { id: rootIdOf(real), path: real });
    } catch {
      skipped.push(path);
    }
  }
  return { roots: [...roots.values()], skipped };
}

/**
 * Maps a node id to a file or folder inside a granted root. Ids with `..`, separators or drive letters in a segment are refused, and
 * the canonical path (after following symlinks) must still lie inside the root, so nothing outside a granted folder is ever read.
 */
export async function locate(roots: Root[], id: string): Promise<Located> {
  const [rootId, ...segments] = id.split("/");
  const root = roots.find((r) => r.id === rootId);
  if (!root) throw new PluginError("not_found", "That item is not in a folder you granted.");
  if (segments.some((s) => s === "" || s === "." || s === ".." || basename(s) !== s || s.includes("\0"))) {
    throw new PluginError("permission_denied", "That path leaves the folders you granted.");
  }
  let real: string;
  let stats: Stats;
  try {
    real = await realpath(join(root.path, ...segments));
    if (!isInside(root.path, real)) throw new PluginError("permission_denied", "That path leaves the folders you granted.");
    stats = await stat(real);
  } catch (error) {
    if (error instanceof PluginError) throw error;
    const code = (error as NodeJS.ErrnoException).code;
    if (segments.length > 0 && (code === "ENOENT" || code === "ENOTDIR")) throw new PluginError("not_found", "That file or folder no longer exists.");
    throw new PluginError("unavailable", `Cannot read ${segments.length ? "that folder" : root.path}: ${code ?? "unknown error"}.`);
  }
  return { root, real, stats, segments };
}
