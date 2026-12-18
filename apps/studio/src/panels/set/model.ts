// The set timeline's view of an automix arrangement (docs/automix.md, schemas/automix-arrangement.schema.json) and the hand edits the
// panel makes to it. Every edit answers a new revision; touched items become `origin: "user"` and `locked: true` (Manual edits and locks).
import type { StemName, TrackRef } from "../../bridge/engine";
import { AutomixError, type AutomixArrangement, type AutomixDiagnostic, type AutomixOptions, type AutomixSong } from "../../bridge/host";
import type { TransitionKind } from "../../bridge/suggest";

export type Origin = "auto" | "user";
export type SetOptions = AutomixOptions & { size?: number; load_lead_ms?: number };
export type Song = AutomixSong;
export type Lane = { id: string; song: string; stem: StemName };
export type Part = { id: string; lane: string; at_beat: number; beats: number; gain: number; rise: number; fall: number; muted: boolean; locked: boolean; origin: Origin };
export type Transition = { id: string; kind: TransitionKind; from_song: string; to_song: string; at_beat: number; beats: number; locked: boolean; origin: Origin };
export type Scene = { at_beat: number; title: string; song: string };
export type TempoPoint = { beat: number; bpm: number; ramp_beats?: number };
export type Diagnostic = AutomixDiagnostic & { track?: TrackRef };

/** `automix-arrangement`, every field typed. A type alias, so it is also an `AutomixArrangement`. */
export type Arrangement = {
  schema_version: 1;
  id: string;
  revision: number;
  parent_revision?: number;
  seed: number;
  options: SetOptions;
  beats_per_bar: number;
  tempo: TempoPoint[];
  total_beats: number;
  songs: Song[];
  lanes: Lane[];
  parts: Part[];
  transitions: Transition[];
  scenes: Scene[];
  excluded: TrackRef[];
  diagnostics: Diagnostic[];
  preview?: true;
};

export const TRANSITION_KINDS: readonly TransitionKind[] = ["swap", "tease", "drop", "fade", "cut"];

export const KIND_LABEL: Readonly<Record<TransitionKind, string>> = { swap: "Swap", tease: "Tease", drop: "Drop", fade: "Fade", cut: "Cut" };

const ARRAYS = ["tempo", "songs", "lanes", "parts", "transitions", "scenes", "excluded", "diagnostics"] as const;

/** Reads what the planner answered; an answer missing a part of the contract is refused as `invalid_arrangement`. */
export function readArrangement(value: AutomixArrangement): Arrangement {
  const missing = ARRAYS.find((key) => !Array.isArray(value[key]));
  if (missing || typeof value.beats_per_bar !== "number" || typeof value.seed !== "number" || typeof value.options !== "object") {
    throw new AutomixError("invalid_arrangement", `The planner answered an arrangement without ${missing ?? "its options"}.`, []);
  }
  return value as unknown as Arrangement;
}

export const songEnd = (song: Song): number => song.at_beat + song.beats;
export const partEnd = (part: Part): number => part.at_beat + part.beats;

export const songById = (arrangement: Arrangement, id: string): Song | undefined => arrangement.songs.find((song) => song.id === id);

/** Songs in the order they start. */
export const songsInOrder = (arrangement: Arrangement): Song[] => [...arrangement.songs].sort((a, b) => a.at_beat - b.at_beat || a.id.localeCompare(b.id));

export const lanesOf = (arrangement: Arrangement, song: string): Lane[] => arrangement.lanes.filter((lane) => lane.song === song);

/** A song's lane for a stem, if the arrangement has one. */
export const laneOf = (arrangement: Arrangement, song: string, stem: StemName): Lane | undefined =>
  arrangement.lanes.find((lane) => lane.song === song && lane.stem === stem);

export const partsOf = (arrangement: Arrangement, lane: string): Part[] => arrangement.parts.filter((part) => part.lane === lane);

const touch = <T extends { locked: boolean; origin: Origin }>(item: T): T => ({ ...item, locked: true, origin: "user" });

const lastEnd = (songs: readonly Song[]): number => songs.reduce((end, song) => Math.max(end, songEnd(song)), 0);

/** Whole bars, rounded to the nearest. */
export const snapToBars = (beats: number, beatsPerBar: number): number => Math.round(beats / beatsPerBar) * beatsPerBar;

/** The next revision of `arrangement`: numbered `revision`, made from it, with diagnostics about items that are gone dropped. */
function revise(arrangement: Arrangement, revision: number, change: Partial<Arrangement>): Arrangement {
  const next: Arrangement = { ...arrangement, ...change, revision, parent_revision: arrangement.revision };
  const ids = new Set<string>([...next.songs.map((one) => one.id), ...next.parts.map((one) => one.id), ...next.transitions.map((one) => one.id)]);
  const tracks = new Set(next.songs.map((song) => song.track.track_id));
  return { ...next, diagnostics: next.diagnostics.filter((one) => one.ref === undefined || ids.has(one.ref) || tracks.has(one.ref)), total_beats: Math.max(lastEnd(next.songs), 1) };
}

/** Parts of a song clipped to its span; a part left with nothing is dropped, rise and fall fit what is left. */
function clipParts(arrangement: Arrangement, song: Song, parts: readonly Part[]): Part[] {
  const lanes = new Set(lanesOf(arrangement, song.id).map((lane) => lane.id));
  return parts.flatMap((part) => {
    if (!lanes.has(part.lane)) return [part];
    const start = Math.max(part.at_beat, song.at_beat);
    const end = Math.min(partEnd(part), songEnd(song));
    if (end <= start) return [];
    if (start === part.at_beat && end === partEnd(part)) return [part];
    const beats = end - start;
    return [{ ...part, at_beat: start, beats, rise: Math.min(part.rise, beats), fall: Math.min(part.fall, beats) }];
  });
}

/** Moves a song (its parts, scenes and incoming transition with it) by whole bars; it cannot start before beat 0. */
export function moveSong(arrangement: Arrangement, id: string, beats: number, revision: number): Arrangement {
  const song = songById(arrangement, id);
  if (!song) return arrangement;
  const delta = Math.max(-song.at_beat, snapToBars(beats, arrangement.beats_per_bar));
  if (delta === 0) return arrangement;
  const lanes = new Set(lanesOf(arrangement, id).map((lane) => lane.id));
  return revise(arrangement, revision, {
    songs: arrangement.songs.map((one) => (one.id === id ? touch({ ...one, at_beat: one.at_beat + delta }) : one)),
    parts: arrangement.parts.map((part) => (lanes.has(part.lane) ? { ...part, at_beat: part.at_beat + delta } : part)),
    scenes: arrangement.scenes.map((scene) => (scene.song === id ? { ...scene, at_beat: scene.at_beat + delta } : scene)),
    transitions: arrangement.transitions.map((one) => (one.to_song === id ? { ...one, at_beat: Math.max(0, one.at_beat + delta) } : one)),
  });
}

/**
 * Trims a song by whole bars at its start or end; at least one bar stays. Trimming the start moves where it enters and the track beat it
 * enters at together, so the music under the rest of the song does not move. `trackBeats` (the track's length in its own beats) keeps
 * the end inside the track.
 */
export function trimSong(arrangement: Arrangement, id: string, edge: "start" | "end", beats: number, revision: number, trackBeats?: number): Arrangement {
  const song = songById(arrangement, id);
  if (!song) return arrangement;
  const bar = arrangement.beats_per_bar;
  let delta = snapToBars(beats, bar);
  let changed: Song;
  if (edge === "end") {
    if (trackBeats !== undefined) delta = Math.min(delta, Math.floor(((trackBeats - song.start_beat) / song.counting - song.beats) / bar) * bar);
    delta = Math.max(delta, bar - song.beats);
    changed = { ...song, beats: song.beats + delta };
  } else {
    delta = Math.min(delta, song.beats - bar);
    delta = Math.max(delta, -song.at_beat, -Math.floor(song.start_beat / song.counting / bar) * bar);
    changed = { ...song, at_beat: song.at_beat + delta, start_beat: song.start_beat + delta * song.counting, beats: song.beats - delta };
  }
  if (delta === 0) return arrangement;
  changed = touch(changed);
  return revise(arrangement, revision, {
    songs: arrangement.songs.map((one) => (one.id === id ? changed : one)),
    parts: clipParts(arrangement, changed, arrangement.parts),
    scenes: arrangement.scenes.map((scene) => (scene.song === id ? { ...scene, at_beat: Math.max(scene.at_beat, changed.at_beat) } : scene)),
  });
}

/** Deletes a song: its lanes, parts, scenes and transitions go, and its track joins `excluded` so a re-run never brings it back. */
export function deleteSong(arrangement: Arrangement, id: string, revision: number): Arrangement {
  const song = songById(arrangement, id);
  if (!song) return arrangement;
  const lanes = new Set(lanesOf(arrangement, id).map((lane) => lane.id));
  const excluded = arrangement.excluded.some((ref) => ref.plugin_id === song.track.plugin_id && ref.track_id === song.track.track_id)
    ? arrangement.excluded : [...arrangement.excluded, { ...song.track }];
  return revise(arrangement, revision, {
    songs: arrangement.songs.filter((one) => one.id !== id),
    lanes: arrangement.lanes.filter((lane) => lane.song !== id),
    parts: arrangement.parts.filter((part) => !lanes.has(part.lane)),
    scenes: arrangement.scenes.filter((scene) => scene.song !== id),
    transitions: arrangement.transitions.filter((one) => one.from_song !== id && one.to_song !== id),
    excluded,
  });
}

/** Locks or unlocks a song. Unlocking a song also unlocks the transitions it pins (a locked transition needs both songs locked). */
export function toggleSongLock(arrangement: Arrangement, id: string, revision: number): Arrangement {
  const song = songById(arrangement, id);
  if (!song) return arrangement;
  const locked = !song.locked;
  return revise(arrangement, revision, {
    songs: arrangement.songs.map((one) => (one.id === id ? { ...one, locked, origin: "user" } : one)),
    transitions: locked ? arrangement.transitions
      : arrangement.transitions.map((one) => (one.locked && (one.from_song === id || one.to_song === id) ? { ...one, locked: false } : one)),
  });
}

/** Locks or unlocks a transition; locking it pins (locks) both of its songs. */
export function toggleTransitionLock(arrangement: Arrangement, id: string, revision: number): Arrangement {
  const transition = arrangement.transitions.find((one) => one.id === id);
  if (!transition) return arrangement;
  const locked = !transition.locked;
  const pinned = new Set([transition.from_song, transition.to_song]);
  return revise(arrangement, revision, {
    transitions: arrangement.transitions.map((one) => (one.id === id ? { ...one, locked, origin: "user" } : one)),
    songs: locked ? arrangement.songs.map((song) => (pinned.has(song.id) && !song.locked ? touch(song) : song)) : arrangement.songs,
  });
}

/** Changes a transition's kind; the transition and its two songs become locked, so the next re-run plans around it. */
export function setTransitionKind(arrangement: Arrangement, id: string, kind: TransitionKind, revision: number): Arrangement {
  const transition = arrangement.transitions.find((one) => one.id === id);
  if (!transition || transition.kind === kind) return arrangement;
  const pinned = new Set([transition.from_song, transition.to_song]);
  return revise(arrangement, revision, {
    transitions: arrangement.transitions.map((one) => (one.id === id ? touch({ ...one, kind }) : one)),
    songs: arrangement.songs.map((song) => (pinned.has(song.id) && !song.locked ? touch(song) : song)),
  });
}

/** Mutes or unmutes a part; it and its song become locked. */
export function togglePartMute(arrangement: Arrangement, id: string, revision: number): Arrangement {
  const part = arrangement.parts.find((one) => one.id === id);
  const lane = part && arrangement.lanes.find((one) => one.id === part.lane);
  if (!part || !lane) return arrangement;
  return revise(arrangement, revision, {
    parts: arrangement.parts.map((one) => (one.id === id ? touch({ ...one, muted: !one.muted }) : one)),
    songs: arrangement.songs.map((song) => (song.id === lane.song && !song.locked ? touch(song) : song)),
  });
}

/** Whether anything in the arrangement came from a hand edit. */
export const hasUserEdits = (arrangement: Arrangement): boolean =>
  [...arrangement.songs, ...arrangement.parts, ...arrangement.transitions].some((item) => item.origin === "user") || arrangement.excluded.length > 0;

/** The gain shape of a part as `[mix beat, gain]` corners (rise and fall shortened to fit when they overlap). */
export function envelope(part: Part): readonly (readonly [number, number])[] {
  const end = partEnd(part);
  const scale = part.rise + part.fall > part.beats ? part.beats / (part.rise + part.fall) : 1;
  return [[part.at_beat, 0], [part.at_beat + part.rise * scale, part.gain], [end - part.fall * scale, part.gain], [end, 0]];
}

/**
 * The tempo at a mix beat. A ramp glides linearly in time (docs/automix.md); drawn over beats it is close to linear for the few percent a
 * set changes, which is what the line shows.
 */
export function tempoAt(tempo: readonly TempoPoint[], beat: number): number {
  let bpm = tempo[0]?.bpm ?? 120;
  for (const point of tempo) {
    if (point.beat > beat) break;
    if (point.ramp_beats && beat < point.beat + point.ramp_beats) return bpm + (point.bpm - bpm) * ((beat - point.beat) / point.ramp_beats);
    bpm = point.bpm;
  }
  return bpm;
}

/** Seconds from the start of the set to a mix beat, summing the tempo map beat by beat. */
export function secondsAt(tempo: readonly TempoPoint[], beat: number): number {
  let seconds = 0;
  for (let at = 0; at < beat; at += 1) seconds += (60 / tempoAt(tempo, at + 0.5)) * Math.min(1, beat - at);
  return seconds;
}

/** What one engine deck is doing, for placing the set's playhead. */
export interface DeckNow {
  readonly trackHash: string;
  readonly playing: boolean;
  /** Track beat now (extrapolated). */
  readonly beat: number;
}

/** The mix beat a song is at when its deck is at `trackBeat` (the song equation, inverted). */
export const mixBeatOf = (song: Song, trackBeat: number): number => song.at_beat + (trackBeat - song.start_beat) / song.counting;

/**
 * Where the set is now, in mix beats, from the decks the engine reports: a playing deck holding a song's track at a beat inside that
 * song's span. Null when no playing deck matches. The earliest-starting song wins, as the outgoing song leads a transition.
 */
export function playheadOf(arrangement: Arrangement, decks: readonly DeckNow[]): number | null {
  for (const song of songsInOrder(arrangement)) {
    for (const deck of decks) {
      if (!deck.playing || deck.trackHash !== song.track_hash) continue;
      const beat = mixBeatOf(song, deck.beat);
      if (beat >= song.at_beat - 0.01 && beat <= songEnd(song) + 0.01) return beat;
    }
  }
  return null;
}

/** The next transition after a mix beat and how far away it is. */
export function nextTransition(arrangement: Arrangement, beat: number): { readonly transition: Transition; readonly beats: number } | null {
  const next = [...arrangement.transitions].filter((one) => one.at_beat > beat).sort((a, b) => a.at_beat - b.at_beat)[0];
  return next ? { transition: next, beats: next.at_beat - beat } : null;
}

/** Bars until a change `beats` away, counted up: "in 1 bar" while inside the last bar. */
export const barsAway = (beats: number, beatsPerBar: number): number => Math.max(0, Math.ceil(beats / beatsPerBar - 1e-6));

/** The song playing at a mix beat (the latest-starting one during a transition), if any. */
export function songAt(arrangement: Arrangement, beat: number): Song | null {
  const playing = songsInOrder(arrangement).filter((song) => song.at_beat <= beat && beat < songEnd(song));
  return playing[playing.length - 1] ?? null;
}

/** The songs still to come after a mix beat, each with the transition that brings it in. */
export function upNext(arrangement: Arrangement, beat: number, count: number): readonly { readonly song: Song; readonly transition: Transition | null; readonly beats: number }[] {
  return songsInOrder(arrangement)
    .filter((song) => song.at_beat > beat)
    .slice(0, count)
    .map((song) => {
      const transition = arrangement.transitions.find((one) => one.to_song === song.id) ?? null;
      return { song, transition, beats: (transition?.at_beat ?? song.at_beat) - beat };
    });
}

/** The first error diagnostic: an arrangement with one cannot be played (compile refuses it). */
export const blockingError = (arrangement: Arrangement): Diagnostic | null => arrangement.diagnostics.find((one) => one.severity === "error") ?? null;

/** "bars 17–24": a span of mix beats in 1-based bar numbers. */
export function barSpan(at: number, beats: number, beatsPerBar: number): string {
  const first = Math.floor(at / beatsPerBar) + 1;
  const last = Math.max(first, Math.ceil((at + beats) / beatsPerBar));
  return first === last ? `bar ${first}` : `bars ${first}–${last}`;
}

export const barsText = (beats: number, beatsPerBar: number): string => {
  const bars = Math.round((beats / beatsPerBar) * 10) / 10;
  return `${bars} ${bars === 1 ? "bar" : "bars"}`;
};

/** Songs packed into as few rows as possible: each row holds songs that do not overlap, in start order (outgoing and incoming alternate). */
export function packRows(arrangement: Arrangement): Song[][] {
  const rows: Song[][] = [];
  for (const song of songsInOrder(arrangement)) {
    const row = rows.find((one) => songEnd(one[one.length - 1]!) <= song.at_beat);
    if (row) row.push(song);
    else rows.push([song]);
  }
  return rows;
}
