import { parseFile } from "music-metadata";
import { basename, extname } from "node:path";
import type { Track } from "@mint-studio/plugin-sdk";

export const AUDIO_EXTENSIONS = new Set([".mp3", ".flac", ".wav", ".ogg", ".opus", ".m4a", ".aac", ".aif", ".aiff"]);

export const isAudio = (name: string) => AUDIO_EXTENSIONS.has(extname(name).toLowerCase());

export type Meta = Omit<Track, "id">;

/** "Artist - Title" is read from the file name when the tags do not say. */
function fromFilename(name: string): { title: string; artist?: string } {
  const stem = basename(name, extname(name)).trim();
  const split = stem.indexOf(" - ");
  if (split > 0 && split < stem.length - 3) return { artist: stem.slice(0, split).trim(), title: stem.slice(split + 3).trim() };
  return { title: stem };
}

/** Tags from the file, falling back to its name for anything missing or unreadable. */
export async function readMeta(path: string): Promise<Meta> {
  const named = fromFilename(path);
  let common: Awaited<ReturnType<typeof parseFile>>["common"] | undefined;
  let duration: number | undefined;
  try {
    const parsed = await parseFile(path, { duration: true, skipCovers: true });
    common = parsed.common;
    duration = parsed.format.duration;
  } catch {
    common = undefined;
  }
  const meta: Meta = {
    title: common?.title?.trim() || named.title,
    artist: common?.artist?.trim() || named.artist || "Unknown artist",
  };
  if (common?.album?.trim()) meta.album = common.album.trim();
  if (duration !== undefined && duration > 0) meta.durationSec = Math.round(duration * 1000) / 1000;
  if (common?.bpm !== undefined && common.bpm > 0) meta.bpm = common.bpm;
  if (common?.key?.trim()) meta.key = common.key.trim();
  return meta;
}
