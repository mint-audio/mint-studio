import { PAD_INDICES, type ClipRef, type ClipState, type LaunchMode, type PadIndex, type Peak, type Quantize } from "./engine";
import { Refusal, type EventBody, type MockClock } from "./mockEngineClock";
import { mockStemLevels } from "./mockWaveform";

/** The longest clip a pad takes, and the pad memory budget (each loaded clip counts three times its length), in seconds. */
export const CLIP_MAX_SECONDS = 120;
export const PAD_MEMORY_SECONDS = 1800;
const EPSILON = 1e-7;

interface Pad {
  state: ClipState;
  clip: ClipRef | null;
  mode: LaunchMode;
  follow: boolean;
  /** Clock beat of a pending start, restart or stop. */
  atBeat: number | null;
  /** Pass start: a clock beat when following the tempo, else an engine frame. */
  passStart: number;
}

export interface RowMixer {
  gain: number;
  mute: boolean;
  filter: number;
  cue: boolean;
}

/** What the pad grid needs from the engine around it. */
export interface PadHost {
  readonly rate: number;
  readonly clock: MockClock;
  /** The engine frame now. */
  frame(): number;
  emit(event: EventBody): void;
  setControl(path: string, value: string | number | boolean): void;
}

const seconds = (clip: ClipRef) => (clip.beats * 60) / clip.bpm;

/** The 8 × 8 pad grid of protocol 1.2 (docs/engine-protocol.md, Pad grid): rows are exclusive, launches land on the clock's boundaries. */
export class MockPads {
  quantize: Quantize = "bar";
  readonly rows: RowMixer[] = PAD_INDICES.map(() => ({ gain: 1, mute: false, filter: 0, cue: false }));
  private readonly pads: Pad[] = Array.from({ length: 64 }, () => ({ state: "empty", clip: null, mode: "loop", follow: true, atBeat: null, passStart: 0 }));

  constructor(private readonly host: PadHost) {}

  private pad(row: PadIndex, column: PadIndex): Pad {
    return this.pads[(row - 1) * 8 + (column - 1)]!;
  }

  private where(row: PadIndex, column: PadIndex) {
    return { row, column };
  }

  state(row: PadIndex, column: PadIndex): ClipState {
    return this.pad(row, column).state;
  }

  /** Throws `pad_busy` for a pad that is queued, playing or stopping. */
  requireIdle(row: PadIndex, column: PadIndex): void {
    const { state } = this.pad(row, column);
    if (state === "queued" || state === "playing" || state === "stopping") throw new Refusal("pad_busy", `Pad ${row}.${column} is ${state}; stop it first.`, this.where(row, column));
  }

  /** Refuses a clip over 120 s or one that would take the pad memory past its budget (replacing a pad counts the new clip only). */
  checkClip(row: PadIndex, column: PadIndex, clip: ClipRef): void {
    const length = seconds(clip);
    if (length > CLIP_MAX_SECONDS) throw new Refusal("invalid_value", `A clip is at most ${CLIP_MAX_SECONDS} s; this one is ${length.toFixed(1)} s.`, this.where(row, column));
    const target = this.pad(row, column);
    const used = this.pads.reduce((sum, pad) => sum + (pad !== target && pad.clip ? 3 * seconds(pad.clip) : 0), 0);
    if (used + 3 * length > PAD_MEMORY_SECONDS) throw new Refusal("pad_memory", "The pad memory is full; unload a pad first.", this.where(row, column));
  }

  /** Puts a decoded clip in a pad (after `clip.load` or `clip.capture`) and reports it `loaded`. */
  place(row: PadIndex, column: PadIndex, clip: ClipRef, mode: LaunchMode, follow: boolean, seq?: number): void {
    Object.assign(this.pad(row, column), { state: "loaded", clip, mode, follow, atBeat: null, passStart: 0 });
    this.report(row, column, seq);
  }

  unload(row: PadIndex, column: PadIndex): void {
    this.requireIdle(row, column);
    const pad = this.pad(row, column);
    if (pad.state === "empty") return;
    Object.assign(pad, { state: "empty", clip: null, atBeat: null });
    this.report(row, column);
  }

  launch(row: PadIndex, column: PadIndex, action: "press" | "release", quantize?: Quantize, boundary?: number): void {
    const pad = this.pad(row, column);
    if (pad.state === "empty") throw new Refusal("pad_empty", `Pad ${row}.${column} has no clip.`, this.where(row, column));
    if (action === "release") {
      if (pad.mode === "gate" && (pad.state === "playing" || pad.state === "queued")) this.toLoaded(row, column);
      return;
    }
    const at = boundary ?? this.host.clock.boundary(quantize ?? this.quantize);
    if (pad.state === "playing" || pad.state === "stopping") {
      if (pad.mode === "oneshot" || pad.mode === "gate") return;
      pad.state = "playing";
      pad.atBeat = at;
      this.report(row, column);
    } else if (pad.state === "loaded") {
      for (const other of PAD_INDICES) if (other !== column && this.pad(row, other).state === "queued") this.toLoaded(row, other);
      pad.state = "queued";
      pad.atBeat = at;
      this.report(row, column);
    }
    this.fireDue();
  }

  /** Launches every loaded pad of a column on one boundary; empty pads leave their row alone. */
  launchColumn(column: PadIndex, quantize?: Quantize): void {
    const at = this.host.clock.boundary(quantize ?? this.quantize);
    for (const row of PAD_INDICES) if (this.pad(row, column).state !== "empty") this.launch(row, column, "press", undefined, at);
  }

  stop(rows: readonly PadIndex[], quantize?: Quantize): void {
    const at = this.host.clock.boundary(quantize ?? this.quantize);
    for (const row of rows) {
      for (const column of PAD_INDICES) {
        const pad = this.pad(row, column);
        if (pad.state === "queued") this.toLoaded(row, column);
        else if (pad.state === "playing") {
          pad.state = "stopping";
          pad.atBeat = at;
          this.report(row, column);
        }
      }
    }
    this.fireDue();
  }

  /** The next clock beat and engine frame at which a pad starts, stops or ends a pass, for the engine to stop its block there. */
  nextChange(): { readonly beat: number; readonly frame: number } {
    let beat = Infinity;
    let frame = Infinity;
    for (const pad of this.pads) {
      if (pad.atBeat !== null) beat = Math.min(beat, pad.atBeat);
      if (pad.state !== "playing" && pad.state !== "stopping") continue;
      if (!pad.clip) continue;
      if (pad.follow) beat = Math.min(beat, pad.passStart + pad.clip.beats);
      else frame = Math.min(frame, pad.passStart + seconds(pad.clip) * this.host.rate);
    }
    return { beat, frame };
  }

  /** Applies whatever is due at the clock's beat and the engine's frame now: starts, restarts and stops on their boundaries, then pass ends. */
  fireDue(): void {
    const beat = this.host.clock.beat;
    for (const row of PAD_INDICES) {
      for (const column of PAD_INDICES) {
        const pad = this.pad(row, column);
        if (pad.atBeat === null || beat < pad.atBeat - EPSILON) continue;
        if (pad.state === "stopping") this.toLoaded(row, column);
        else this.start(row, column, pad.atBeat);
      }
    }
    for (const row of PAD_INDICES) {
      for (const column of PAD_INDICES) {
        const pad = this.pad(row, column);
        if ((pad.state !== "playing" && pad.state !== "stopping") || !pad.clip) continue;
        const span = pad.follow ? pad.clip.beats : seconds(pad.clip) * this.host.rate;
        const now = pad.follow ? beat : this.host.frame();
        if (now - pad.passStart < span - EPSILON) continue;
        if (pad.mode === "loop" || pad.mode === "gate") {
          while (now - pad.passStart >= span - EPSILON) pad.passStart += span;
          this.report(row, column);
        } else this.toLoaded(row, column);
      }
    }
  }

  private start(row: PadIndex, column: PadIndex, at: number): void {
    for (const other of PAD_INDICES) {
      const state = this.pad(row, other).state;
      if (other !== column && (state === "playing" || state === "stopping")) this.toLoaded(row, other);
    }
    const pad = this.pad(row, column);
    pad.state = "playing";
    pad.atBeat = null;
    pad.passStart = pad.follow ? at : this.host.frame();
    this.report(row, column);
  }

  private toLoaded(row: PadIndex, column: PadIndex): void {
    const pad = this.pad(row, column);
    pad.state = "loaded";
    pad.atBeat = null;
    this.report(row, column);
  }

  /** Clip beats into the pass now (playing or stopping pads). */
  private position(pad: Pad): number {
    if (!pad.clip) return 0;
    const into = pad.follow ? this.host.clock.beat - pad.passStart : ((this.host.frame() - pad.passStart) * pad.clip.bpm) / (60 * this.host.rate);
    return Math.max(0, Math.min(pad.clip.beats, Math.round(into * 1e9) / 1e9));
  }

  report(row: PadIndex, column: PadIndex, seq?: number): void {
    const pad = this.pad(row, column);
    this.host.setControl(`clip.${row}.${column}.state`, pad.state);
    const where = { row, column, at_beat: pad.atBeat === null ? null : Math.max(0, pad.atBeat), ...(seq === undefined ? {} : { seq }) };
    if (pad.state === "empty" || !pad.clip) {
      this.host.emit({ event: "clip.state", ...where, state: "empty", mode: null, beats: null, follow_tempo: null, position_beats: null });
      return;
    }
    const sounding = pad.state === "playing" || pad.state === "stopping";
    this.host.emit({
      event: "clip.state", ...where, state: pad.state, mode: pad.mode, beats: pad.clip.beats, follow_tempo: pad.follow, position_beats: sounding ? this.position(pad) : null,
    });
  }

  /** Each row's level, post gain, mute and filter, from what its sounding pad plays. */
  rowPeaks(): { readonly row: PadIndex; readonly peak: Peak }[] {
    return PAD_INDICES.map((row) => {
      const mixer = this.rows[row - 1]!;
      const pad = PAD_INDICES.map((column) => this.pad(row, column)).find((one) => one.state === "playing" || one.state === "stopping");
      if (!pad?.clip || mixer.mute) return { row, peak: [0, 0] as Peak };
      const levels = mockStemLevels(this.position(pad) + row);
      const sum = (levels.voice + levels.drums + levels.bass + levels.rest) * 0.45;
      const gain = (pad.clip.gain_db === undefined ? 1 : 10 ** (pad.clip.gain_db / 20)) * mixer.gain * (1 - Math.abs(mixer.filter) * 0.6);
      const level = Math.min(1.2, sum * gain);
      return { row, peak: [level, level * 0.96] as Peak };
    });
  }
}
