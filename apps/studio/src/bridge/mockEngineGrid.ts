import type { BeatGrid, ChangedBeatGrid, EditRegion } from "./engine";

/** `x mod m` in [0, m). */
export const mod = (x: number, m: number) => ((x % m) + m) % m;

/**
 * A deck's beat grid for the mock engine: beat times in seconds from the start of the track, beats counted from the first one
 * (docs/engine-protocol.md, The one clock and Beat grid edits). Immutable: every edit returns a new grid.
 */
export class MockGrid {
  private constructor(
    readonly beats: readonly number[],
    readonly bpm: number,
    readonly downbeat: number,
    readonly beatsPerBar: number,
  ) {}

  static from(grid: BeatGrid): MockGrid {
    const beats = grid.beats.length >= 2 ? [...grid.beats] : [grid.beats[0] ?? 0, (grid.beats[0] ?? 0) + 60 / grid.bpm];
    return new MockGrid(beats, grid.bpm, grid.downbeat_index, grid.beats_per_bar ?? 4);
  }

  /**
   * A uniform grid at `bpm` covering `seconds` of track, with a beat at `anchor` seconds whose position in its bar is `barBeat`; its
   * first beat is the earliest at or after 0 s. Answers the grid and the anchor's index in it.
   */
  static uniform(bpm: number, anchor: number, barBeat: number, beatsPerBar: number, seconds: number): { readonly grid: MockGrid; readonly anchorIndex: number } {
    const period = 60 / bpm;
    const first = anchor - Math.floor(anchor / period + 1e-9) * period;
    const count = Math.max(2, Math.floor((seconds - first) / period) + 1);
    const beats = Array.from({ length: count }, (_, at) => first + at * period);
    const anchorIndex = Math.round((anchor - first) / period);
    return { grid: new MockGrid(beats, bpm, mod(anchorIndex - barBeat, beatsPerBar), beatsPerBar), anchorIndex };
  }

  wire(): ChangedBeatGrid {
    return { beats: [...this.beats], bpm: this.bpm, downbeat_index: this.downbeat, beats_per_bar: this.beatsPerBar };
  }

  get lastBeat(): number {
    return this.beats.length - 1;
  }

  /** The fractional beat at `seconds`: linear between beats, the first and last interval extended past the ends. */
  beatAt(seconds: number): number {
    const beats = this.beats;
    let low = 0;
    let high = beats.length - 2;
    while (low < high) {
      const middle = (low + high + 1) >> 1;
      if (beats[middle]! <= seconds) low = middle;
      else high = middle - 1;
    }
    const start = beats[low]!;
    return low + (seconds - start) / (beats[low + 1]! - start);
  }

  /** The time in seconds of a fractional beat. */
  timeOf(beat: number): number {
    const at = Math.min(this.beats.length - 2, Math.max(0, Math.floor(beat)));
    return this.beats[at]! + (beat - at) * (this.beats[at + 1]! - this.beats[at]!);
  }

  /** The index of the grid beat nearest `seconds`. */
  nearest(seconds: number): number {
    return Math.min(this.lastBeat, Math.max(0, Math.round(this.beatAt(seconds))));
  }

  /** Beats into the bar of a fractional beat (0 on a downbeat). */
  barBeat(beat: number): number {
    return mod(beat - this.downbeat, this.beatsPerBar);
  }

  isDownbeat(beat: number): boolean {
    return Number.isInteger(beat) && mod(beat - this.downbeat, this.beatsPerBar) === 0;
  }

  /** Every beat moved by `ms`; null when the first beat would move before 0 s. */
  shift(ms: number): MockGrid | null {
    const by = ms / 1000;
    if (this.beats[0]! + by < 0) return null;
    return new MockGrid(this.beats.map((time) => time + by), this.bpm, this.downbeat, this.beatsPerBar);
  }

  withDownbeat(index: number): MockGrid {
    return new MockGrid(this.beats, this.bpm, mod(index, this.beatsPerBar), this.beatsPerBar);
  }

  /** 2 inserts a beat midway between neighbours; 0.5 keeps every other beat counted from the downbeat. */
  scale(factor: 0.5 | 2): MockGrid {
    if (factor === 2) {
      const beats = this.beats.flatMap((time, at) => (at === this.lastBeat ? [time] : [time, (time + this.beats[at + 1]!) / 2]));
      return new MockGrid(beats, Math.min(400, this.bpm * 2), this.downbeat * 2, this.beatsPerBar);
    }
    const parity = this.downbeat % 2;
    const beats = this.beats.filter((_, at) => at % 2 === parity);
    const safe = beats.length >= 2 ? beats : [beats[0]!, beats[0]! + 120 / this.bpm];
    return new MockGrid(safe, Math.max(20, this.bpm / 2), (this.downbeat - parity) / 2, this.beatsPerBar);
  }
}

/** An edit list's timeline (docs/engine-protocol.md, Edit list): the regions in order, timeline beat 0 at the first region's start. */
export class MockTimeline {
  /** The timeline beat each region starts at. */
  private readonly starts: readonly number[];
  readonly beats: number;

  constructor(readonly regions: readonly EditRegion[]) {
    let at = 0;
    this.starts = regions.map((region) => {
      const start = at;
      at += region.beats;
      return start;
    });
    this.beats = at;
  }

  /** Whether every region starts on a downbeat, is whole bars and ends inside the grid. */
  static valid(regions: readonly EditRegion[], grid: MockGrid): boolean {
    return regions.length >= 1 && regions.length <= 512 && regions.every((region) =>
      grid.isDownbeat(region.source_beat) && region.beats > 0 && region.beats % grid.beatsPerBar === 0 && region.source_beat + region.beats <= grid.lastBeat);
  }

  region(index: number): EditRegion {
    return this.regions[index]!;
  }

  startOf(index: number): number {
    return this.starts[index]!;
  }

  /** The first region holding a source beat, preferring `hint` when it holds it; null when none does. */
  regionOf(sourceBeat: number, hint?: number): number | null {
    const holds = (region: EditRegion) => sourceBeat >= region.source_beat - 1e-9 && sourceBeat < region.source_beat + region.beats - 1e-9;
    if (hint !== undefined && this.regions[hint] && holds(this.regions[hint])) return hint;
    const found = this.regions.findIndex(holds);
    return found < 0 ? null : found;
  }

  toTimeline(region: number, sourceBeat: number): number {
    return this.starts[region]! + sourceBeat - this.regions[region]!.source_beat;
  }

  /** The region and source beat of a timeline beat, clamped to the timeline. */
  fromTimeline(timelineBeat: number): { readonly region: number; readonly sourceBeat: number } {
    const beat = Math.min(this.beats, Math.max(0, timelineBeat));
    let region = 0;
    while (region + 1 < this.regions.length && this.starts[region + 1]! <= beat) region += 1;
    return { region, sourceBeat: this.regions[region]!.source_beat + beat - this.starts[region]! };
  }

  /** The source spans a timeline span [from, from + beats) covers, in order. */
  spans(from: number, beats: number): { readonly source_beat: number; readonly beats: number }[] {
    const out: { source_beat: number; beats: number }[] = [];
    let at = from;
    const end = from + beats;
    while (at < end - 1e-9) {
      const { region, sourceBeat } = this.fromTimeline(at);
      const left = this.starts[region]! + this.regions[region]!.beats - at;
      const take = Math.min(left, end - at);
      out.push({ source_beat: Math.round(sourceBeat), beats: Math.round(take) });
      at += take;
    }
    return out;
  }
}
