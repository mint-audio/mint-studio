import type { HistoryPlay, HistorySession, HistorySessionSummary, LibraryTrack, Uid } from "../../bridge/library";
import { DECK_LETTER, formatTime } from "../../components/format";

const DATE = new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short", year: "numeric" });
const TIME = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });

export const formatDate = (iso: string): string => DATE.format(new Date(iso));
export const formatTimeOfDay = (iso: string): string => TIME.format(new Date(iso));

/** A session's name, or its start ("Fri, 12 Dec 2026 · 22:01") until the user names it (library-history: empty until named). */
export function sessionLabel(session: Pick<HistorySessionSummary, "name" | "started_at">): string {
  return session.name.trim() || `${formatDate(session.started_at)} · ${formatTimeOfDay(session.started_at)}`;
}

/** "1:12:05" over an hour, "4:31" below. */
export function formatDuration(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  if (seconds < 3600) return formatTime(seconds);
  const minutes = Math.floor((seconds % 3600) / 60);
  return `${Math.floor(seconds / 3600)}:${String(minutes).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
}

export interface PlayRow {
  readonly play: HistoryPlay;
  /** Null when the track was removed from the library (the play keeps its uid as a dangling reference). */
  readonly track: LibraryTrack | null;
}

export const trackTitle = (row: PlayRow): string => row.track?.meta.title ?? "Removed track";
export const trackArtist = (row: PlayRow): string => row.track?.meta.artist ?? "";

/** The plays the panel shows: counted ones, plus uncounted when asked, in play order. */
export function visiblePlays(session: HistorySession, tracks: ReadonlyMap<Uid, LibraryTrack>, includeUncounted: boolean): PlayRow[] {
  return [...session.plays]
    .filter((play) => includeUncounted || play.counted)
    .sort((a, b) => a.started_at.localeCompare(b.started_at))
    .map((play) => ({ play, track: tracks.get(play.track) ?? null }));
}

/** Rows whose title or artist contains every word of `search` (case and accents ignored). */
export function searchPlays(rows: readonly PlayRow[], search: string): PlayRow[] {
  const fold = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const words = fold(search).split(/\s+/).filter(Boolean);
  if (words.length === 0) return [...rows];
  return rows.filter((row) => {
    const text = fold(`${trackTitle(row)} ${trackArtist(row)}`);
    return words.every((word) => text.includes(word));
  });
}

/** The tracks of the rows, first play first, each once; removed tracks left out. */
export function uniqueTracks(rows: readonly PlayRow[]): Uid[] {
  const seen = new Set<Uid>();
  for (const row of rows) if (row.track) seen.add(row.track.uid);
  return [...seen];
}

/** A tracklist to paste into a post or a show's notes: "1. 22:03  A  Artist – Title  (4:31)". */
export function sessionAsText(session: HistorySession, rows: readonly PlayRow[]): string {
  const head = `${sessionLabel(session)}${session.name.trim() ? ` (${formatDate(session.started_at)})` : ""}`;
  const lines = rows.map((row, at) => {
    const artist = trackArtist(row);
    const name = artist ? `${artist} – ${trackTitle(row)}` : trackTitle(row);
    return `${at + 1}. ${formatTimeOfDay(row.play.started_at)}  ${DECK_LETTER[row.play.deck]}  ${name}  (${formatDuration(row.play.played_ms)})${row.play.counted ? "" : "  [not counted]"}`;
  });
  return [head, ...lines].join("\n");
}

const csvCell = (value: string | number | boolean): string => {
  const text = String(value);
  return /[",\n\r]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
};

/** RFC 4180 CSV with a header row; times in ISO 8601 so a spreadsheet sorts them. */
export function sessionAsCsv(rows: readonly PlayRow[]): string {
  const header = ["number", "started_at", "deck", "artist", "title", "played_seconds", "counted"];
  const lines = rows.map((row, at) =>
    [at + 1, row.play.started_at, DECK_LETTER[row.play.deck] ?? row.play.deck, trackArtist(row), trackTitle(row), Math.round(row.play.played_ms / 1000), row.play.counted]
      .map(csvCell).join(","));
  return [header.join(","), ...lines].join("\r\n");
}
