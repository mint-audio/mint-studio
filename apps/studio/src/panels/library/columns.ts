import type { SortField } from "../../bridge/library";

/** Every column the Studio table can show (DESIGN.md, Library: rows), in the chooser's order. */
export type ColumnId =
  | "status" | "title" | "artist" | "album" | "genre" | "label" | "year" | "bpm" | "key" | "time" | "energy" | "lufs" | "rating" | "colour" | "tags"
  | "comment" | "added" | "plays" | "played" | "source" | "analysis";

export interface ColumnSpec {
  readonly id: ColumnId;
  readonly label: string;
  /** The header text when narrower than the label. */
  readonly short?: string;
  readonly sort: SortField | null;
  readonly width: number;
  readonly min: number;
  readonly align?: "end" | "center";
  /** The column the name of the row is read from; always shown. */
  readonly fixed?: true;
}

export const COLUMNS: readonly ColumnSpec[] = [
  { id: "status", label: "Art, stems and analysis", short: "", sort: null, width: 40, min: 40, align: "center", fixed: true },
  { id: "title", label: "Title", sort: "title", width: 200, min: 120, fixed: true },
  { id: "artist", label: "Artist", sort: "artist", width: 150, min: 90 },
  { id: "album", label: "Album", sort: "album", width: 160, min: 80 },
  { id: "genre", label: "Genre", sort: "genre", width: 120, min: 70 },
  { id: "label", label: "Label", sort: "label", width: 130, min: 70 },
  { id: "year", label: "Year", sort: "year", width: 56, min: 48, align: "end" },
  { id: "bpm", label: "BPM", sort: "bpm", width: 76, min: 60, align: "end" },
  { id: "key", label: "Key", sort: "key", width: 72, min: 56 },
  { id: "time", label: "Time", sort: "duration_s", width: 60, min: 52, align: "end" },
  { id: "energy", label: "Energy", sort: "energy", width: 88, min: 84 },
  { id: "lufs", label: "Loudness", short: "LUFS", sort: "loudness_lufs", width: 64, min: 56, align: "end" },
  { id: "rating", label: "Rating", sort: "rating", width: 104, min: 104 },
  { id: "colour", label: "Colour", sort: "colour", width: 88, min: 40 },
  { id: "tags", label: "Tags", sort: null, width: 160, min: 80 },
  { id: "comment", label: "Comment", sort: null, width: 180, min: 104 },
  { id: "added", label: "Date added", short: "Added", sort: "date_added", width: 112, min: 112, align: "end" },
  { id: "plays", label: "Plays", sort: "play_count", width: 64, min: 64, align: "end" },
  { id: "played", label: "Last played", short: "Played", sort: "last_played", width: 96, min: 80, align: "end" },
  { id: "source", label: "Source", sort: null, width: 96, min: 70 },
  { id: "analysis", label: "Analysis", sort: null, width: 112, min: 80 },
];

export const columnSpec = (id: ColumnId): ColumnSpec => COLUMNS.find((column) => column.id === id)!;

export interface ColumnState {
  readonly id: ColumnId;
  readonly width: number;
}

const STUDIO_DEFAULT: readonly ColumnId[] = ["status", "title", "artist", "bpm", "key", "time", "energy", "rating", "colour", "tags", "genre", "year", "comment", "added", "plays"];

export const DEFAULT_COLUMNS: readonly ColumnState[] = STUDIO_DEFAULT.map((id) => ({ id, width: columnSpec(id).width }));

/**
 * Booth shows a fixed set (DESIGN.md, What each shows: art, title, artist, BPM, key, time, rating, stems badge); the artist sits under the
 * title on the tall Booth rows, and the rating is one large button. BPM and key come first after the title; a narrow panel drops time,
 * then rating (TrackTable's `fitColumns`), never them.
 */
export const BOOTH_COLUMNS: readonly ColumnState[] = [
  { id: "status", width: 52 }, { id: "title", width: 240 }, { id: "bpm", width: 88 }, { id: "key", width: 84 }, { id: "time", width: 68 }, { id: "rating", width: 76 },
];

/** Keeps a saved column set usable: known ids once each, the fixed ones present, widths at least the minimum. */
export function sanitizeColumns(saved: unknown): readonly ColumnState[] {
  if (!Array.isArray(saved)) return DEFAULT_COLUMNS;
  const seen = new Set<ColumnId>();
  const out: ColumnState[] = [];
  for (const entry of saved) {
    const spec = COLUMNS.find((column) => column.id === (entry as { id?: unknown })?.id);
    if (!spec || seen.has(spec.id)) continue;
    seen.add(spec.id);
    const width = Number((entry as { width?: unknown }).width);
    out.push({ id: spec.id, width: Number.isFinite(width) ? Math.max(spec.min, Math.min(640, width)) : spec.width });
  }
  for (const spec of COLUMNS.filter((column) => column.fixed)) {
    if (!seen.has(spec.id)) out.splice(spec.id === "status" ? 0 : 1, 0, { id: spec.id, width: spec.width });
  }
  return out;
}
