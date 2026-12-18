import { TRACK_COLOURS, type SortKey, type TrackColour } from "@mint-studio/ui";

/** A generated, fictional track for the gallery's table: no library data is read. */
export interface GalleryTrack {
  readonly id: string;
  readonly title: string;
  readonly artist: string;
  readonly bpm: number;
  readonly key: string;
  readonly seconds: number;
  readonly rating: number;
  readonly colour: TrackColour | null;
  readonly genre: string;
  readonly label: string;
  readonly year: number;
  readonly energy: number;
  readonly plays: number;
  readonly added: string;
}

const WORDS = ["Night", "Drive", "Glass", "Harbour", "Signal", "Velvet", "Orbit", "Static", "Echo", "Ember", "Tide", "Pulse", "Mirror", "Lantern", "Coastal", "Neon", "Quiet", "Hollow", "Summit", "Drift"];
const NOUNS = ["Corridor", "Skyline", "Garden", "Machine", "Theory", "Weather", "Avenue", "Season", "Current", "Ritual", "Engine", "Shore", "Frequency", "Archive", "Horizon", "Motion"];
const FIRST = ["Vela", "Oren", "Mika", "Juno", "Sable", "Teo", "Isla", "Remy", "Noor", "Kai"];
const LAST = ["Marín", "Holt", "Arden", "Quill", "Varga", "Lune", "Okafor", "Sorel", "Brandt", "Ishida"];
const GENRES = ["Deep House", "Techno", "Melodic Techno", "Progressive", "Breaks", "Minimal", "Electro", "Disco"];
const LABELS = ["Lowlight Records", "Tidal Works", "Northbound", "Paper Moon", "Strata", "Oddfellow"];
const KEYS = Array.from({ length: 12 }, (_, at) => [`${at + 1}A`, `${at + 1}B`]).flat();

/** A small deterministic generator, so the gallery looks the same on every load. */
function random(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 2 ** 32;
  };
}

export function galleryTracks(count: number): GalleryTrack[] {
  const next = random(7);
  const pick = <T,>(list: readonly T[]): T => list[Math.floor(next() * list.length)]!;
  return Array.from({ length: count }, (_, index) => {
    const day = 1 + Math.floor(next() * 700);
    const date = new Date(Date.UTC(2025, 0, day));
    return {
      id: `g${index}`,
      title: `${pick(WORDS)} ${pick(NOUNS)}${next() < 0.25 ? ` (${pick(WORDS)} Mix)` : ""}`,
      artist: `${pick(FIRST)} ${pick(LAST)}`,
      bpm: Math.round((112 + next() * 30) * 10) / 10,
      key: pick(KEYS),
      seconds: 180 + Math.floor(next() * 300),
      rating: Math.floor(next() * 6),
      colour: next() < 0.4 ? pick(TRACK_COLOURS) : null,
      genre: pick(GENRES),
      label: pick(LABELS),
      year: 1995 + Math.floor(next() * 31),
      energy: Math.round(next() * 100) / 100,
      plays: Math.floor(next() * 40),
      added: date.toISOString().slice(0, 10),
    };
  });
}

type Field = keyof Omit<GalleryTrack, "id">;
const FIELD: Readonly<Record<string, Field>> = { time: "seconds" };

/** Sorted by each key in turn; nulls last. */
export function sortTracks(tracks: readonly GalleryTrack[], sort: readonly SortKey[]): readonly GalleryTrack[] {
  if (sort.length === 0) return tracks;
  return [...tracks].sort((a, b) => {
    for (const key of sort) {
      const field = FIELD[key.column] ?? (key.column as Field);
      const left = a[field];
      const right = b[field];
      if (left === right) continue;
      if (left === null) return 1;
      if (right === null) return -1;
      const order = typeof left === "number" && typeof right === "number" ? left - right : String(left).localeCompare(String(right));
      return key.direction === "ascending" ? order : -order;
    }
    return 0;
  });
}
