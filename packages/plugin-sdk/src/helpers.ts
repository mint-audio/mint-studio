import { realpath } from "node:fs/promises";
import path from "node:path";
import { PluginError } from "./errors.ts";
import type { ArtworkResult } from "./types.ts";

/** Largest embedded cover `track.artwork` may answer with, in bytes. */
export const MAX_ARTWORK_BYTES = 4 * 1024 * 1024;

const SIGNATURES: Record<ArtworkResult["mime"], (bytes: Uint8Array) => boolean> = {
  "image/jpeg": (b) => b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff,
  "image/png": (b) => [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a].every((v, i) => b[i] === v),
  "image/webp": (b) => b.length >= 12 && String.fromCharCode(...b.subarray(0, 4)) === "RIFF" && String.fromCharCode(...b.subarray(8, 12)) === "WEBP",
};

/** The image type of cover bytes as they are in the tags, if it is one `track.artwork` may answer with. */
export function artworkMime(bytes: Uint8Array): ArtworkResult["mime"] | undefined {
  return (Object.keys(SIGNATURES) as ArtworkResult["mime"][]).find((mime) => SIGNATURES[mime](bytes));
}

/**
 * The `track.artwork` answer for embedded cover bytes. A cover that is not JPEG, PNG or WebP, or is larger than
 * 4 MiB, is answered `not_found`, as the contract says; the host treats anything else as a protocol violation.
 */
export function artworkResult(bytes: Uint8Array): ArtworkResult {
  const mime = artworkMime(bytes);
  if (!mime) throw new PluginError("not_found", "The embedded cover is not a JPEG, PNG or WebP image.");
  if (bytes.length > MAX_ARTWORK_BYTES) throw new PluginError("not_found", "The embedded cover is larger than 4 MiB.");
  return { mime, data: Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength).toString("base64") };
}

export interface Located {
  /** The granted root, as the host gave it. */
  root: string;
  /** The file's path below the root, with `/` separators. */
  relative: string;
  /** The file's real path. */
  real: string;
}

const inside = (root: string, candidate: string) => {
  const relative = path.relative(root, candidate);
  return relative !== "" && relative !== ".." && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative);
};

/**
 * Resolves an absolute path against the granted roots, as `track.locate` and `Resolved.file.path` require: a
 * descendant of a root, with links not followed out of it. `permission_denied` outside every root, `not_found` for a
 * path inside a root that does not exist.
 */
export async function resolveInRoots(folders: readonly string[], file: string): Promise<Located> {
  if (!path.isAbsolute(file)) throw new PluginError("invalid_params", "The path is not absolute.");
  const normalized = path.resolve(file);
  for (const root of folders) {
    if (!inside(path.resolve(root), normalized)) continue;
    const real = await realpath(normalized).catch(() => {
      throw new PluginError("not_found", "No such file.");
    });
    const realRoot = await realpath(root).catch(() => {
      throw new PluginError("not_found", "The granted folder is not available.");
    });
    if (!inside(realRoot, real)) throw new PluginError("permission_denied", "The path leads outside the granted folders.");
    return { root, relative: path.relative(realRoot, real).split(path.sep).join("/"), real };
  }
  throw new PluginError("permission_denied", "The path is outside the granted folders.");
}
