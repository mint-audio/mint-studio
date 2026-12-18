import type { DeckId, EngineErrorCode, EngineEvent, Quantize } from "./engine";
import { mod } from "./mockEngineGrid";

/** An event as the mock engine emits it; it adds `v` and `frame`. */
export type EventBody = DistributiveOmit<EngineEvent, "v" | "frame">;
export type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;

/** A refused command: the mock engine answers it with an `error` event carrying this code and the command's `seq`. */
export class Refusal extends Error {
  constructor(
    readonly code: EngineErrorCode,
    message: string,
    readonly where: { readonly deck?: DeckId; readonly row?: number; readonly column?: number } = {},
  ) {
    super(message);
    this.name = "Refusal";
  }
}

/** A tempo glide (docs/engine-protocol.md, Tempo ramps): from `from` to `to` over `length` frames from engine frame `start`. */
export interface Glide {
  readonly from: number;
  readonly to: number;
  readonly start: number;
  readonly length: number;
  readonly curve: "linear" | "smooth";
}

/** The value of a glide at engine frame `frame`; null once it has ended. */
export function glideAt(glide: Glide, frame: number): number | null {
  const step = Math.max(0, frame - glide.start);
  if (step >= glide.length) return null;
  const t = Math.min(1, (step + 32) / glide.length);
  const shape = glide.curve === "smooth" ? t * t * (3 - 2 * t) : t;
  return glide.from + (glide.to - glide.from) * shape;
}

/** Tap tempo (`clock.tap`, `deck.beatgrid.tap`): taps more than 2 s apart start over; from the fourth on, the mean of the last 8. */
export class Tapper {
  private taps: number[] = [];

  /** Records a tap at engine frame `frame`; answers the tempo from the fourth tap on, else null. */
  tap(frame: number, rate: number): number | null {
    const last = this.taps.at(-1);
    if (last !== undefined && frame - last > 2 * rate) this.taps = [];
    this.taps = [...this.taps, frame].slice(-8);
    if (this.taps.length < 4) return null;
    const interval = (this.taps.at(-1)! - this.taps[0]!) / (this.taps.length - 1);
    if (interval <= 0) return null;
    return Math.min(400, Math.max(20, Math.round((60 * rate * 100) / interval) / 100));
  }
}

/** What the master deck tells the clock while it plays forwards with a grid. */
export interface ClockLead {
  readonly bpm: number;
  readonly beatsPerBar: number;
  /** The deck's beats into its bar. */
  readonly barBeat: number;
}

const BARS: Readonly<Record<Exclude<Quantize, "off" | "beat">, number>> = { bar: 1, "2bars": 2, "4bars": 4 };
/** A phase correction larger than this (beats) is a jump: the counters move and `epoch` bumps. */
const JUMP = 0.01;

/** The master clock (docs/engine-protocol.md, Master clock): derived from the sample counter, never run backwards by itself. */
export class MockClock {
  bpm = 120;
  beatsPerBar = 4;
  /** A `beats_per_bar` change waiting for the next bar start. */
  pendingBeatsPerBar: number | null = null;
  beat = 0;
  /** The clock beat the current bar started on. */
  barStart = 0;
  bar = 0;
  source: "deck" | "internal" = "deck";
  master: DeckId | null = null;
  pinned = false;
  epoch = 0;
  glide: Glide | null = null;
  private nudgeLeft = 0;
  readonly tapper = new Tapper();

  /** Clock beats per engine frame at the current tempo. */
  beatsPerFrame(rate: number): number {
    return this.bpm / (60 * rate);
  }

  /**
   * Moves the clock `frames` frames on from engine frame `start`, following `lead` when the master deck leads it. Answers whether the
   * counters jumped to a new phase.
   */
  advance(frames: number, start: number, rate: number, lead: ClockLead | null): boolean {
    if (this.glide) {
      const bpm = glideAt(this.glide, start);
      if (bpm === null) {
        this.bpm = this.glide.to;
        this.glide = null;
      } else this.bpm = bpm;
    }
    if (lead) {
      this.bpm = Math.min(400, Math.max(20, lead.bpm));
      this.glide = null;
      if (lead.beatsPerBar !== this.beatsPerBar) this.pendingBeatsPerBar = lead.beatsPerBar;
    }
    let moved = frames * this.beatsPerFrame(rate);
    if (!lead && this.nudgeLeft !== 0) {
      const extra = Math.sign(this.nudgeLeft) * Math.min(Math.abs(this.nudgeLeft), moved * 0.04);
      this.nudgeLeft -= extra;
      moved += extra;
    }
    this.beat += moved;
    let jumped = false;
    if (lead) {
      const half = this.beatsPerBar / 2;
      const diff = mod(lead.barBeat - (this.beat - this.barStart) + half, this.beatsPerBar) - half;
      if (Math.abs(diff) > JUMP) {
        jumped = true;
        this.epoch += 1;
      }
      this.beat = Math.max(0, this.beat + diff);
    }
    this.settleBars();
    return jumped;
  }

  /** Puts `barStart` and `bar` around `beat` again, applying a waiting `beats_per_bar` at the bar start. */
  settleBars(): void {
    while (this.beat - this.barStart >= this.beatsPerBar - 1e-9) {
      this.barStart += this.beatsPerBar;
      this.bar += 1;
      if (this.pendingBeatsPerBar !== null) {
        this.beatsPerBar = this.pendingBeatsPerBar;
        this.pendingBeatsPerBar = null;
      }
    }
    while (this.beat < this.barStart - 1e-9 && this.bar > 0) {
      this.barStart -= this.beatsPerBar;
      this.bar -= 1;
    }
  }

  /** Adds `beats` to what a nudge still has to move (internal source only). */
  nudge(beats: number): void {
    this.nudgeLeft += beats;
  }

  /** Puts a beat on the tap: the phase moves to the nearest whole beat. */
  phaseToBeat(): void {
    const target = Math.round(this.beat);
    if (Math.abs(target - this.beat) > JUMP) this.epoch += 1;
    this.beat = target;
    this.settleBars();
  }

  /** The clock beat bar `bar` starts on. */
  barBeat(bar: number): number {
    if (bar <= this.bar) return this.barStart - (this.bar - bar) * this.beatsPerBar;
    return this.barStart + this.beatsPerBar + (bar - this.bar - 1) * (this.pendingBeatsPerBar ?? this.beatsPerBar);
  }

  /** The first quantize boundary at or after the clock's beat (docs/engine-protocol.md, Pad grid). */
  boundary(quantize: Quantize): number {
    if (quantize === "off") return this.beat;
    if (quantize === "beat") return Math.ceil(this.beat - 1e-9);
    const every = BARS[quantize];
    if (this.beat - this.barStart < 1e-9 && this.bar % every === 0) return this.barStart;
    let bar = this.bar + 1;
    while (bar % every !== 0) bar += 1;
    return this.barBeat(bar);
  }

  wire(): Extract<EventBody, { event: "clock.state" }> {
    return {
      event: "clock.state", bpm: this.bpm, beat: this.beat, bar: this.bar, bar_beat: Math.min(this.beatsPerBar - 1e-6, Math.max(0, this.beat - this.barStart)),
      beats_per_bar: this.beatsPerBar, source: this.source, master_deck: this.master, pinned: this.pinned, epoch: this.epoch,
    };
  }
}
