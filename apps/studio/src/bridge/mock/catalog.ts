// The fictional collection every mock bridge shares: one deterministic list of ~2,000 tracks, so the source browser, the library,
// analysis, waveforms and suggestions all describe the same songs. Generated from word lists; no real titles, artists or private data.
import type { AnalysisResult, Section } from "../analysis";
import type { Track } from "../host";
import { camelot, type MusicalKey, type TrackColour, type Uid } from "../library";
import { MOCK_SECTION_BEATS, mockSection, type MockTrackShape } from "../mockWaveform";
import { ulid } from "../uid";

export const LOCAL_SOURCE = "org.mint.source.local-files";
export const MINT_SOURCE = "org.mint.source.mint";
export const STEM_MODEL = "htdemucs";
/** The demo machine's graphics card, named alike by setup, benchmarks and stem jobs. */
export const DEMO_GPU = "NVIDIA GeForce RTX 3060 Laptop GPU";
export const BEATS_MODEL = { id: "beat-this-small", sha256: "6b1f3c0e9a7d2b4c8e5f0a1d3c6b9e2f4a7d0c3b6e9f2a5d8c1b4e7f0a3d6c9b" } as const;
export const KEY_MODEL = { id: "keynet-v2", sha256: "0c9e8d7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0c9d" } as const;
const DAY = 86_400_000;
/** Ids carry a fixed time so the collection is identical on every load. */
const ID_EPOCH = Date.UTC(2023, 0, 9);

/** A seeded generator (mulberry32): the same seed always draws the same numbers. */
export function seeded(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** A 64-hex track hash of a text (FNV-1a rounds), the shape `engine-cache-ref` wants. */
export function hashHex(text: string): string {
  let out = "";
  for (let round = 0; out.length < 64; round += 1) {
    let h = 2166136261 ^ round;
    for (const char of text) h = Math.imul(h ^ char.charCodeAt(0), 16777619);
    out += (h >>> 0).toString(16).padStart(8, "0");
  }
  return out.slice(0, 64);
}

/** A stable ULID for the `serial`th record of a `kind` (tracks, tags, crates, …). */
export function demoUid(kind: number, serial: number): Uid {
  return ulid(ID_EPOCH + kind * 1_000_000 + serial, Array.from({ length: 16 }, (_, at) => Math.floor(serial / 32 ** (15 - at)) % 32));
}

export interface CatalogEntry {
  readonly index: number;
  readonly uid: Uid;
  readonly plugin_id: string;
  readonly track_id: string;
  /** The track hash the host's stems and analysis are keyed by. */
  readonly hash: string;
  readonly title: string;
  readonly artist: string;
  readonly album?: string;
  readonly genre: string;
  readonly label: string;
  readonly year: number;
  readonly remixer?: string;
  /** The true tempo; null for the beatless track. */
  readonly bpm: number | null;
  readonly key: MusicalKey;
  readonly keyConfidence: number;
  readonly keySource: "dsp" | "neural";
  readonly gridTrust: number;
  readonly firstBeat: number;
  readonly energy: number;
  readonly lufs: number;
  readonly truePeak: number;
  readonly sampleRate: number;
  readonly durationMs: number;
  readonly rating: 0 | 1 | 2 | 3 | 4 | 5;
  readonly colour: TrackColour | null;
  readonly comment: string;
  /** `Category/Tag` names from `DEMO_TAGS`. */
  readonly tags: readonly string[];
  readonly addedDaysAgo: number;
  readonly plays: number;
  readonly lastPlayedDaysAgo: number | null;
  readonly hasStems: boolean;
  readonly analysed: boolean;
  readonly missing: boolean;
  readonly sung: boolean;
  readonly file?: { readonly path: string; readonly size_bytes: number };
}

interface Genre {
  readonly name: string;
  readonly bpm: readonly [number, number];
  readonly energy: readonly [number, number];
  readonly minutes: readonly [number, number];
  readonly weight: number;
  readonly sung: number;
  readonly tag?: string;
}

const GENRES: readonly Genre[] = [
  { name: "House", bpm: [119, 126], energy: [0.55, 0.8], minutes: [5, 7.5], weight: 20, sung: 0.55, tag: "Genre/Classic" },
  { name: "Deep House", bpm: [115, 123], energy: [0.4, 0.65], minutes: [5.5, 8], weight: 12, sung: 0.45, tag: "Genre/Deep" },
  { name: "Tech House", bpm: [124, 128], energy: [0.6, 0.85], minutes: [5.5, 7], weight: 14, sung: 0.3, tag: "Genre/Tech" },
  { name: "Techno", bpm: [128, 140], energy: [0.65, 0.95], minutes: [5.5, 8], weight: 14, sung: 0.1, tag: "Genre/Hard" },
  { name: "Melodic Techno", bpm: [120, 126], energy: [0.5, 0.78], minutes: [6, 8.5], weight: 6, sung: 0.25, tag: "Genre/Melodic" },
  { name: "Disco", bpm: [110, 124], energy: [0.55, 0.8], minutes: [4.5, 7], weight: 6, sung: 0.8, tag: "Genre/Disco" },
  { name: "Nu Disco", bpm: [112, 122], energy: [0.5, 0.75], minutes: [4.5, 6.5], weight: 5, sung: 0.6, tag: "Genre/Disco" },
  { name: "Afro House", bpm: [118, 124], energy: [0.55, 0.82], minutes: [6, 8], weight: 5, sung: 0.6, tag: "Genre/Tribal" },
  { name: "UK Garage", bpm: [130, 136], energy: [0.6, 0.85], minutes: [4, 6], weight: 4, sung: 0.75, tag: "Genre/Garage" },
  { name: "Breaks", bpm: [125, 135], energy: [0.6, 0.88], minutes: [4.5, 6.5], weight: 4, sung: 0.35, tag: "Genre/Breaks" },
  { name: "Electro", bpm: [125, 133], energy: [0.6, 0.88], minutes: [4.5, 6.5], weight: 3, sung: 0.2 },
  { name: "Drum & Bass", bpm: [170, 175], energy: [0.75, 0.98], minutes: [4.5, 6.5], weight: 6, sung: 0.4, tag: "Genre/Breaks" },
  { name: "Downtempo", bpm: [80, 100], energy: [0.2, 0.45], minutes: [4, 6.5], weight: 4, sung: 0.5, tag: "Genre/Deep" },
  { name: "Hip-Hop", bpm: [84, 98], energy: [0.45, 0.7], minutes: [3, 4.5], weight: 3, sung: 0.95 },
  { name: "Dub", bpm: [70, 80], energy: [0.25, 0.5], minutes: [4.5, 7], weight: 1, sung: 0.3 },
];

const TITLE_A = [
  "Amber", "Hollow", "Neon", "Quiet", "Velvet", "Paper", "Static", "Golden", "Midnight", "Slow", "Copper", "Glass", "Silver", "Distant", "Electric",
  "Faded", "Lunar", "Restless", "Tidal", "Wild", "Northern", "Open", "Broken", "Endless", "Bright", "Hidden", "Liquid", "Crystal", "Second", "Low",
  "Heavy", "Gentle", "Sunken", "Burning", "Cold", "Early", "Last", "Blue", "Violet", "Sodium", "Coastal", "Pale", "Inner", "Outer", "Rising", "Silent",
];
const TITLE_B = [
  "Harbor", "Signal", "Garden", "Engine", "Lantern", "Circuit", "Meadow", "Orbit", "Station", "Echo", "Tide", "Horizon", "Mirror", "River", "Pulse",
  "Window", "Ritual", "Motion", "Shelter", "Current", "Comet", "Desert", "Fever", "Frequency", "Gravity", "Haze", "Island", "Junction", "Kingdom",
  "Machine", "Night Bus", "Ocean", "Parade", "Prism", "Rooftop", "Satellite", "Skyline", "Spiral", "Summer", "Tunnel", "Voltage", "Weather", "Wire",
  "Avenue", "Cascade", "Daylight", "Ember", "Fountain", "Lighthouse", "Monsoon", "Overpass", "Pavement", "Reverie", "Saltwater", "Undertow",
];
const PHRASES = [
  "Don't Let Go", "Hold On Tight", "All Night Long", "Feel It Again", "Move Your Body", "Never Enough", "Keep Me Close", "Out Of Time",
  "Lost In The Sound", "Take Me Higher", "Where We Go", "Into The Light", "Say My Name", "Running Back", "One More Time Tonight", "Closer Now",
  "Breathe In", "Before Sunrise", "Turn It Around", "Somewhere Else", "Let It Rain", "Higher Ground Again", "Free Your Mind", "Talk To Me",
];
const MIXES = ["Original Mix", "Extended Mix", "Club Mix", "Dub", "Instrumental", "Edit", "VIP", "Vocal Mix", "Late Night Mix"];
const FIRST = [
  "Nadia", "Tomas", "Ilse", "Kofi", "Marisol", "Jonah", "Ayla", "Ruben", "Sanne", "Dario", "Esme", "Linus", "Priya", "Mateo", "Oona", "Felix",
  "Yara", "Bastian", "Noor", "Elio", "Tove", "Ines", "Caspar", "Lea", "Hugo", "Mira", "Anouk", "Remy", "Saskia", "Idris", "Vera", "Otis",
];
const LAST = [
  "Voss", "Arden", "Kell", "Marlow", "Okafor", "Lindqvist", "Brandt", "Castell", "Duval", "Ferro", "Halden", "Ivers", "Janssen", "Korhonen",
  "Laurent", "Moreau", "Nakai", "Ostrova", "Pell", "Quist", "Rook", "Sandoval", "Thorne", "Ueda", "Valli", "Wexley", "Yilmaz", "Zeller",
];
const PROJECT_A = ["Pale", "Velvet", "Static", "Night", "Glass", "Hollow", "Low", "Neon", "Paper", "Soft", "Cold", "Slow", "Second", "Tidal", "Lunar"];
const PROJECT_B = ["Arcade", "Harbour", "Assembly", "Collective", "Machines", "Season", "Gardens", "Theory", "Rooms", "Signals", "Bureau", "Club", "Orchestra", "Society"];
const LABELS = [
  "Glasshouse Records", "Low Orbit", "Tidewater", "Paper Moon Audio", "Northbound", "Kiln Recordings", "Salt Flat", "Copperline", "Night Bus Music",
  "Mossgrove", "Half Light", "Signal & Noise", "Common Ground", "Pinewood Tapes", "Lumen", "Sodium Lights", "Undertow Records", "Open Air",
  "Fieldwork", "Second Floor", "Basement Theory", "Harbour Sound", "Violet Hour", "Slow Burn", "Concrete Garden", "Daybreak Audio",
];
const COMMENTS = [
  "", "", "", "", "", "Long intro, mix in early", "Vocal from 1:30", "Great warm-up opener", "Peak-time weapon", "Big break at the halfway",
  "Clean outro for 32 bars", "Works with acapellas", "Crowd favourite", "Rolling bassline", "Use the dub for layering", "Key change in the break",
  "Short track: plan the next one", "Played at the rooftop party", "Ends on a cold stop", "Piano break",
];

/** The prepared tag catalog: categories in order, each with its tags in order. */
export const DEMO_TAGS: readonly { readonly name: string; readonly tags: readonly string[] }[] = [
  { name: "Genre", tags: ["Classic", "Deep", "Tech", "Hard", "Melodic", "Disco", "Tribal", "Garage", "Breaks"] },
  { name: "Components", tags: ["Vocal", "Instrumental", "Piano", "Strings", "Acapella-friendly", "Big drop", "Percussive"] },
  { name: "Situation", tags: ["Warm-up", "Build", "Peak", "After-hours", "Closer", "Sunrise"] },
];

const FORMATS = [
  { ext: "mp3", share: 0.45, bytesPerSecond: 40_000 },
  { ext: "flac", share: 0.25, bytesPerSecond: 110_000 },
  { ext: "wav", share: 0.1, bytesPerSecond: 176_400 },
  { ext: "aiff", share: 0.1, bytesPerSecond: 176_400 },
  { ext: "m4a", share: 0.1, bytesPerSecond: 32_000 },
] as const;
const COLOURS: readonly TrackColour[] = ["green", "green", "blue", "red", "pink", "orange", "yellow", "aqua", "purple", "red"];

/** How many tracks the demo collection holds, and which of them are special. */
export const CATALOG_SIZE = 2000;
const MINT_FROM = 1890;
const BEATLESS = 733;
const MISSING = new Set([347, 612, 905, 1288, 1501, 1777, 1834]);

const between = (rand: () => number, [low, high]: readonly [number, number]) => low + rand() * (high - low);
const pick = <T>(rand: () => number, list: readonly T[]): T => list[Math.floor(rand() * list.length)]!;
const round = (value: number, places: number) => Math.round(value * 10 ** places) / 10 ** places;

function makeArtists(rand: () => number): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  while (out.length < 260) {
    const roll = rand();
    const name =
      roll < 0.55 ? `${pick(rand, FIRST)} ${pick(rand, LAST)}`
      : roll < 0.7 ? `${pick(rand, FIRST)} & ${pick(rand, FIRST)}`
      : roll < 0.85 ? `${pick(rand, PROJECT_A)} ${pick(rand, PROJECT_B)}`
      : `The ${pick(rand, PROJECT_A)} ${pick(rand, PROJECT_B)}`;
    if (!seen.has(name)) {
      seen.add(name);
      out.push(name);
    }
  }
  return out;
}

function makeTitle(rand: () => number): string {
  const roll = rand();
  if (roll < 0.45) return `${pick(rand, TITLE_A)} ${pick(rand, TITLE_B)}`;
  if (roll < 0.65) return pick(rand, PHRASES);
  if (roll < 0.8) return `${pick(rand, TITLE_B)} of ${pick(rand, TITLE_B)}`;
  if (roll < 0.9) return `The ${pick(rand, TITLE_A)} ${pick(rand, TITLE_B)}`;
  return pick(rand, TITLE_B);
}

const genreOf = (rand: () => number): Genre => {
  const total = GENRES.reduce((sum, genre) => sum + genre.weight, 0);
  let roll = rand() * total;
  for (const genre of GENRES) {
    roll -= genre.weight;
    if (roll < 0) return genre;
  }
  return GENRES[0]!;
};

const safe = (text: string) => text.replace(/[<>:"/\\|?*]/g, "_");

function makeEntry(index: number, rand: () => number, artists: readonly string[], used: Set<string>): CatalogEntry {
  const beatless = index === BEATLESS;
  const genre: Genre = beatless ? { name: "Ambient", bpm: [0, 0], energy: [0.08, 0.15], minutes: [7, 8], weight: 0, sung: 0 } : genreOf(rand);
  const artist = artists[Math.floor(artists.length * rand() ** 1.7)]!;
  let title = makeTitle(rand);
  let remixer: string | undefined;
  const version = rand();
  if (version < 0.22) {
    remixer = artists[Math.floor(rand() * artists.length)]!;
    title = `${title} (${remixer.replace(/^The /, "")} Remix)`;
  } else if (version < 0.55) title = `${title} (${pick(rand, MIXES)})`;
  for (let again = 2; used.has(`${artist}|${title}`); again += 1) title = `${title.replace(/ \(\d+\)$/, "")} (${again})`;
  used.add(`${artist}|${title}`);

  const rawBpm = between(rand, genre.bpm);
  const bpm = beatless ? null : rand() < 0.82 ? Math.round(rawBpm) : round(rawBpm, 1);
  const energy = round(Math.min(1, Math.max(0, between(rand, genre.energy) + (rand() - 0.5) * 0.08)), 3);
  const lufs = round(-12.5 + energy * 6 + (rand() - 0.5) * 1.6, 1);
  const durationMs = Math.round(between(rand, genre.minutes) * 60_000);
  const mint = index >= MINT_FROM;
  const recent = index >= 24 && rand() < 0.035;
  // Recent arrivals spread over the last three weeks at any hour; only the last two days' are still waiting for analysis.
  const addedDaysAgo = index < 24 ? 40 + Math.floor(rand() * 600) : recent ? round(rand() * 21, 3) : Math.floor(rand() ** 1.3 * 1400) + 4;
  const analysed = beatless || index < 24 || (recent ? addedDaysAgo >= 2 : rand() > 0.03);
  const hasStems = analysed && !recent && (index < 24 || (index % 3 === 0 && index % 4 !== 0) || rand() < 0.08);
  const missing = MISSING.has(index);
  const roll = rand();
  const plays = analysed && !recent && roll > 0.5 ? 1 + Math.floor((-Math.log(1 - rand()) * 6) % 60) : 0;
  const ratingRoll = rand();
  const rating = (ratingRoll < 0.38 ? 0 : ratingRoll < 0.42 ? 1 : ratingRoll < 0.5 ? 2 : ratingRoll < 0.72 ? 3 : ratingRoll < 0.91 ? 4 : 5) as CatalogEntry["rating"];
  const sung = rand() < genre.sung;
  const tags: string[] = [];
  if (genre.tag && rand() < 0.6) tags.push(genre.tag);
  tags.push(sung ? "Components/Vocal" : "Components/Instrumental");
  if (rand() < 0.12) tags.push("Components/Piano");
  if (rand() < 0.08) tags.push("Components/Strings");
  if (!sung && rand() < 0.25) tags.push("Components/Acapella-friendly");
  if (energy > 0.8 && rand() < 0.5) tags.push("Components/Big drop");
  if (rand() < 0.15) tags.push("Components/Percussive");
  if (rand() < 0.55) tags.push(energy < 0.5 ? "Situation/Warm-up" : energy < 0.65 ? "Situation/Build" : energy < 0.85 ? "Situation/Peak" : "Situation/After-hours");
  if (rand() < 0.04) tags.push("Situation/Closer");
  if (rand() < 0.03) tags.push("Situation/Sunrise");
  const format = (() => {
    let at = rand();
    for (const one of FORMATS) {
      at -= one.share;
      if (at < 0) return one;
    }
    return FORMATS[0];
  })();
  const fileName = `${safe(artist)} - ${safe(title)}.${format.ext}`;
  const track_id = mint ? `mint:${(48_211 + index * 37).toString(36)}` : `${genre.name}/${fileName}`;
  const plugin_id = mint ? MINT_SOURCE : LOCAL_SOURCE;
  const tonic = Math.floor(rand() * 12);
  const keySource = rand() < 0.7 ? "neural" : "dsp";
  const lastPlayed = plays > 0 ? Math.floor(rand() * Math.min(addedDaysAgo, 300)) : null;
  return {
    index, uid: demoUid(1, index), plugin_id, track_id, hash: hashHex(`${plugin_id}/${track_id}`), title, artist,
    ...(rand() < 0.55 ? { album: rand() < 0.5 ? `${title.replace(/ \(.*\)$/, "")} EP` : `${pick(rand, TITLE_A)} ${pick(rand, TITLE_B)}` } : {}),
    genre: genre.name, label: pick(rand, LABELS), year: 2026 - Math.floor(rand() ** 2.2 * 32), ...(remixer ? { remixer } : {}),
    bpm, key: { tonic, mode: rand() < 0.65 ? "minor" : "major" }, keyConfidence: round(keySource === "dsp" ? 0.5 + rand() * 0.35 : 0.62 + rand() * 0.35, 2), keySource,
    gridTrust: beatless ? 0 : round(rand() < (genre.name === "Breaks" || genre.name === "Disco" ? 0.25 : 0.04) ? 0.3 + rand() * 0.24 : 0.6 + rand() * 0.38, 2),
    firstBeat: round(0.02 + rand() * 0.5, 3), energy, lufs, truePeak: round(-0.1 - rand() * 1.4, 1), sampleRate: format.ext === "wav" && rand() < 0.5 ? 48000 : 44100,
    durationMs, rating, colour: rand() < 0.28 ? pick(rand, COLOURS) : null, comment: pick(rand, COMMENTS), tags,
    addedDaysAgo, plays, lastPlayedDaysAgo: lastPlayed, hasStems, analysed, missing, sung,
    ...(mint ? {} : { file: { path: `/home/dj/Music/${genre.name}/${fileName}`, size_bytes: Math.round((durationMs / 1000) * format.bytesPerSecond) } }),
  };
}

let built: readonly CatalogEntry[] | null = null;

/** The demo collection, generated once: local files first, then the Mint server's tracks. */
export function demoCatalog(): readonly CatalogEntry[] {
  if (built) return built;
  const rand = seeded(20_261_217);
  const artists = makeArtists(rand);
  const used = new Set<string>();
  built = Array.from({ length: CATALOG_SIZE }, (_, index) => makeEntry(index, rand, artists, used));
  return built;
}

const byHash = new Map<string, CatalogEntry>();
/** The entry a track hash names, if it is one of the demo collection's. */
export function entryByHash(hash: string): CatalogEntry | undefined {
  if (byHash.size === 0) for (const entry of demoCatalog()) byHash.set(entry.hash, entry);
  return byHash.get(hash);
}

/** What the entry's source plugin reports (plugin-api `Track`): the tag tempo and key hints, not the analysis. */
export function sourceTrack(entry: CatalogEntry): Track {
  return {
    id: entry.track_id, title: entry.title, artist: entry.artist, ...(entry.album ? { album: entry.album } : {}), durationSec: entry.durationMs / 1000,
    ...(entry.bpm !== null ? { bpm: entry.bpm } : {}), key: camelot(entry.key),
  };
}

/** The waveform generator's input for an entry: louder masters fill more of the lane. */
export function shapeOf(entry: CatalogEntry): MockTrackShape {
  return { hash: entry.hash, seconds: entry.durationMs / 1000, bpm: entry.bpm, firstBeat: entry.firstBeat, level: Math.min(1, 0.72 + (entry.lufs + 12.5) * 0.045), sung: entry.sung };
}

/** The steady grid analysis finds: a beat every 60/bpm seconds from the first beat to the end. */
export function gridBeats(entry: CatalogEntry): number[] {
  if (entry.bpm === null) return [];
  const period = 60 / entry.bpm;
  const count = Math.floor((entry.durationMs / 1000 - entry.firstBeat) / period) + 1;
  return Array.from({ length: count }, (_, at) => round(entry.firstBeat + at * period, 4));
}

/** Sections in 16-bar blocks, matching the waveform's song (`mockSection`); the last one ends at the last beat. */
export function sectionsOf(entry: CatalogEntry, beatCount: number): Section[] {
  const count = Math.ceil(beatCount / MOCK_SECTION_BEATS);
  return Array.from({ length: count }, (_, at) => {
    const section = mockSection(at, count);
    const start = at * MOCK_SECTION_BEATS;
    const voice = entry.sung && section.stems.includes("voice");
    return {
      start_beat: start, beats: Math.min(MOCK_SECTION_BEATS, beatCount - start), kind: section.kind === "chorus" && !voice ? "drop" : section.kind,
      energy: round(Math.min(1, section.energy * (0.75 + entry.energy * 0.35)), 3), ...(entry.hasStems ? { has_voice: voice } : {}),
    };
  }).filter((section) => section.beats > 0);
}

/** `loudness::gain_db`: towards the target, a boost never pushing peaks over −1 dBTP, clamped to −24…+12. */
export function gainDb(lufs: number, truePeak: number, target = -10): number {
  let d = target - lufs;
  if (d > 0) d = Math.min(d, Math.max(0, -1 - truePeak));
  return round(Math.min(12, Math.max(-24, d)), 2);
}

/** The full `analysis-result` of an analysed entry. */
export function analysisResultOf(entry: CatalogEntry, analysedAt: string): AnalysisResult {
  const beats = gridBeats(entry);
  const neuralBeats = entry.gridTrust >= 0.55 && entry.index % 5 !== 0;
  return {
    schema_version: 1, analysis_version: 1, track_hash: entry.hash, decode_sample_rate: entry.sampleRate, duration_seconds: entry.durationMs / 1000, analysed_at: analysedAt,
    bpm: entry.bpm,
    grid: entry.bpm === null ? null : { beats, downbeat_index: 0, beats_per_bar: 4, trust: entry.gridTrust, source: neuralBeats ? "neural" : "dsp" },
    key: { tonic: entry.key.tonic, mode: entry.key.mode, confidence: entry.keyConfidence, source: entry.keySource },
    energy: entry.energy,
    sections: entry.bpm === null ? [] : sectionsOf(entry, beats.length),
    loudness: { integrated_lufs: entry.lufs, true_peak_db: entry.truePeak, target_lufs: -10, gain_db: gainDb(entry.lufs, entry.truePeak) },
    models: { beats: neuralBeats ? BEATS_MODEL : null, key: entry.keySource === "neural" ? KEY_MODEL : null },
    ...(entry.hasStems ? { voice_model_id: STEM_MODEL } : {}),
  };
}

/** The share of beats in `[from, to)` that are sung, from the sections (no sections, or no voice measured: 0.6, as automix assumes). */
export function sungShare(sections: readonly Section[], from: number, to: number): number {
  if (!sections.some((section) => section.has_voice !== undefined)) return 0.6;
  let sung = 0;
  let all = 0;
  for (const section of sections) {
    const low = Math.max(from, section.start_beat);
    const high = Math.min(to, section.start_beat + section.beats);
    if (high <= low) continue;
    all += high - low;
    if (section.has_voice) sung += high - low;
  }
  return all === 0 ? 0 : sung / all;
}

export const daysAgo = (now: number, days: number) => new Date(now - days * DAY).toISOString();
