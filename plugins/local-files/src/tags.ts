import { parseFile } from "music-metadata";
import type { IPicture } from "music-metadata";
import { basename, extname } from "node:path";
import { artworkMime, MAX_ARTWORK_BYTES } from "@mint-studio/plugin-sdk";
import type { Track } from "@mint-studio/plugin-sdk";

export const AUDIO_EXTENSIONS = new Set([".mp3", ".flac", ".wav", ".ogg", ".opus", ".m4a", ".aac", ".aif", ".aiff"]);

export const isAudio = (name: string) => AUDIO_EXTENSIONS.has(extname(name).toLowerCase());

/**
 * The version of what `readMeta` reports for a file, part of every change token: when it changes (2: an artist-less file reports
 * `artist: ""`, no longer the placeholder "Unknown artist"), every track's token changes once, so the host takes its tags again
 * instead of keeping what an earlier reader said (docs/plugin-api.md, `contentChangeToken`).
 */
export const TAGS_READER = 2;

/** A file's change token: its modification time in ns and size, and the tag reader's version. */
export const changeToken = (stats: { readonly mtimeNs: bigint; readonly size: bigint }) => `${stats.mtimeNs}-${stats.size}-r${TAGS_READER}`;

/** What the file itself says about a track: everything in a Track except what the index adds (id, dateAdded, fileSize, contentChangeToken). */
export type Meta = Omit<Track, "id" | "dateAdded" | "fileSize" | "contentChangeToken" | "artwork">;

const MAX_SHORT_TEXT = 256;
const MAX_COMMENT = 4096;

/** The container name the contract asks for, from the file extension: `.aif` and `.aiff` are both `aiff`. */
export const formatOf = (name: string) => {
  const extension = extname(name).slice(1).toLowerCase();
  return extension === "aif" ? "aiff" : extension;
};

/** "Artist - Title" is read from the file name when the tags do not say. */
function fromFilename(name: string): { title: string; artist?: string } {
  const stem = basename(name, extname(name)).trim();
  const split = stem.indexOf(" - ");
  if (split > 0 && split < stem.length - 3) return { artist: stem.slice(0, split).trim(), title: stem.slice(split + 3).trim() };
  return { title: stem };
}

/** The first non-empty entry, trimmed and cut to `max` characters (whole code points). */
function firstText(values: (string | undefined)[] | undefined, max: number): string | undefined {
  const value = values?.map((v) => v?.trim()).find((v) => v);
  return value === undefined ? undefined : Array.from(value).slice(0, max).join("");
}

const wholeIn = (value: number | undefined, min: number, max: number) => (value !== undefined && Number.isFinite(value) && Math.round(value) >= min && Math.round(value) <= max ? Math.round(value) : undefined);

/** The front cover if the tags mark one, else the first picture. */
const coverOf = (pictures: IPicture[] | undefined) => pictures?.find((p) => p.type === "Cover (front)") ?? pictures?.[0];

/** Whether `track.artwork` can answer with this picture: a JPEG, PNG or WebP of at most 4 MiB. */
const usable = (picture: IPicture | undefined) => picture !== undefined && picture.data.length <= MAX_ARTWORK_BYTES && artworkMime(picture.data) !== undefined;

/** Tags from the file, falling back to its name for anything missing or unreadable. */
export async function readMeta(path: string): Promise<Meta> {
  const named = fromFilename(path);
  let parsed: Awaited<ReturnType<typeof parseFile>> | undefined;
  try {
    parsed = await parseFile(path, { duration: true });
  } catch {
    parsed = undefined;
  }
  const common = parsed?.common;
  const format = parsed?.format;
  const meta: Meta = {
    title: common?.title?.trim() || named.title,
    // No placeholder: the host stores the artist as real metadata, and the UI and exporters show their own for "".
    artist: common?.artist?.trim() || named.artist || "",
  };
  if (common?.album?.trim()) meta.album = common.album.trim();
  if (format?.duration !== undefined && format.duration > 0) meta.durationSec = Math.round(format.duration * 1000) / 1000;
  if (common?.bpm !== undefined && common.bpm > 0) meta.bpm = common.bpm;
  if (common?.key?.trim()) meta.key = common.key.trim();
  const genre = firstText(common?.genre, MAX_SHORT_TEXT);
  if (genre) meta.genre = genre;
  const year = wholeIn(common?.year, 1, 9999);
  if (year) meta.year = year;
  const label = firstText(common?.label, MAX_SHORT_TEXT);
  if (label) meta.label = label;
  const comment = firstText(common?.comment?.map((c) => c.text), MAX_COMMENT);
  if (comment) meta.comment = comment;
  const remixer = firstText(common?.remixer, MAX_SHORT_TEXT);
  if (remixer) meta.remixer = remixer;
  const trackNumber = wholeIn(common?.track.no ?? undefined, 1, Number.MAX_SAFE_INTEGER);
  if (trackNumber) meta.trackNumber = trackNumber;
  meta.format = formatOf(path);
  const bitrate = wholeIn(format?.bitrate === undefined ? undefined : format.bitrate / 1000, 1, Number.MAX_SAFE_INTEGER);
  if (bitrate) meta.bitrate = bitrate;
  const sampleRate = wholeIn(format?.sampleRate, 8000, 768000);
  if (sampleRate) meta.sampleRate = sampleRate;
  if (usable(coverOf(common?.picture))) meta.artworkEmbedded = true;
  return meta;
}

/** The embedded cover's bytes as they are in the tags, or none. */
export async function readCover(path: string): Promise<Uint8Array | undefined> {
  const parsed = await parseFile(path, { duration: false });
  return coverOf(parsed.common.picture)?.data;
}
