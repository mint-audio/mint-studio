/** Path arithmetic for relinking moved files: a folder in an imported XML mapped onto the folder the music is in now. */

const segments = (path: string): string[] => path.split(/[\\/]+/).filter((part, at) => part !== "" || at === 0);
const separatorOf = (path: string): string => (path.includes("\\") && !path.includes("/") ? "\\" : "/");

/** The deepest folder every path sits in (by segment, case-insensitive), in the first path's spelling; "" when they share none. */
export function commonFolder(paths: readonly string[]): string {
  const first = paths[0];
  if (first === undefined) return "";
  const split = paths.map((path) => segments(path).slice(0, -1));
  const head = split[0]!;
  let depth = head.length;
  for (const parts of split.slice(1)) {
    let same = 0;
    while (same < Math.min(depth, parts.length) && parts[same]!.toLowerCase() === head[same]!.toLowerCase()) same += 1;
    depth = same;
  }
  const shared = head.slice(0, depth);
  return shared.length === 0 || (shared.length === 1 && shared[0] === "") ? "" : shared.join(separatorOf(first));
}

/**
 * `path` with its leading `from` folder replaced by `to`, the rest joined with `to`'s separator; null when `path` is not inside `from`.
 * Folders match by whole segments, case-insensitively, either separator (a Windows XML relinked on macOS and back).
 */
export function mapFolder(path: string, from: string, to: string): string | null {
  const old = segments(path);
  const prefix = segments(from.trim());
  if (prefix.length === 0 || (prefix.length === 1 && prefix[0] === "") || prefix.length >= old.length) return null;
  for (let at = 0; at < prefix.length; at += 1) if (prefix[at]!.toLowerCase() !== old[at]!.toLowerCase()) return null;
  const separator = separatorOf(to);
  return `${to.replace(/[\\/]+$/, "")}${separator}${old.slice(prefix.length).join(separator)}`;
}
