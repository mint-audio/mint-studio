import type { BeatGrid, StemName } from "../bridge/engine";
import type { WaveformData } from "../bridge/waveform";
import { alpha, type Palette } from "./palette";

/** Center-out order of the stacked bands: the low end sits on the axis, the vocal and music on the outside. */
const STACK: readonly StemName[] = ["bass", "drums", "voice", "rest"];
/** A muted or killed stem stays visible as a ghost, so you can see what you would bring back. */
const GHOST = 0.14;

export interface View {
  /** Track seconds at the left and right edge. */
  readonly from: number;
  readonly to: number;
}

const scales = new WeakMap<WaveformData, number>();

/** The loudest stacked column of the track, so every track fills its lane the same way. */
function scaleOf(data: WaveformData): number {
  let known = scales.get(data);
  if (known !== undefined) return known;
  known = 1;
  for (let bin = 0; bin < data.bins; bin += 1) {
    let sum = 0;
    for (const stem of STACK) sum += data.peak[stem][bin]!;
    if (sum > known) known = sum;
  }
  scales.set(data, known);
  return known;
}

export interface StemDraw {
  /** Effective level per stem, 0 for killed or soloed-out: sets how solid the band is, never its size. */
  readonly gains: Readonly<Record<StemName, number>>;
  /** Track seconds before which the waveform is drawn dimmer (an overview's played part). */
  readonly played?: number;
  /** Draw one side only, from the bottom up (an overview strip). */
  readonly bottomUp?: boolean;
}

/** The stacked stem waveform of `view` across the whole canvas. */
export function drawStems(ctx: CanvasRenderingContext2D, width: number, height: number, data: WaveformData, view: View, palette: Palette, draw: StemDraw): void {
  const span = view.to - view.from;
  if (span <= 0 || width <= 0) return;
  const mid = draw.bottomUp ? height : height / 2;
  const reach = draw.bottomUp ? height : height / 2 - 1;
  const k = reach / scaleOf(data);
  const perPx = span / width;
  const fills = STACK.map((stem) => {
    const solid = Math.max(GHOST, Math.min(1, draw.gains[stem]));
    return { stem, body: alpha(palette.stems[stem], 0.95 * solid), edge: alpha(palette.stems[stem], 0.45 * solid), bodyDim: alpha(palette.stems[stem], 0.38 * solid), edgeDim: alpha(palette.stems[stem], 0.18 * solid) };
  });
  for (let x = 0; x < width; x += 1) {
    const t0 = view.from + x * perPx;
    const first = Math.floor(t0 * data.binsPerSecond);
    const last = Math.max(first, Math.floor((t0 + perPx) * data.binsPerSecond) - 1);
    if (last < 0 || first >= data.bins) continue;
    const lo = Math.max(0, first);
    const hi = Math.min(data.bins - 1, last);
    const dim = draw.played !== undefined && t0 < draw.played;
    let cum = 0;
    for (const fill of fills) {
      let peak = 0;
      let rms = 0;
      const peaks = data.peak[fill.stem];
      const means = data.rms[fill.stem];
      for (let bin = lo; bin <= hi; bin += 1) {
        if (peaks[bin]! > peak) peak = peaks[bin]!;
        if (means[bin]! > rms) rms = means[bin]!;
      }
      if (peak === 0) continue;
      const outer = (cum + peak) * k;
      const inner = cum * k;
      const core = (cum + rms) * k;
      ctx.fillStyle = dim ? fill.edgeDim : fill.edge;
      ctx.fillRect(x, mid - outer, 1, outer - inner);
      if (!draw.bottomUp) ctx.fillRect(x, mid + inner, 1, outer - inner);
      ctx.fillStyle = dim ? fill.bodyDim : fill.body;
      ctx.fillRect(x, mid - core, 1, core - inner);
      if (!draw.bottomUp) ctx.fillRect(x, mid + inner, 1, core - inner);
      cum += peak;
    }
  }
}

/** Seconds of beat `index` of `grid`, extrapolated past the analysed beats at the grid's tempo. */
export function beatSeconds(grid: BeatGrid, index: number): number {
  const beats = grid.beats;
  if (beats.length === 0) return (index * 60) / grid.bpm;
  if (index < 0) return beats[0]! + (index * 60) / grid.bpm;
  if (index < beats.length) return beats[index]!;
  return beats[beats.length - 1]! + ((index - beats.length + 1) * 60) / grid.bpm;
}

/** The (fractional) beat index at track second `seconds`, on the grid's steady tempo from its first beat. */
export function beatAt(grid: BeatGrid, seconds: number): number {
  return ((seconds - (grid.beats[0] ?? 0)) * grid.bpm) / 60;
}

/** Beat lines, stronger bar lines, and numbered phrase lines every four bars. */
export function drawGrid(ctx: CanvasRenderingContext2D, width: number, height: number, grid: BeatGrid, view: View, palette: Palette): void {
  const span = view.to - view.from;
  if (span <= 0 || grid.bpm <= 0) return;
  const perBar = grid.beats_per_bar ?? 4;
  const pxPerBeat = (width / span) * (60 / grid.bpm);
  const first = Math.floor(beatAt(grid, view.from)) - 1;
  const last = Math.ceil(beatAt(grid, view.to)) + 1;
  ctx.font = `600 10px ${getComputedStyle(ctx.canvas).fontFamily || "sans-serif"}`;
  ctx.textBaseline = "top";
  for (let index = Math.max(0, first); index <= last; index += 1) {
    const fromDownbeat = index - grid.downbeat_index;
    const inBar = ((fromDownbeat % perBar) + perBar) % perBar;
    const bar = Math.floor(fromDownbeat / perBar);
    const phrase = inBar === 0 && ((bar % 4) + 4) % 4 === 0;
    if (inBar !== 0 && pxPerBeat < 7) continue;
    if (inBar === 0 && !phrase && pxPerBeat * perBar < 7) continue;
    const x = Math.round(((beatSeconds(grid, index) - view.from) / span) * width) + 0.5;
    if (x < -1 || x > width + 1) continue;
    ctx.fillStyle = phrase ? alpha(palette.text, 0.42) : inBar === 0 ? alpha(palette.text, 0.24) : alpha(palette.text, 0.09);
    ctx.fillRect(x - 0.5, 0, 1, height);
    if (inBar === 0 && pxPerBeat * perBar >= 28 && bar >= 0) {
      ctx.fillStyle = phrase ? alpha(palette.text, 0.75) : alpha(palette.muted, 0.6);
      ctx.fillText(String(bar + 1), x + 3, 3);
    }
  }
}

export function drawLoop(ctx: CanvasRenderingContext2D, width: number, height: number, start: number, end: number, view: View, palette: Palette, active: boolean): void {
  const span = view.to - view.from;
  const a = ((start - view.from) / span) * width;
  const b = ((end - view.from) / span) * width;
  if (b < 0 || a > width) return;
  ctx.fillStyle = alpha(palette.accent, active ? 0.16 : 0.06);
  ctx.fillRect(a, 0, b - a, height);
  ctx.fillStyle = alpha(palette.accent, active ? 0.95 : 0.4);
  ctx.fillRect(Math.round(a), 0, 2, height);
  ctx.fillRect(Math.round(b) - 2, 0, 2, height);
}

/** Hot cue markers: a line and a numbered flag in the cue's color. */
export function drawCues(ctx: CanvasRenderingContext2D, width: number, height: number, cues: Readonly<Record<number, number>>, view: View, palette: Palette, flag = 14): void {
  const span = view.to - view.from;
  ctx.textBaseline = "middle";
  ctx.textAlign = "center";
  ctx.font = `700 ${Math.round(flag * 0.7)}px ${getComputedStyle(ctx.canvas).fontFamily || "sans-serif"}`;
  for (const [key, seconds] of Object.entries(cues)) {
    const index = Number(key);
    const x = Math.round(((seconds - view.from) / span) * width);
    if (x < -flag || x > width + flag) continue;
    const color = palette.cues[(index - 1) % palette.cues.length] ?? palette.accent;
    ctx.fillStyle = alpha(color, 0.85);
    ctx.fillRect(x, 0, 1.5, height);
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.moveTo(x, 0);
    ctx.lineTo(x + flag, 0);
    ctx.lineTo(x + flag, flag * 0.8);
    ctx.lineTo(x + flag * 0.35, flag);
    ctx.lineTo(x, flag);
    ctx.closePath();
    ctx.fill();
    ctx.fillStyle = palette.bg;
    ctx.fillText(String(index), x + flag * 0.55, flag * 0.48);
  }
  ctx.textAlign = "start";
}

/** Sizes a canvas's backing store to its CSS box at the device pixel ratio; returns the CSS size and leaves the context scaled. */
export function fitCanvas(canvas: HTMLCanvasElement): { width: number; height: number; ctx: CanvasRenderingContext2D | null } {
  const ratio = Math.min(2, window.devicePixelRatio || 1);
  const width = canvas.clientWidth;
  const height = canvas.clientHeight;
  const pw = Math.round(width * ratio);
  const ph = Math.round(height * ratio);
  if (canvas.width !== pw || canvas.height !== ph) {
    canvas.width = pw;
    canvas.height = ph;
  }
  const ctx = canvas.getContext("2d");
  ctx?.setTransform(ratio, 0, 0, ratio, 0, 0);
  return { width, height, ctx };
}
