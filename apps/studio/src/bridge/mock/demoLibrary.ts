// The prepared state of the demo library: tracks from the shared catalog, tags, crates and smart crates, cues, grids, edit lists,
// clips, pad presets, sets and past sessions. All fictional and generated; the mock library loads it when asked for a demo.
import type { StemName } from "../engine";
import type { AutomixArrangement } from "../host";
import {
  camelot, type CrateNode, type EditList, type HistorySession, type LibraryClip, type LibraryGrid, type LibrarySet, type LibraryTrack, type PadPreset,
  type RuleGroup, type StoredCue, type TagCatalog, type TrackColour, type Uid,
} from "../library";
import { mockSection } from "../mockWaveform";
import { DEMO_TAGS, LOCAL_SOURCE, STEM_MODEL, daysAgo, demoCatalog, demoUid, gridBeats, seeded, type CatalogEntry } from "./catalog";

export interface DemoLibraryData {
  readonly tracks: readonly LibraryTrack[];
  readonly tags: TagCatalog;
  readonly nodes: readonly CrateNode[];
  readonly entries: ReadonlyMap<Uid, readonly Uid[]>;
  readonly cues: ReadonlyMap<Uid, readonly StoredCue[]>;
  readonly grids: readonly LibraryGrid[];
  readonly edits: readonly EditList[];
  readonly clips: readonly LibraryClip[];
  readonly presets: readonly PadPreset[];
  readonly sets: readonly LibrarySet[];
  readonly sessions: readonly HistorySession[];
}

/** Uid kinds for `demoUid`, so records of different kinds never share an id. */
const KIND = { tagCategory: 2, tag: 3, crate: 4, cue: 5, edit: 6, clip: 7, preset: 8, set: 9, session: 10, play: 11 } as const;
const HOUR = 3_600_000;
const CUE_COLOURS = { intro: "#3ddc97", build: "#f5c542", drop: "#ff5a5f", break: "#5b8def", loop: "#c77dff", outro: "#9aa5ad" } as const;

export function tagCatalog(): { catalog: TagCatalog; byName: ReadonlyMap<string, Uid> } {
  const byName = new Map<string, Uid>();
  const categories = DEMO_TAGS.map((category, at) => ({
    uid: demoUid(KIND.tagCategory, at), name: category.name, position: at,
    tags: category.tags.map((name, position) => {
      const uid = demoUid(KIND.tag, at * 100 + position);
      byName.set(`${category.name}/${name}`, uid);
      return { uid, name, position, count: 0 };
    }),
  }));
  return { catalog: { categories }, byName };
}

const msAt = (entry: CatalogEntry, beat: number) => Math.round((entry.firstBeat + (beat * 60) / (entry.bpm ?? 120)) * 1000);

function libraryTrack(entry: CatalogEntry, now: number, tags: ReadonlyMap<string, Uid>): LibraryTrack {
  const added = daysAgo(now, entry.addedDaysAgo);
  const known = entry.analysed || entry.hasStems;
  return {
    uid: entry.uid, identity: known ? "content" : "provisional", content_hash: known ? entry.hash : null,
    locations: [{
      plugin_id: entry.plugin_id, track_id: entry.track_id, status: entry.missing ? "missing" : "ok", primary: true, seen_at: daysAgo(now, entry.missing ? 9 : 0),
      ...(entry.file ? { file: entry.file, change_token: `${entry.file.size_bytes.toString(36)}-${(entry.index * 7919).toString(36)}` } : {}),
    }],
    meta: {
      title: entry.title, artist: entry.artist, ...(entry.album ? { album: entry.album } : {}), genre: entry.genre, year: entry.year, label: entry.label,
      duration_ms: entry.durationMs, bpm: entry.analysed ? entry.bpm : null, key: entry.analysed ? entry.key : null,
      ...(entry.bpm !== null ? { bpm_hint: Math.round(entry.bpm) } : {}), ...(entry.index % 5 < 3 ? { key_hint: camelot(entry.key) } : {}),
      ...(entry.remixer ? { extra: { remixer: entry.remixer } } : {}),
    },
    overrides: [],
    analysis: entry.analysed
      ? {
          bpm: entry.bpm, key: entry.key, key_confidence: entry.key ? entry.keyConfidence : null, energy: entry.energy, loudness_lufs: entry.lufs, grid_trust: entry.bpm === null ? null : entry.gridTrust,
          beats_per_bar: entry.bpm === null ? null : 4, downbeat_index: entry.bpm === null ? null : 0, analyzed_at: new Date(Date.parse(added) + HOUR).toISOString(), analysis_version: 1,
        }
      : null,
    user: { rating: entry.rating, colour: entry.colour, comment: entry.comment, tags: entry.tags.map((name) => tags.get(name)!).filter(Boolean) },
    stats: { play_count: entry.plays, last_played_at: entry.lastPlayedDaysAgo === null ? null : daysAgo(now, entry.lastPlayedDaysAgo) },
    flags: { has_stems: entry.hasStems, has_cues: false, has_edits: false, grid_locked: false, missing: entry.missing },
    added_at: added, updated_at: added,
  };
}

/** Hot cues at the song's phrase changes, a cue point on the first beat, a 16-beat intro loop and an outro memory cue. */
function cuesFor(entry: CatalogEntry, serial: () => number): StoredCue[] {
  if (entry.bpm === null) return [{ uid: demoUid(KIND.cue, serial()), kind: "cue", name: "", colour: null, position_ms: 4000, position_beats: null, loop: null, active_loop: false }];
  const beats = gridBeats(entry).length;
  const sections = Math.ceil(beats / 64);
  const cue = (kind: StoredCue["kind"], beat: number, name: string, colour: string | null, index?: number, loopBeats?: number): StoredCue => ({
    uid: demoUid(KIND.cue, serial()), kind, ...(index !== undefined ? { index } : {}), name, colour, position_ms: msAt(entry, beat), position_beats: beat,
    loop: loopBeats ? { length_ms: msAt(entry, beat + loopBeats) - msAt(entry, beat), length_beats: loopBeats } : null, active_loop: false,
  });
  const out = [cue("cue", 0, "", null), cue("hot", 0, "Intro", CUE_COLOURS.intro, 1)];
  const names: Record<string, [string, string]> = { build: ["Build", CUE_COLOURS.build], chorus: [entry.sung ? "Vocal" : "Drop", CUE_COLOURS.drop], break: ["Break", CUE_COLOURS.break] };
  let index = 2;
  for (let at = 1; at < sections - 1 && index <= 6; at += 1) {
    const named = names[mockSection(at, sections).kind];
    if (named) out.push(cue("hot", at * 64, named[0], named[1], index++));
  }
  out.push(cue("loop", 0, "Intro loop", CUE_COLOURS.loop, 1, 16));
  if (sections >= 3) out.push(cue("memory", (sections - 1) * 64, "Outro", CUE_COLOURS.outro));
  return out;
}

const bars = (beats: number) => Math.floor(beats / 4) * 4;

function editsFor(entry: CatalogEntry, track: Uid, at: string, serial: () => number): EditList[] {
  const length = bars(gridBeats(entry).length);
  if (length < 320) return [];
  const make = (name: string, position: number, regions: { source_beat: number; beats: number }[]): EditList => ({
    uid: demoUid(KIND.edit, serial()), track, name, position, beats_per_bar: 4, regions, created_at: at, updated_at: at,
  });
  return [
    make("Radio edit", 0, [{ source_beat: 64, beats: 128 }, { source_beat: length - 64, beats: 64 }]),
    make("Extended intro", 1, [{ source_beat: 0, beats: 64 }, { source_beat: 0, beats: 64 }, { source_beat: 64, beats: length - 64 }]),
  ];
}

interface ClipSpec {
  readonly name: string;
  readonly bpm: number;
  readonly beats: number;
  readonly colour: TrackColour | null;
  readonly stems?: readonly StemName[];
}
const DRUM_LOOPS: readonly ClipSpec[] = [
  { name: "Four-floor kick 124", bpm: 124, beats: 4, colour: "orange", stems: ["drums"] },
  { name: "Rolling hats 124", bpm: 124, beats: 8, colour: "orange", stems: ["drums"] },
  { name: "Shuffle groove 122", bpm: 122, beats: 8, colour: "orange" },
  { name: "Clap & ride 126", bpm: 126, beats: 16, colour: "orange" },
  { name: "Broken beat 130", bpm: 130, beats: 8, colour: "red" },
  { name: "Conga loop 120", bpm: 120, beats: 8, colour: "red" },
  { name: "Tom fill", bpm: 124, beats: 4, colour: "red" },
  { name: "Snare roll 1 bar", bpm: 124, beats: 4, colour: "red" },
];
const VOCALS: readonly ClipSpec[] = [
  { name: "Vocal chop \u2013 hey", bpm: 124, beats: 1, colour: "pink", stems: ["voice"] },
  { name: "Vocal chop \u2013 yeah", bpm: 124, beats: 1, colour: "pink" },
  { name: "Vocal stab \u2013 ah", bpm: 124, beats: 0.5, colour: "pink" },
  { name: "Vocal phrase \u2013 come on", bpm: 124, beats: 4, colour: "purple" },
  { name: "Vocal hook \u2013 feel it", bpm: 124, beats: 8, colour: "purple" },
  { name: "Choir pad", bpm: 124, beats: 16, colour: "purple" },
];
const FX: readonly ClipSpec[] = [
  { name: "Riser 8 bars", bpm: 124, beats: 32, colour: "aqua" },
  { name: "White noise sweep", bpm: 124, beats: 16, colour: "aqua" },
  { name: "Reverse cymbal", bpm: 124, beats: 4, colour: "aqua" },
  { name: "Downlifter", bpm: 124, beats: 8, colour: "blue" },
  { name: "Impact", bpm: 124, beats: 2, colour: "blue" },
  { name: "Sub drop", bpm: 124, beats: 2, colour: "blue" },
  { name: "Siren", bpm: 124, beats: 8, colour: "yellow" },
  { name: "Laser zap", bpm: 124, beats: 1, colour: "yellow" },
];

function clipsFor(at: string, sources: readonly CatalogEntry[]): { clips: LibraryClip[]; groups: LibraryClip[][] } {
  let serial = 0;
  const groups = [DRUM_LOOPS, VOCALS, FX].map((specs) => specs.map((spec): LibraryClip => {
    const uid = demoUid(KIND.clip, serial++);
    const source = spec.stems ? sources[serial % sources.length] : undefined;
    const sampleRate = 48000;
    return {
      uid, name: spec.name, colour: spec.colour, file: `${uid}.${source ? "wav" : "flac"}`, format: source ? "wav" : "flac", sample_rate: sampleRate, channels: 2,
      frames: Math.round(((spec.beats * 60) / spec.bpm) * sampleRate), bpm: spec.bpm, beats: spec.beats, start_ms: 0, beats_per_bar: 4,
      key: source?.key ?? null, origin: source ? "captured" : "imported", gain_db: spec.stems ? 0 : -3, created_at: at,
      ...(source ? { source: { track: source.uid, content_hash: source.hash, stems: spec.stems!, source_regions: [{ source_beat: 128, beats: Math.max(1, Math.ceil(spec.beats)) }] } } : {}),
      ...(source ? {} : { imported_name: `${spec.name.toLowerCase().replace(/[^a-z0-9]+/g, "-")}.flac` }),
    };
  }));
  return { clips: groups.flat(), groups };
}

function presetsFor(groups: readonly LibraryClip[][], at: string): PadPreset[] {
  const [drums, vocals, fx] = groups as [LibraryClip[], LibraryClip[], LibraryClip[]];
  return [
    {
      uid: demoUid(KIND.preset, 0), name: "Drum loops & vocal chops", quantize: "bar", created_at: at, updated_at: at,
      pads: [
        ...drums.map((clip, at2) => ({ row: 1, column: at2 + 1, clip: clip.uid, launch_mode: "loop" as const })),
        ...vocals.map((clip, at2) => ({ row: 2, column: at2 + 1, clip: clip.uid, launch_mode: clip.beats <= 1 ? ("retrigger" as const) : ("gate" as const), quantize: "beat" as const })),
      ],
    },
    {
      uid: demoUid(KIND.preset, 1), name: "FX one-shots", quantize: "beat", created_at: at, updated_at: at,
      pads: fx.map((clip, at2) => ({ row: 1 + Math.floor(at2 / 4), column: 1 + (at2 % 4), clip: clip.uid, launch_mode: "oneshot" as const, ...(at2 === 0 ? { quantize: "4bars" as const } : {}) })),
    },
  ];
}

/** An automix arrangement of `songs` laid end to end with 32-beat blends, in the `automix-arrangement` shape. */
export function demoArrangement(id: string, songs: readonly CatalogEntry[], kinds: readonly ("swap" | "fade" | "drop" | "tease")[]): AutomixArrangement {
  const master = songs[0]?.bpm ?? 124;
  let at = 0;
  const placed = songs.map((entry, index) => {
    const beats = Math.min(bars(gridBeats(entry).length) - 64, 256);
    const song = {
      id: `s${index + 1}`, track: { plugin_id: entry.plugin_id, track_id: entry.track_id }, track_hash: entry.hash, model_id: STEM_MODEL, at_beat: at, start_beat: 32, beats,
      counting: 1, shift_semitones: 0, locked: index === 0, origin: (index === 0 ? "user" : "auto") as "auto" | "user",
    };
    at += beats - 32;
    return song;
  });
  const total = at + 32;
  const stems: readonly StemName[] = ["voice", "drums", "bass", "rest"];
  const lanes = placed.flatMap((song) => stems.map((stem) => ({ id: `${song.id}-${stem}`, song: song.id, stem })));
  const parts = placed.flatMap((song, index) => stems.map((stem, at2) => ({
    id: `p${index * 4 + at2 + 1}`, lane: `${song.id}-${stem}`, at_beat: song.at_beat, beats: song.beats, gain: 1, rise: index === 0 ? 0 : 16, fall: index === placed.length - 1 ? 0 : 16,
    muted: false, locked: false, origin: "auto" as const,
  })));
  return {
    schema_version: 1, id, revision: 1, seed: 7, options: { vibe: "build", bold: "club", stay: "medium", size: songs.length, lead: true, max_decks: 2 }, beats_per_bar: 4,
    tempo: [{ beat: 0, bpm: master }], total_beats: total, songs: placed, lanes, parts,
    transitions: placed.slice(1).map((song, index) => ({
      id: `t${index + 1}`, kind: kinds[index % kinds.length]!, from_song: placed[index]!.id, to_song: song.id, at_beat: song.at_beat, beats: 32, locked: false, origin: "auto" as const,
    })),
    scenes: placed.map((song, index) => ({ at_beat: song.at_beat, title: `${songs[index]!.artist} \u2013 ${songs[index]!.title}`.slice(0, 120), song: song.id })),
    excluded: [], diagnostics: [],
  };
}

const SESSION_NAMES = [
  "Glasshouse Friday", "Rooftop sunset", "Home practice", "Warehouse 3am", "Radio show #41", "Birthday garden party", "Glasshouse Friday", "Home practice",
];

function sessionsFor(entries: readonly CatalogEntry[], now: number, rand: () => number): HistorySession[] {
  const played = entries.filter((entry) => entry.plays > 0 && !entry.missing && entry.plugin_id === LOCAL_SOURCE && entry.bpm !== null);
  let serial = 0;
  return SESSION_NAMES.map((name, at) => {
    const start = new Date(now - (at * 9 + 3) * 86_400_000);
    start.setHours(name.startsWith("Home") ? 18 : 22, 0, 0, 0);
    const pool = played.filter(() => rand() < 0.04).sort((a, b) => (a.bpm ?? 0) - (b.bpm ?? 0)).slice(0, 18 + Math.floor(rand() * 10));
    let clock = start.getTime();
    const plays = pool.map((entry, index) => {
      const skipped = rand() < 0.08;
      const played_ms = skipped ? Math.round(5_000 + rand() * 20_000) : Math.round(entry.durationMs * (0.55 + rand() * 0.35));
      const play = { uid: demoUid(KIND.play, serial++), track: entry.uid, deck: (index % 2 === 0 ? 1 : 2) as 1 | 2, started_at: new Date(clock).toISOString(), played_ms, counted: !skipped };
      clock += skipped ? played_ms : played_ms - 45_000;
      return play;
    });
    return { uid: demoUid(KIND.session, at), name, started_at: start.toISOString(), ended_at: new Date(clock + 60_000).toISOString(), plays };
  });
}

const rule = (group: RuleGroup) => group;

/** Builds the whole demo library at `now`. */
/**
 * A first run's music folder: the catalog's Local files songs as a scan of a newly chosen folder finds them, added now, with nothing
 * analysed, split, rated, tagged or played yet.
 */
export function freshLocalTracks(now: number): LibraryTrack[] {
  const at = new Date(now).toISOString();
  return demoCatalog().filter((entry) => entry.plugin_id === LOCAL_SOURCE && !entry.missing).map((entry) => {
    const track = libraryTrack(entry, now, new Map());
    return {
      ...track, identity: "provisional", content_hash: null, meta: { ...track.meta, bpm: null, key: null }, analysis: null,
      user: { rating: 0, colour: null, comment: "", tags: [] }, stats: { play_count: 0, last_played_at: null },
      flags: { has_stems: false, has_cues: false, has_edits: false, grid_locked: false, missing: false }, added_at: at, updated_at: at,
    };
  });
}

export function demoLibraryData(now: number): DemoLibraryData {
  const catalog = demoCatalog();
  const rand = seeded(7_331);
  const { catalog: tags, byName } = tagCatalog();
  const tracks = catalog.map((entry) => libraryTrack(entry, now, byName));
  const at = daysAgo(now, 30);
  let cueSerial = 0;
  let editSerial = 0;
  let crateSerial = 0;
  const local = catalog.filter((entry) => entry.plugin_id === LOCAL_SOURCE && !entry.missing && entry.analysed && entry.bpm !== null);
  const choose = (filter: (entry: CatalogEntry) => boolean, count: number) => local.filter(filter).slice(0, count);

  const nodes: CrateNode[] = [];
  const entries = new Map<Uid, Uid[]>();
  const node = (parent: Uid | null, kind: CrateNode["kind"], name: string, members: readonly CatalogEntry[] = [], smart?: CrateNode["smart"]): Uid => {
    const uid = demoUid(KIND.crate, crateSerial++);
    nodes.push({ uid, parent, kind, name, position: nodes.filter((one) => one.parent === parent).length, count: 0, ...(smart ? { smart } : {}) });
    if (kind === "crate") entries.set(uid, members.map((entry) => entry.uid));
    return uid;
  };
  const isHouse = (entry: CatalogEntry) => /House/.test(entry.genre);
  const gigs = node(null, "folder", "Gigs");
  const friday = choose((entry) => entry.index < 24 || (isHouse(entry) && entry.bpm! >= 120 && entry.bpm! <= 126 && entry.rating >= 3), 36);
  const rooftop = choose((entry) => ["Deep House", "Melodic Techno", "Nu Disco", "Afro House"].includes(entry.genre) && entry.energy < 0.72, 28);
  const warehouse = choose((entry) => entry.genre === "Techno" && entry.bpm! >= 128, 42);
  node(gigs, "crate", "Glasshouse Friday", friday);
  node(gigs, "crate", "Rooftop sunset", rooftop);
  node(gigs, "crate", "Warehouse peak", warehouse);
  const prep = node(null, "folder", "Prep");
  node(prep, "crate", "To tag", choose((entry) => entry.tags.length <= 1, 25));
  const withEdits = choose((entry) => entry.hasStems && gridBeats(entry).length >= 360, 6);
  node(prep, "crate", "Edits in progress", withEdits);
  node(prep, "smart", "Not analysed yet", [], { rules: rule({ match: "all", rules: [{ field: "analyzed", op: "is", value: false }] }) });
  node(prep, "smart", "Missing files", [], { rules: rule({ match: "all", rules: [{ field: "missing", op: "is", value: true }] }) });
  const smart = node(null, "folder", "Smart crates");
  node(smart, "smart", "Five stars", [], { rules: rule({ match: "all", rules: [{ field: "rating", op: "eq", value: 5 }] }) });
  node(smart, "smart", "Added this month", [], { rules: rule({ match: "all", rules: [{ field: "date_added", op: "in_last_days", value: 30 }] }) });
  node(smart, "smart", "Peak-time techno", [], {
    rules: rule({ match: "all", rules: [{ field: "genre", op: "contains", value: "techno" }, { field: "energy", op: "gte", value: 0.75 }, { field: "bpm", op: "between", value: [128, 140] }] }),
  });
  node(smart, "smart", "Vocal house 120\u2013126", [], {
    rules: rule({ match: "all", rules: [{ field: "tag", op: "has_any", value: [byName.get("Components/Vocal")!] }, { field: "genre", op: "contains", value: "house" }, { field: "bpm", op: "between", value: [120, 126] }] }),
  });
  node(smart, "smart", "Stems ready", [], { rules: rule({ match: "all", rules: [{ field: "has_stems", op: "is", value: true }] }) });
  node(smart, "smart", "Never played", [], {
    rules: rule({ match: "all", rules: [{ field: "play_count", op: "eq", value: 0 }, { field: "analyzed", op: "is", value: true }] }),
    limit: { count: 200, sort: [{ field: "date_added", dir: "desc" }] },
  });
  node(smart, "smart", "Warm-up or sunrise, slow", [], {
    rules: rule({ match: "all", rules: [
      { match: "any", rules: [{ field: "tag", op: "has_any", value: [byName.get("Situation/Warm-up")!, byName.get("Situation/Sunrise")!] }, { field: "energy", op: "lt", value: 0.45 }] },
      { field: "bpm", op: "near", value: { bpm: 118, pct: 6, half_double: true } },
    ] }),
  });
  node(null, "crate", "Favourites", choose((entry) => entry.rating >= 4 && entry.plays > 2, 60));
  node(null, "crate", "Ideas");

  const cues = new Map<Uid, StoredCue[]>();
  const cued = new Set([...friday, ...rooftop, ...warehouse.slice(0, 20), ...local.slice(0, 24)].map((entry) => entry.index));
  cued.add(733);
  for (const entry of catalog) if (cued.has(entry.index)) cues.set(entry.uid, cuesFor(entry, () => cueSerial++));

  const grids: LibraryGrid[] = [];
  for (const entry of local.filter((one) => one.gridTrust < 0.55).slice(0, 12)) {
    const beats = gridBeats(entry);
    grids.push({ track: entry.uid, beats_per_bar: 4, locked: true, origin: "user", updated_at: at, beats, bpm: entry.bpm!, downbeat_index: 0 });
  }
  for (const entry of friday.slice(4, 7)) {
    grids.push({ track: entry.uid, beats_per_bar: 4, locked: false, origin: "rekordbox", updated_at: at, markers: [{ position_ms: msAt(entry, 0), bpm: entry.bpm!, beat_in_bar: 1 }] });
  }

  const edits = withEdits.flatMap((entry) => editsFor(entry, entry.uid, at, () => editSerial++));
  const { clips, groups } = clipsFor(at, local.filter((entry) => entry.hasStems));
  const presets = presetsFor(groups, at);
  const stemmed = (list: readonly CatalogEntry[]) => list.filter((entry) => entry.hasStems).slice(0, 5);
  const sets: LibrarySet[] = [
    { uid: demoUid(KIND.set, 0), name: "Glasshouse Friday \u2013 opener", arrangement: demoArrangement("glasshouse-opener", stemmed(friday), ["swap", "fade", "drop"]), created_at: at, updated_at: daysAgo(now, 4) },
    { uid: demoUid(KIND.set, 1), name: "Rooftop sunset draft", arrangement: demoArrangement("rooftop-draft", stemmed(rooftop), ["fade", "tease"]), created_at: at, updated_at: daysAgo(now, 11) },
  ];
  const sessions = sessionsFor(catalog, now, rand);

  const flagged = new Map(tracks.map((track) => [track.uid, track]));
  const flag = (uid: Uid, flags: Partial<LibraryTrack["flags"]>) => {
    const track = flagged.get(uid);
    if (track) flagged.set(uid, { ...track, flags: { ...track.flags, ...flags } });
  };
  for (const uid of cues.keys()) flag(uid, { has_cues: true });
  for (const grid of grids) flag(grid.track, { grid_locked: grid.locked });
  for (const edit of edits) flag(edit.track, { has_edits: true });
  return { tracks: [...flagged.values()], tags, nodes, entries, cues, grids, edits, clips, presets, sets, sessions };
}
