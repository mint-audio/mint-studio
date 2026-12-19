import { TRACK_COLOURS, TRACK_COLOUR_NAMES, trackColourVar, type TrackColour } from "@mint-studio/ui";
import { KEY_UNSURE, type AnalysisKey, type AnalysisResult, type Section } from "../../bridge/analysis";
import { beatTime, type BeatGrid, type EngineErrorCode } from "../../bridge/engine";
import { camelot, ratioSemitones, shiftKey } from "../../components/format";
import type { DeckSlot } from "../../state/studio";

/** Beat jump sizes (DESIGN.md, Deck): 1/8 … 32 beats. */
export const JUMP_SIZES = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16, 32] as const;
/** Loop sizes the loop control steps through. */
export const LOOP_SIZES = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16, 32] as const;
/** Loop roll pads: 1/16 to 2 beats (DESIGN.md, Deck: Pad modes); the last two pads of the mode are reverse and censor. */
export const ROLL_SIZES = [0.0625, 0.125, 0.25, 0.5, 1, 2] as const;
/** Key pads: shifts in semitones, then key match. */
export const KEY_SHIFTS = [-3, -2, -1, 0, 1, 2, 3] as const;
/** Beat jump pads: back 8, 4, 2, 1 then forward 1, 2, 4, 8, so the far left is the far jump back in either pad layout. */
export const JUMP_PADS = [-8, -4, -2, -1, 1, 2, 4, 8] as const;
/** Tempo fader ranges, ± fraction. */
export const TEMPO_RANGES = [0.08, 0.16, 0.5] as const;
export type TempoRange = (typeof TEMPO_RANGES)[number];
/** Beyond this the tempo readout warns: the pitch is far from the song's own tempo. */
export const TEMPO_WARN = 0.08;

/**
 * The fader range in use: the chosen one, widened to the next range when the deck's tempo (after a sync, a key or a script) lies outside
 * it, so the fader always shows where the deck really is.
 */
export function effectiveRange(chosen: TempoRange, ratio: number): TempoRange {
  const off = Math.abs(ratio - 1) - 1e-9;
  return TEMPO_RANGES.find((range) => range >= chosen && range >= off) ?? TEMPO_RANGES[TEMPO_RANGES.length - 1]!;
}

export const END_WARN_SECONDS = 30;
export const END_ALARM_SECONDS = 15;
export type EndLevel = 0 | 30 | 15;

/** "1/8", "1/2", "4", "3.24": fractions of a beat as 1/n, other lengths to at most two decimals. */
export const beatsLabel = (beats: number): string => {
  if (beats >= 1) return String(Math.round(beats * 100) / 100);
  const parts = Math.round(1 / beats);
  return Math.abs(parts * beats - 1) < 0.01 ? `1/${parts}` : String(Math.round(beats * 100) / 100);
};

/**
 * A loop's length in beats as the DJ asked for it: the measured span snapped to the nearest loop size when it is within 5 % of one (a
 * span measured on an edited grid is rarely exact), else the span itself.
 */
export function loopBeats(startBeat: number, endBeat: number): number {
  const span = endBeat - startBeat;
  if (span <= 0) return span;
  const nearest = LOOP_SIZES.reduce((best, size) => (Math.abs(Math.log2(size / span)) < Math.abs(Math.log2(best / span)) ? size : best));
  return Math.abs(nearest - span) <= nearest * 0.05 ? nearest : span;
}

/** A deck refusal in a few plain words for the status pill; the engine's sentence goes beside it and its code only in the tooltip. */
export function refusalLabel(code: EngineErrorCode): string {
  switch (code) {
    case "deck_empty": return "Not loaded";
    case "deck_not_ready": return "Loading";
    case "stems_not_ready": return "No stems";
    case "invalid_value": return "Refused";
    case "unsupported_command": return "Not supported";
    case "format_unsupported": case "io_error": return "Unreadable";
    case "queue_full": case "scheduler_full": return "Busy";
    case "pad_empty": case "pad_busy": case "pad_memory": return "Pad";
    default: return "Engine";
  }
}

export interface StemsState {
  /** The deck's status line: where its stems stand. */
  readonly status: string;
  /** Why stem controls cannot act now, in words for their reserved line; null when the deck plays its stems. */
  readonly reason: string | null;
  /** The same in a word or two (about ten characters), for a pad's second line. */
  readonly short: string | null;
}

/**
 * Where a ready deck's stems stand (docs/stems.md: a deck plays its full mix while the split runs): playing its stems (from the cache or
 * split on a provider), split but refused by the engine, splitting with its progress, failed, or the mix only. `noModel` (no stem
 * model installed, from Setup) names that cause instead of a bare "the split failed".
 */
export function stemsState(slot: DeckSlot, noModel = false): StemsState {
  if (slot.transport.stems) {
    return { status: slot.cached ? "Stems from cache" : slot.run ? `Stems split on ${slot.run.provider.toUpperCase()}` : "Stems ready", reason: null, short: null };
  }
  if (slot.stemsReady) return { status: "Stems ready, not switched", reason: "The stems are split but the engine refused the switch to them: switch from the stems rack", short: "Not switched" };
  if (slot.splitFailure && noModel) {
    return { status: "No stem model: playing the full mix", reason: "No stem model is installed, so this deck plays the full mix: install one in Setup", short: "No model" };
  }
  if (slot.splitFailure) {
    return { status: "Mix only: the split failed", reason: `The split failed (${slot.splitFailure.component}: ${slot.splitFailure.message}), so this deck plays the mix only`, short: "No stems" };
  }
  if (slot.jobId) {
    const percent = `${Math.round(slot.splitFraction * 100)}%`;
    return { status: `Splitting stems ${percent}`, reason: `Stems are splitting, ${percent}: the deck plays its full mix until they are ready`, short: `Split ${percent}` };
  }
  return { status: "Mix only", reason: "This deck plays the mix only: split stems first", short: "Mix only" };
}

const NOTE_NAMES = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"] as const;

/** An analysis key as text `camelot` reads ("F#m", "Bb"). */
export const analysisKeyName = (key: AnalysisKey): string => `${NOTE_NAMES[((key.tonic % 12) + 12) % 12]}${key.mode === "minor" ? "m" : ""}`;


export const keyUnsure = (analysis: AnalysisResult | null): boolean =>
  Boolean(analysis?.key && analysis.key.source !== "user" && analysis.key.confidence < KEY_UNSURE);

/** The deck's key before pitch: the analysis result's, else the source's. */
export function deckKey(slot: DeckSlot, analysis: AnalysisResult | null): string | null {
  if (analysis?.key) return analysisKeyName(analysis.key);
  return slot.track?.key && camelot(slot.track.key) ? slot.track.key : null;
}

/** The key heard now, in Camelot: the deck's key moved by its pitch shift, and by its tempo when key lock is off. */
export function heardKey(slot: DeckSlot, key: string | null): string | null {
  if (!key) return null;
  const { pitchSemitones, keylock, tempoRatio } = slot.transport;
  return shiftKey(key, pitchSemitones + (keylock ? 0 : ratioSemitones(tempoRatio)));
}

/**
 * Key match (DESIGN.md, Deck): the pitch shift `s` in −6…6 that puts `own` on `target` or its relative (same Camelot number),
 * smallest `|s|`, ties to the negative. Null when either key is unknown.
 */
export function keyMatchShift(own: string | null, target: string | null): number | null {
  const from = camelot(own ?? undefined);
  const to = camelot(target ?? undefined);
  if (!from || !to) return null;
  let best: number | null = null;
  for (let s = -6; s <= 6; s += 1) {
    const number = ((((from.number - 1 + s * 7) % 12) + 12) % 12) + 1;
    if (number !== to.number) continue;
    if (best === null || Math.abs(s) < Math.abs(best)) best = s;
  }
  return best;
}

export interface DeckTimes {
  /** Seconds played, on the edit-list timeline when one is set. */
  readonly elapsed: number;
  /** Seconds left in real time: on the timeline, divided by the tempo ratio. */
  readonly remaining: number;
}

/**
 * Elapsed and remaining at `position` (track seconds, from `Studio.livePosition`). With an edit list the timeline beat of the latest
 * `deck.state` is advanced by the time since (the engine's own between-event motion); remaining is divided by the tempo ratio.
 */
export function deckTimes(slot: DeckSlot, position: number): DeckTimes {
  const { transport, grid } = slot;
  const ratio = Math.max(0.01, Math.abs(transport.tempoRatio));
  const edit = transport.edit;
  if (edit && grid && grid.bpm > 0) {
    const sincePosted = position - transport.positionFrame / transport.sampleRate;
    const beat = Math.max(0, Math.min(edit.timelineBeats, edit.timelineBeat + (sincePosted * grid.bpm) / 60));
    return { elapsed: (beat * 60) / grid.bpm, remaining: ((edit.timelineBeats - beat) * 60) / grid.bpm / ratio };
  }
  const duration = transport.durationFrames / transport.sampleRate;
  return { elapsed: position, remaining: Math.max(0, duration - position) / ratio };
}

/** Whether an active loop holds the playhead (then no end warning shows). */
export function loopHolds(slot: DeckSlot): boolean {
  const { loop, beat } = slot.transport;
  return Boolean(loop?.active && beat !== null && beat >= loop.startBeat - 0.01 && beat <= loop.endBeat + 0.01);
}

/** The end warning (DESIGN.md, Booth rules: End warning): 30 s outlined, 15 s filled; only while playing and not held by a loop. */
export function endLevel(slot: DeckSlot, remaining: number): EndLevel {
  if (!slot.transport.playing || slot.stage !== "ready" || loopHolds(slot)) return 0;
  if (remaining <= END_ALARM_SECONDS) return 15;
  if (remaining <= END_WARN_SECONDS) return 30;
  return 0;
}

export interface SectionSpan {
  readonly kind: Section["kind"];
  readonly from: number;
  readonly to: number;
  readonly energy: number;
  readonly voice: boolean;
}

/** Analysis sections as fractions of the track (0–1), in order; empty without sections or a grid. */
export function sectionSpans(analysis: AnalysisResult | null, duration: number): readonly SectionSpan[] {
  const beats = analysis?.grid?.beats;
  if (!analysis || !beats || beats.length === 0 || duration <= 0 || analysis.bpm === null) return [];
  const grid: BeatGrid = { beats, bpm: analysis.bpm, downbeat_index: analysis.grid?.downbeat_index ?? 0 };
  return analysis.sections.map((section) => ({
    kind: section.kind,
    from: Math.max(0, Math.min(1, beatTime(grid, section.start_beat) / duration)),
    to: Math.max(0, Math.min(1, beatTime(grid, section.start_beat + section.beats) / duration)),
    energy: section.energy,
    voice: section.has_voice === true,
  }));
}

export const SECTION_LABEL: Readonly<Record<Section["kind"], string>> = {
  intro: "Intro", verse: "Verse", build: "Build", chorus: "Chorus", drop: "Drop", break: "Break", bridge: "Bridge", outro: "Outro", other: "Part",
};

/** "+2.1 dB", "−0.4 dB", "0.0 dB". */
export function dbText(db: number): string {
  const rounded = Math.round(db * 10) / 10;
  return `${rounded > 0 ? "+" : rounded < 0 ? "−" : ""}${Math.abs(rounded).toFixed(1)} dB`;
}

/** The RGB the library-track schema gives each track colour. */
const TRACK_RGB_TABLE = { pink: "#ff007f", red: "#ff0000", orange: "#ffa500", yellow: "#ffff00", green: "#00ff00", aqua: "#25fde9", blue: "#0000ff", purple: "#660099" } as const;

/**
 * Cue colours offered by the deck: the eight library track colours (library-track `$defs/colour`) under their names, stored on a cue as
 * the schema's RGB (library cues take any `#rrggbb`), so rekordbox and other apps read the same colour.
 */
export const CUE_COLOURS: readonly { readonly colour: TrackColour; readonly name: string; readonly rgb: string }[] = TRACK_COLOURS.map((colour) => ({
  colour, name: TRACK_COLOUR_NAMES[colour], rgb: TRACK_RGB_TABLE[colour],
}));

/** The named colour a stored cue colour is, or null for none or another RGB (an imported cue). */
export function cueColourName(stored: string | null | undefined): TrackColour | null {
  if (!stored) return null;
  const lower = stored.toLowerCase();
  return CUE_COLOURS.find((one) => one.rgb === lower)?.colour ?? null;
}

/** How to paint a stored cue colour: a named one follows the theme (`--track-*`); any other RGB is shown as stored. */
export function cueColourPaint(stored: string | null | undefined): string | null {
  if (!stored) return null;
  const named = cueColourName(stored);
  return named ? trackColourVar(named) : stored;
}
