import type { Section } from "../bridge/analysis";
import type { BeatGrid, EditRegion } from "../bridge/engine";
import type { StoredCue } from "../bridge/library";
import { formatTime } from "./format";
import type { DeckSlot } from "../state/decks";

/** Where the playhead sits across a lane: 40 % from the left, so more of what is coming shows (DESIGN.md, Waveforms). */
export const PLAYHEAD = 0.4;
/** The registry's range for `view.waveform.zoom` beats. */
export const MIN_BEATS = 1;
export const MAX_BEATS = 256;
/** Booth zooms in fixed steps of bars visible. */
export const BOOTH_BARS = [4, 8, 16, 32, 64] as const;
/** Beats per bar for turning Booth's bar steps into the registry's beats. */
const BAR = 4;
/** Seconds before the end of the timeline where the overview starts its end-warning hatch. */
export const END_WARNING_SECONDS = 30;
/** Hot cue names are cut to this many characters on their flag. */
export const CUE_NAME_CHARS = 12;

export type ColourMode = "stems" | "three-band" | "mono";
export const COLOUR_MODES: readonly ColourMode[] = ["stems", "three-band", "mono"];
export const COLOUR_LABEL: Readonly<Record<ColourMode, string>> = { stems: "Stems", "three-band": "Three-band", mono: "Mono" };
/** The rail's name of a mode, short enough for its 44 px. */
export const COLOUR_SHORT: Readonly<Record<ColourMode, string>> = { stems: "Stems", "three-band": "3-band", mono: "Mono" };

export type LaneLayout = "stacked" | "parallel";

/** The height of a lane shown as a strip: an empty deck's one line, or an unfocused lane while Studio focuses one. */
export const STRIP_PX = 28;

/** How a lane is sized: a strip, or a share (`weight`, in `fr`) of the height the strips and overviews leave. */
export interface LaneSize {
  readonly strip: boolean;
  readonly weight: number;
}

/** Grid rows (CSS `grid-row`) of a lane's rail, detail view, overview and parallel-layout tag; a strip has no overview. */
export interface LaneRows {
  readonly rail: string;
  readonly detail: string;
  readonly overview: string | null;
  readonly tag: string | null;
  readonly strip: boolean;
}

/**
 * The lanes' grid: stacked keeps a lane's detail and overview together; parallel puts every detail view together and the overviews below.
 * Strips take 28 px, unless no lane has a song, when they share the height.
 */
export function laneGrid(layout: LaneLayout, sizes: readonly LaneSize[]): { readonly template: string; readonly rows: readonly LaneRows[] } {
  const strip = sizes.some((size) => !size.strip) ? `${STRIP_PX}px` : `minmax(${STRIP_PX}px, 1fr)`;
  const track = (size: LaneSize) => (size.strip ? strip : `minmax(0, ${size.weight}fr)`);
  if (layout === "parallel") {
    let next = sizes.length + 1;
    const overviews: string[] = [];
    const rows = sizes.map((size, at): LaneRows => {
      if (size.strip) return { rail: `${at + 1}`, detail: `${at + 1}`, overview: null, tag: null, strip: true };
      overviews.push("var(--wave-overview)");
      const overview = `${next}`;
      next += 1;
      return { rail: `${at + 1}`, detail: `${at + 1}`, overview, tag: overview, strip: false };
    });
    return { template: [...sizes.map(track), ...overviews].join(" "), rows };
  }
  let row = 1;
  const tracks: string[] = [];
  const rows = sizes.map((size): LaneRows => {
    const at = row;
    if (size.strip) {
      tracks.push(track(size));
      row += 1;
      return { rail: `${at}`, detail: `${at}`, overview: null, tag: null, strip: true };
    }
    tracks.push(track(size), "var(--wave-overview)");
    row += 2;
    return { rail: `${at} / span 2`, detail: `${at}`, overview: `${at + 1}`, tag: null, strip: false };
  });
  return { template: tracks.join(" "), rows };
}

const clampBeats = (beats: number) => Math.min(MAX_BEATS, Math.max(MIN_BEATS, beats));

/** Studio zoom: continuous, by a factor; rounded to a hundredth of a beat so the label stays short. */
export function zoomBy(beats: number, factor: number): number {
  return Math.round(clampBeats(beats * factor) * 100) / 100;
}

/** Booth zoom: the step nearest `beats`, as bars. */
export function boothBars(beats: number): (typeof BOOTH_BARS)[number] {
  let best: (typeof BOOTH_BARS)[number] = BOOTH_BARS[0];
  for (const bars of BOOTH_BARS) if (Math.abs(Math.log2((bars * BAR) / beats)) < Math.abs(Math.log2((best * BAR) / beats))) best = bars;
  return best;
}

/** Booth zoom one step in (`-1`, fewer bars) or out (`+1`); null at the end of the steps. */
export function boothStep(beats: number, direction: -1 | 1): number | null {
  const at = BOOTH_BARS.indexOf(boothBars(beats)) + direction;
  const bars = BOOTH_BARS[at];
  return bars === undefined ? null : bars * BAR;
}

/** The beats a lane shows in a workspace: Booth snaps to its steps. */
export const shownBeats = (beats: number, booth: boolean): number => (booth ? boothBars(beats) * BAR : clampBeats(beats));

export const zoomLabel = (beats: number, booth: boolean): string => {
  if (booth) return `${boothBars(beats)} bars`;
  const shown = clampBeats(beats);
  return `${Number.isInteger(shown) ? shown : shown.toFixed(1)} beats`;
};

/** A lane's window in track seconds. */
export interface LaneWindow {
  readonly from: number;
  readonly to: number;
}

/**
 * The window around `position`: every lane shows the same span of real time (`beats` at `referenceBpm`), so beats of synced decks line up
 * across lanes; a deck playing faster than its track's tempo covers more track seconds in that time.
 */
export function laneWindow(position: number, beats: number, referenceBpm: number, tempoRatio: number): LaneWindow {
  const seconds = ((beats * 60) / Math.max(1, referenceBpm)) * Math.max(0.05, Math.abs(tempoRatio));
  return { from: position - seconds * PLAYHEAD, to: position + seconds * (1 - PLAYHEAD) };
}

/** Track seconds of a fractional grid beat: whole beats from the grid (extrapolated past its ends), the fraction at the grid's tempo. */
export function beatTime(grid: BeatGrid, beat: number): number {
  const whole = Math.floor(beat);
  const beats = grid.beats;
  const base = beats.length === 0 ? (whole * 60) / grid.bpm
    : whole < 0 ? beats[0]! + (whole * 60) / grid.bpm
      : whole < beats.length ? beats[whole]!
        : beats[beats.length - 1]! + ((whole - beats.length + 1) * 60) / grid.bpm;
  return base + ((beat - whole) * 60) / grid.bpm;
}

/** The fractional grid beat at track second `seconds` (inverse of `beatTime` within the grid's beats). */
export function beatOf(grid: BeatGrid, seconds: number): number {
  const beats = grid.beats;
  if (beats.length < 2 || seconds < beats[0]! || seconds >= beats[beats.length - 1]!) {
    const anchor = beats.length === 0 ? 0 : seconds < (beats[0] ?? 0) ? 0 : beats.length - 1;
    return anchor + ((seconds - (beats[anchor] ?? 0)) * grid.bpm) / 60;
  }
  let low = 0;
  let high = beats.length - 1;
  while (high - low > 1) {
    const middle = (low + high) >> 1;
    if (beats[middle]! <= seconds) low = middle;
    else high = middle;
  }
  return low + (seconds - beats[low]!) / (beats[high]! - beats[low]!);
}

/** Bar (1-based) and beat in bar (1-based) of a grid beat, counted from the downbeat. */
export function barOf(grid: BeatGrid, beat: number): { readonly bar: number; readonly beat: number } {
  const perBar = grid.beats_per_bar ?? 4;
  const from = Math.floor(beat) - grid.downbeat_index;
  return { bar: Math.floor(from / perBar) + 1, beat: (((from % perBar) + perBar) % perBar) + 1 };
}

/** A hot cue as the lane draws it: where the engine keeps it, with the library's name and colour when it has them. */
export interface LaneCue {
  readonly index: number;
  readonly seconds: number;
  readonly name: string;
  readonly colour: string | null;
}

export function laneCues(cues: DeckSlot["cues"], stored: readonly StoredCue[]): readonly LaneCue[] {
  const named = new Map(stored.filter((cue) => cue.kind === "hot" && cue.index !== undefined).map((cue) => [cue.index!, cue]));
  return Object.entries(cues)
    .map(([key, seconds]) => {
      const index = Number(key);
      const known = named.get(index);
      return { index, seconds, name: known?.name ?? "", colour: known?.colour ?? null };
    })
    .sort((a, b) => a.seconds - b.seconds);
}

/** Memory cues (library `memory` kind) in track seconds. */
export const memoryCues = (stored: readonly StoredCue[]): readonly number[] =>
  stored.filter((cue) => cue.kind === "memory").map((cue) => cue.position_ms / 1000);

/** What a flag says: the index, then the name cut to 12 characters. */
export function flagLabel(cue: LaneCue): string {
  const name = cue.name.trim();
  if (!name) return String(cue.index);
  return `${cue.index} ${name.length > CUE_NAME_CHARS ? `${name.slice(0, CUE_NAME_CHARS - 1)}…` : name}`;
}

export function nextCue(cues: readonly LaneCue[], position: number): LaneCue | null {
  return cues.find((cue) => cue.seconds > position + 0.01) ?? null;
}

/** A span of track seconds with what the lane writes on it. */
export interface Span {
  readonly from: number;
  readonly to: number;
}

export interface SectionSpan extends Span {
  readonly kind: Section["kind"];
  readonly energy: number;
}

/** Sections in track seconds; their `start_beat` indexes the analysis grid's beats (DESIGN.md: hidden without a grid). */
export function sectionSpans(sections: readonly Section[], grid: BeatGrid | null, analysisBeats: readonly number[] | null): readonly SectionSpan[] {
  if (!grid) return [];
  const at = (beat: number) => (analysisBeats && beat < analysisBeats.length ? analysisBeats[beat]! : beatTime(grid, beat));
  return sections.map((section) => ({ from: at(section.start_beat), to: at(section.start_beat + section.beats), kind: section.kind, energy: section.energy }));
}

export const SECTION_LABEL: Readonly<Record<Section["kind"], string>> = {
  intro: "Intro", verse: "Verse", build: "Build", chorus: "Chorus", drop: "Drop", break: "Break", bridge: "Bridge", outro: "Outro", other: "Other",
};

/** An edit-list region on the source waveform: its source span and its place on the timeline (1-based). */
export interface RegionSpan extends Span {
  readonly number: number;
  readonly current: boolean;
}

export function regionSpans(regions: readonly EditRegion[] | null | undefined, grid: BeatGrid | null, current: number | null): readonly RegionSpan[] {
  if (!regions || !grid) return [];
  return regions.map((region, at) => ({
    from: beatTime(grid, region.source_beat), to: beatTime(grid, region.source_beat + region.beats), number: at + 1, current: current === at,
  }));
}

export interface LoopSpan extends Span {
  /** Saved loop index; null for the deck's current loop. */
  readonly index: number | null;
  readonly active: boolean;
}

export function loopSpans(slot: Pick<DeckSlot, "grid" | "savedLoops" | "transport">): readonly LoopSpan[] {
  const grid = slot.grid;
  if (!grid) return [];
  const saved = Object.entries(slot.savedLoops).map(([key, loop]) => {
    const from = loop.startMs / 1000;
    return { from, to: beatTime(grid, beatOf(grid, from) + loop.beats), index: Number(key), active: false };
  });
  const loop = slot.transport.loop;
  return loop ? [...saved, { from: beatTime(grid, loop.startBeat), to: beatTime(grid, loop.endBeat), index: null, active: loop.active }] : saved;
}

/** Whether an active loop holds the playhead (no end warning then). */
export function loopHolds(slot: Pick<DeckSlot, "grid" | "transport">, position: number): boolean {
  const loop = slot.transport.loop;
  if (!loop?.active || !slot.grid) return false;
  return position >= beatTime(slot.grid, loop.startBeat) - 0.01 && position <= beatTime(slot.grid, loop.endBeat) + 0.01;
}

/**
 * The source spans the last `END_WARNING_SECONDS` of the deck's timeline cover, for the overview's hatch: the track's tail, or with an
 * edit list the tails of its last regions. Seconds are heard seconds, so a faster tempo covers more of the track.
 */
export function endWarningSpans(slot: Pick<DeckSlot, "grid" | "edit" | "transport">, duration: number): readonly Span[] {
  const ratio = Math.max(0.05, Math.abs(slot.transport.tempoRatio));
  const trackSeconds = END_WARNING_SECONDS * ratio;
  const grid = slot.grid;
  if (!slot.edit || !grid) return duration > 0 ? [{ from: Math.max(0, duration - trackSeconds), to: duration }] : [];
  let beats = (trackSeconds * grid.bpm) / 60;
  const spans: Span[] = [];
  for (let at = slot.edit.regions.length - 1; at >= 0 && beats > 0; at -= 1) {
    const region = slot.edit.regions[at]!;
    const take = Math.min(region.beats, beats);
    spans.push({ from: beatTime(grid, region.source_beat + region.beats - take), to: beatTime(grid, region.source_beat + region.beats) });
    beats -= take;
  }
  return spans;
}

/** Remaining heard seconds: on the edit-list timeline when there is one, divided by the tempo ratio. */
export function remainingSeconds(slot: Pick<DeckSlot, "grid" | "transport">, position: number, duration: number): number {
  const ratio = Math.max(0.05, Math.abs(slot.transport.tempoRatio));
  const edit = slot.transport.edit;
  if (edit && slot.grid) return Math.max(0, ((edit.timelineBeats - edit.timelineBeat) * 60) / slot.grid.bpm / ratio);
  return Math.max(0, (duration - position) / ratio);
}

/**
 * What a screen reader hears for a lane: the position (bar and time) and the next cue. The bar is whole, so the text changes at most once a
 * bar while the deck plays.
 */
export function describePosition(slot: Pick<DeckSlot, "grid" | "transport">, position: number, duration: number, cues: readonly LaneCue[]): string {
  const parts: string[] = [];
  const grid = slot.grid;
  if (grid) {
    const { bar } = barOf(grid, beatOf(grid, position));
    const last = barOf(grid, beatOf(grid, duration)).bar;
    parts.push(`bar ${bar} of ${last}`);
  }
  parts.push(`${formatTime(position)} of ${formatTime(duration)}`);
  const next = nextCue(cues, position);
  if (next) {
    const name = next.name.trim() ? ` “${next.name.trim()}”` : "";
    const distance = grid
      ? `${Math.max(1, Math.round((beatOf(grid, next.seconds) - beatOf(grid, position)) / (grid.beats_per_bar ?? 4)))} bars`
      : `${Math.max(1, Math.round(next.seconds - position))} seconds`;
    parts.push(`next cue ${next.index}${name} in ${distance}`);
  } else parts.push("no cue ahead");
  if (!grid) parts.push("no beat grid");
  return parts.join(", ");
}

/** The beats one jump key moves: `Alt` 1, plain 4, `Shift` 16. */
export const jumpBeats = (event: { readonly shiftKey: boolean; readonly altKey: boolean }): number => (event.shiftKey ? 16 : event.altKey ? 1 : 4);

/** The tempo all lanes share: the master clock's, else the first loaded lane's, else 120. */
export function referenceBpm(clockBpm: number | null, laneBpms: readonly (number | null)[]): number {
  if (clockBpm && clockBpm > 0) return clockBpm;
  return laneBpms.find((bpm): bpm is number => bpm !== null && bpm > 0) ?? 120;
}

/** The snapped position of a dragged hot cue: the nearest beat with quantize on, else where it was dropped. */
export function snapCue(grid: BeatGrid | null, seconds: number, quantize: boolean): number {
  if (!grid || !quantize) return Math.max(0, seconds);
  return Math.max(0, beatTime(grid, Math.round(beatOf(grid, seconds))));
}
