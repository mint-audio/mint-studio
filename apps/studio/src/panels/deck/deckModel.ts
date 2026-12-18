import type { AnalysisKey, AnalysisResult, Section } from "../../bridge/analysis";
import { beatTime, type BeatGrid } from "../../bridge/engine";
import { camelot, ratioSemitones, shiftKey } from "../../components/format";
import type { DeckSlot } from "../../state/studio";

/** Beat jump sizes (DESIGN.md, Deck): 1/8 … 32 beats. */
export const JUMP_SIZES = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16, 32] as const;
/** Loop sizes the loop control steps through. */
export const LOOP_SIZES = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16, 32] as const;
/** Loop roll pads: 1/16 to 8 beats, one per pad. */
export const ROLL_SIZES = [0.0625, 0.125, 0.25, 0.5, 1, 2, 4, 8] as const;
/** Beat jump pads: back 8, 4, 2, 1 then forward 1, 2, 4, 8, so the far left is the far jump back in either pad layout. */
export const JUMP_PADS = [-8, -4, -2, -1, 1, 2, 4, 8] as const;
/** Tempo fader ranges, ± fraction. */
export const TEMPO_RANGES = [0.08, 0.16, 0.5] as const;
export type TempoRange = (typeof TEMPO_RANGES)[number];

export const END_WARN_SECONDS = 30;
export const END_ALARM_SECONDS = 15;
export type EndLevel = 0 | 30 | 15;

/** "1/8", "1/2", "4". */
export const beatsLabel = (beats: number): string => (beats >= 1 ? String(beats) : `1/${Math.round(1 / beats)}`);

/** Spoken: "one eighth", "4". */
export const beatsSpoken = (beats: number): string => (beats >= 1 ? `${beats}` : `1/${Math.round(1 / beats)}`);

const NOTE_NAMES = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"] as const;

/** An analysis key as text `camelot` reads ("F#m", "Bb"). */
export const analysisKeyName = (key: AnalysisKey): string => `${NOTE_NAMES[((key.tonic % 12) + 12) % 12]}${key.mode === "minor" ? "m" : ""}`;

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
