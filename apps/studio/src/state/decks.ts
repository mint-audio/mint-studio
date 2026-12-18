import type { AnalysisResult } from "../bridge/analysis";
import type { BeatGrid, DeckId, EditRegion, EngineErrorCode, EngineEventOf, StemCacheRef } from "../bridge/engine";
import type { Track } from "../bridge/host";
import type { Uid } from "../bridge/library";

export type SlotStage = "empty" | "preparing" | "loading" | "ready" | "failed";

export interface DeckTransport {
  readonly playing: boolean;
  readonly positionFrame: number;
  readonly durationFrames: number;
  readonly sampleRate: number;
  /** Effective tempo after ratio and sync; null on a gridless deck or before a load. */
  readonly bpm: number | null;
  readonly tempoRatio: number;
  readonly pitchSemitones: number;
  readonly beat: number | null;
  readonly bar: number | null;
  readonly step: number | null;
  readonly beatsPerBar: number;
  readonly keylock: boolean;
  readonly loop: { readonly active: boolean; readonly startBeat: number; readonly endBeat: number } | null;
  readonly sync: "off" | "tempo" | "phase";
  readonly syncLocked: boolean;
  readonly epoch: number;
  /** The loaded track's hash (`deck.loaded`), from its stems or its mix file; null before a load. */
  readonly trackHash: string | null;
  /** The stems the engine plays; null before a load and on a mix-only deck. */
  readonly stems: StemCacheRef | null;
  /** 1.2: the master clock follows this deck. */
  readonly master: boolean;
  readonly quantize: boolean;
  readonly reverse: boolean;
  readonly trimDb: number;
  readonly slip: { readonly on: boolean; readonly shadowBeat: number | null };
  /** Where the deck is on its edit-list timeline; null without an edit list. */
  readonly edit: { readonly region: number; readonly timelineBeat: number; readonly timelineBeats: number } | null;
}

export interface StemRun {
  readonly provider: string;
  readonly device: string;
  readonly fallbackFrom?: string;
}

export interface Failure {
  /** The failing component by name (DESIGN.md, States). */
  readonly component: string;
  readonly message: string;
}

/** An engine refusal that names a deck, shown on that deck's reserved line until the next one. */
export interface DeckError {
  readonly code: EngineErrorCode;
  readonly message: string;
}

export interface SavedLoop {
  readonly startBeat: number;
  readonly startMs: number;
  readonly beats: number;
}

/** The edit list a deck plays: the stored version (when it came from the library) and its regions. */
export interface DeckEdit {
  readonly uid: Uid | null;
  readonly name: string;
  readonly regions: readonly EditRegion[];
}

export interface DeckSlot {
  readonly stage: SlotStage;
  readonly track: Track | null;
  readonly pluginId: string | null;
  /** The library's uid for the loaded track, once `tracks_ensure` answered; cues, grids, edits and history are stored against it. */
  readonly trackUid: Uid | null;
  readonly jobId: string | null;
  readonly splitStage: "load" | "split" | "encode" | null;
  readonly splitFraction: number;
  readonly etaSeconds: number | null;
  readonly cached: boolean;
  readonly run: StemRun | null;
  readonly failure: Failure | null;
  /** The split of a deck that plays its full mix finished: the stems it can switch to (`Studio.swapToStems`), null otherwise. */
  readonly stemsReady: StemCacheRef | null;
  /** Why the split of a deck that plays its full mix failed; the deck keeps playing the mix. */
  readonly splitFailure: Failure | null;
  readonly transport: DeckTransport;
  /** The beat grid the deck plays (analysis or the library's override, then every `deck.beatgrid.changed`), in track seconds. */
  readonly grid: BeatGrid | null;
  /** Seconds into the track of each hot cue, by index: from `deck.cues.changed`, or placed by this UI until the engine answers. */
  readonly cues: Readonly<Record<number, number>>;
  /** The cue point in track seconds; null at the engine default (the start). */
  readonly cuePoint: number | null;
  readonly savedLoops: Readonly<Record<number, SavedLoop>>;
  readonly edit: DeckEdit | null;
  /** The analysis result of the loaded track (key, sections, loudness), when there is one. */
  readonly analysis: AnalysisResult | null;
  readonly error: DeckError | null;
}

export const IDLE_TRANSPORT: DeckTransport = {
  playing: false, positionFrame: 0, durationFrames: 0, sampleRate: 48000, bpm: null, tempoRatio: 1, pitchSemitones: 0, beat: null, bar: null, step: null,
  beatsPerBar: 4, keylock: false, loop: null, sync: "off", syncLocked: false, epoch: 0, trackHash: null, stems: null, master: false, quantize: false, reverse: false,
  trimDb: 0, slip: { on: false, shadowBeat: null }, edit: null,
};

export const emptySlot = (): DeckSlot => ({
  stage: "empty", track: null, pluginId: null, trackUid: null, jobId: null, splitStage: null, splitFraction: 0, etaSeconds: null, cached: false, run: null,
  failure: null, stemsReady: null, splitFailure: null, transport: IDLE_TRANSPORT, grid: null, cues: {}, cuePoint: null, savedLoops: {}, edit: null, analysis: null, error: null,
});

/** The deck count of a profile: the engine always has four decks, the count decides which are shown. */
export type DeckCount = 2 | 4;

const ORDER_2: readonly DeckId[] = [1, 2];
const ORDER_4: readonly DeckId[] = [3, 1, 2, 4];
const LANES_4: readonly DeckId[] = [1, 2, 3, 4];

/** Left-to-right order of deck panels and mixer strips: 2 decks `A B`, 4 decks `C A B D` (DESIGN.md, Decks). Stable arrays. */
export function deckOrder(count: DeckCount): readonly DeckId[] {
  return count === 4 ? ORDER_4 : ORDER_2;
}

/** Top-to-bottom order of waveform lanes: `A B` or `A B C D`. */
export function laneOrder(count: DeckCount): readonly DeckId[] {
  return count === 4 ? LANES_4 : ORDER_2;
}

/** How a `deck.state` changes the transport. */
export function transportFrom(previous: DeckTransport, event: EngineEventOf<"deck.state">): DeckTransport {
  return {
    ...previous,
    playing: event.playing, positionFrame: event.position_frame, bpm: event.bpm, tempoRatio: event.tempo_ratio, pitchSemitones: event.pitch_semitones,
    beat: event.beat, bar: event.bar, step: event.step, keylock: event.keylock, sync: event.sync, syncLocked: event.sync_locked, epoch: event.epoch,
    loop: event.loop ? { active: event.loop.active, startBeat: event.loop.start_beat, endBeat: event.loop.end_beat } : null,
    master: event.master ?? previous.master, quantize: event.quantize ?? previous.quantize, reverse: event.reverse ?? previous.reverse,
    trimDb: event.trim_db ?? previous.trimDb,
    slip: event.slip ? { on: event.slip.on, shadowBeat: event.slip.shadow_beat } : previous.slip,
    edit: event.edit === undefined ? previous.edit : event.edit && { region: event.edit.region, timelineBeat: event.edit.timeline_beat, timelineBeats: event.edit.timeline_beats },
  };
}

/** Hot cues, cue point and saved loops from a `deck.cues.changed`, in the slot's units. */
export function cuesFrom(event: EngineEventOf<"deck.cues.changed">): Pick<DeckSlot, "cues" | "cuePoint" | "savedLoops"> {
  return {
    cues: Object.fromEntries(event.hot_cues.map((cue) => [cue.index, cue.ms / 1000])),
    cuePoint: event.cue_point.ms > 0 ? event.cue_point.ms / 1000 : null,
    savedLoops: Object.fromEntries(event.saved_loops.map((loop) => [loop.index, { startBeat: loop.start_beat, startMs: loop.start_ms, beats: loop.beats }])),
  };
}
