import { PluginError } from "@mint-studio/plugin-sdk";
import type { Track } from "@mint-studio/plugin-sdk";

// The parts of Mint's /api/v1 documents this plugin reads. Mint returns its app documents unchanged (camelCase), so
// anything missing or mistyped means a server this plugin does not understand: that is `unavailable`, never an empty library.

type Json = Record<string, unknown>;

const unexpected = (what: string) => new PluginError("unavailable", `The Mint server sent an unexpected ${what}.`);

export const record = (value: unknown, what: string): Json => {
  if (typeof value !== "object" || value === null || Array.isArray(value)) throw unexpected(what);
  return value as Json;
};

export const list = (value: unknown, what: string): unknown[] => {
  if (!Array.isArray(value)) throw unexpected(what);
  return value;
};

export const text = (value: unknown, what: string): string => {
  if (typeof value !== "string") throw unexpected(what);
  return value;
};

/**
 * The artist as the contract wants it: `""` when Mint has none. Mint's ingest stores its own placeholder ("Unknown
 * Artist" from file tags, "Unknown artist" from catalog requests) instead of leaving the artist empty, and the host would
 * keep that as real metadata and copy it into exports.
 */
const artistOf = (value: unknown): string => {
  const artist = text(value, "track artist");
  return artist.trim().toLowerCase() === "unknown artist" ? "" : artist;
};

const optionalText = (value: unknown): string | undefined => (typeof value === "string" && value.length > 0 ? value : undefined);
const positive = (value: unknown): number | undefined => (typeof value === "number" && Number.isFinite(value) && value > 0 ? value : undefined);
/** Mint's `year` (null when unknown), as the contract's release year: a whole number from 1 to 9999. */
const releaseYear = (value: unknown): number | undefined => (typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 9999 ? value : undefined);
/** Mint's `updatedAt` stamp changes whenever the track's file or metadata does, so it is the track's change token (1 to 128 characters). */
const changeToken = (value: unknown): string | undefined => (typeof value === "string" && value.length > 0 && value.length <= 128 ? value : undefined);

/** A `page` number of the next page, or none: Mint sends `nextPage: null` (or `hasMore: false`) on the last one. */
export const nextPage = (value: unknown): number | undefined => (typeof value === "number" && Number.isInteger(value) && value >= 0 ? value : undefined);

/** Mint serves artwork from a path on the server (`/api/artwork/{id}`); the host fetches it with the account's token, but only over https (or http to 127.0.0.1). */
function artworkUrl(base: string, path: unknown): string | undefined {
  if (typeof path !== "string" || !path.startsWith("/")) return undefined;
  const { protocol, hostname } = new URL(base);
  if (protocol !== "https:" && !(protocol === "http:" && hostname === "127.0.0.1")) return undefined;
  return `${base}${path}`;
}

/** A TrackView, as in likes, library search and playlist entries. `year` and `contentChangeToken` are revision 1 fields; `serve` leaves them out for an older host. */
export function trackFromView(base: string, value: unknown): Track {
  const view = record(value, "track");
  const track: Track = { id: text(view.id, "track id"), title: text(view.title, "track title"), artist: artistOf(view.artist) };
  const album = optionalText(view.album);
  if (album) track.album = album;
  const duration = positive(view.durationSec);
  if (duration) track.durationSec = duration;
  const artwork = artworkUrl(base, optionalText(view.artworkUrl));
  if (artwork) track.artwork = artwork;
  if (view.explicit === true) track.explicit = true;
  const year = releaseYear(view.year);
  if (year) track.year = year;
  const token = changeToken(view.updatedAt);
  if (token) track.contentChangeToken = token;
  return track;
}

/** A player item, as `GET /tracks?ids=` returns: the duration is in whole seconds and the picture is `thumb`. */
export function trackFromItem(base: string, value: unknown): Track {
  const item = record(value, "track");
  const track: Track = { id: text(item.id, "track id"), title: text(item.title, "track title"), artist: artistOf(item.artist) };
  const album = optionalText(item.album);
  if (album) track.album = album;
  const duration = positive(item.duration);
  if (duration) track.durationSec = duration;
  const artwork = artworkUrl(base, optionalText(item.thumb));
  if (artwork) track.artwork = artwork;
  if (item.explicit === true) track.explicit = true;
  return track;
}
