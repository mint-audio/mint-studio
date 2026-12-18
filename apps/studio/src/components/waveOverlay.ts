import type { BeatGrid } from "../bridge/engine";
import { alpha, type Palette } from "./palette";

/** The track seconds a canvas shows, left edge to right edge. */
export interface SecondsView {
  readonly from: number;
  readonly to: number;
  readonly width: number;
  readonly height: number;
}

export const xOf = (view: SecondsView, seconds: number): number => ((seconds - view.from) / (view.to - view.from)) * view.width;

const families = new WeakMap<object, string>();
/** The canvas's font, its family read once per canvas (a style read inside the frame loop would force a style recalculation). */
const fontOf = (context: CanvasRenderingContext2D, size: number, weight = 600) => {
  let family = families.get(context.canvas);
  if (family === undefined) {
    family = (context.canvas instanceof HTMLCanvasElement ? getComputedStyle(context.canvas).fontFamily : "") || "sans-serif";
    families.set(context.canvas, family);
  }
  return `${weight} ${size}px ${family}`;
};

/** A beat line the grid would draw: its x, and whether it starts a bar or a phrase (four bars). */
export interface GridLine {
  readonly x: number;
  readonly bar: number;
  readonly kind: "beat" | "bar" | "phrase";
}

/**
 * The beat, bar and phrase lines of `view`, thinned by zoom: beats only when 6 px apart, bars when 6 px apart, phrases always. Bars count
 * from 1 at the grid's downbeat.
 */
export function gridLines(grid: BeatGrid, view: SecondsView, beatTime: (beat: number) => number, beatOf: (seconds: number) => number): readonly GridLine[] {
  const span = view.to - view.from;
  if (span <= 0 || grid.bpm <= 0) return [];
  const perBar = grid.beats_per_bar ?? 4;
  const pxPerBeat = (view.width / span) * (60 / grid.bpm);
  const first = Math.max(0, Math.floor(beatOf(view.from)) - 1);
  const last = Math.ceil(beatOf(view.to)) + 1;
  const lines: GridLine[] = [];
  for (let beat = first; beat <= last; beat += 1) {
    const fromDownbeat = beat - grid.downbeat_index;
    const inBar = ((fromDownbeat % perBar) + perBar) % perBar;
    const bar = Math.floor(fromDownbeat / perBar) + 1;
    const kind = inBar !== 0 ? "beat" : (((bar - 1) % 4) + 4) % 4 === 0 ? "phrase" : "bar";
    if (kind === "beat" && pxPerBeat < 6) continue;
    if (kind === "bar" && pxPerBeat * perBar < 6) continue;
    const x = Math.round(xOf(view, beatTime(beat))) + 0.5;
    if (x < -1 || x > view.width + 1) continue;
    lines.push({ x, bar, kind });
  }
  return lines;
}

/**
 * Beat lines, stronger bar lines, strongest phrase lines (2 px), all full height so a kick can be checked against them at 1 ms steps; bar
 * numbers along the bottom on a dark plate (DESIGN.md: downbeat numbers every 4 bars at zoom), every bar when bars are wide, every 16 when
 * zoomed far out. `labelPx` is the numbers' size (at least the `sm` text size).
 */
export function drawGrid(context: CanvasRenderingContext2D, lines: readonly GridLine[], view: SecondsView, palette: Palette, pxPerBar: number, labelPx: number): void {
  const beat = alpha(palette.text, 0.2);
  const bar = alpha(palette.text, 0.55);
  const phrase = alpha(palette.text, 0.85);
  for (const line of lines) {
    context.fillStyle = line.kind === "phrase" ? phrase : line.kind === "bar" ? bar : beat;
    if (line.kind === "phrase") context.fillRect(line.x - 1, 0, 2, view.height);
    else context.fillRect(line.x - 0.5, 0, 1, view.height);
  }
  if (view.height < labelPx + 8) return;
  context.font = fontOf(context, labelPx, 700);
  context.textBaseline = "bottom";
  context.textAlign = "left";
  const every = pxPerBar >= labelPx * 3.5 ? 1 : pxPerBar * 4 >= labelPx * 3 ? 4 : 16;
  const plate = alpha(palette.bg, 0.78);
  for (const line of lines) {
    if (line.kind === "beat" || line.bar < 1 || (line.bar - 1) % every !== 0) continue;
    const text = String(line.bar);
    const width = context.measureText(text).width + 6;
    context.fillStyle = plate;
    context.fillRect(line.x + 1, view.height - labelPx - 4, width, labelPx + 4);
    context.fillStyle = line.kind === "phrase" ? palette.text : alpha(palette.text, 0.8);
    context.fillText(text, line.x + 4, view.height - 2);
  }
}

/** A shaded span (loops, saved loops, edit-list regions) with edges and an optional label at the top left. */
export function drawSpan(
  context: CanvasRenderingContext2D, view: SecondsView, from: number, to: number, colour: string,
  style: { readonly fill: number; readonly edge: number; readonly label?: string; readonly dashed?: boolean; readonly labelAt?: "top" | "bottom" }, palette: Palette,
): void {
  const a = xOf(view, from);
  const b = xOf(view, to);
  if (b < 0 || a > view.width) return;
  context.fillStyle = alpha(colour, style.fill);
  context.fillRect(a, 0, b - a, view.height);
  context.fillStyle = alpha(colour, style.edge);
  if (style.dashed) {
    for (let y = 0; y < view.height; y += 6) {
      context.fillRect(Math.round(a), y, 1, 3);
      context.fillRect(Math.round(b) - 1, y, 1, 3);
    }
  } else {
    context.fillRect(Math.round(a), 0, 2, view.height);
    context.fillRect(Math.round(b) - 2, 0, 2, view.height);
  }
  if (style.label && b - a > 18) {
    context.font = fontOf(context, 10, 700);
    context.textAlign = "left";
    const top = style.labelAt !== "bottom";
    context.textBaseline = top ? "top" : "bottom";
    const width = context.measureText(style.label).width + 6;
    const x = Math.max(a + 3, 2);
    const y = top ? 2 : view.height - 2;
    context.fillStyle = alpha(colour, 0.9);
    context.fillRect(x - 1, top ? y - 1 : y - 12, width, 13);
    context.fillStyle = mixedInk(colour, palette);
    context.fillText(style.label, x + 2, y);
  }
}

/** Text on a coloured label: the theme's `bg` on light fills, its `text` on dark ones, so a user's cue colour stays readable. */
export function mixedInk(colour: string, palette: Palette): string {
  const match = /rgba?\(([^)]+)\)|#([0-9a-f]{6})/i.exec(colour);
  let rgb = [0, 0, 0];
  if (match?.[1]) rgb = match[1].split(/[\s,/]+/).filter(Boolean).slice(0, 3).map(Number);
  else if (match?.[2]) rgb = [0, 2, 4].map((at) => parseInt(match[2]!.slice(at, at + 2), 16));
  const [r, g, b] = rgb.map((value) => {
    const c = value / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b! > 0.25 ? palette.bg : palette.text;
}

/** Where a drawn hot cue flag is, for dragging it. */
export interface FlagBox {
  readonly index: number;
  readonly x: number;
  readonly width: number;
  readonly height: number;
}

export interface FlagCue {
  readonly index: number;
  readonly seconds: number;
  readonly label: string;
  readonly colour: string;
}

/** Hot cues: a line through the lane and a labelled flag at the top (index and name). Answers each flag's box. */
export function drawFlags(context: CanvasRenderingContext2D, view: SecondsView, cues: readonly FlagCue[], flagHeight: number, palette: Palette): readonly FlagBox[] {
  const boxes: FlagBox[] = [];
  context.font = fontOf(context, Math.round(flagHeight * 0.68), 700);
  context.textBaseline = "middle";
  context.textAlign = "left";
  for (const cue of cues) {
    const x = Math.round(xOf(view, cue.seconds));
    const width = Math.ceil(context.measureText(cue.label).width) + 10;
    if (x + width < 0 || x > view.width) continue;
    context.fillStyle = alpha(cue.colour, 0.9);
    context.fillRect(x, 0, 2, view.height);
    context.fillStyle = cue.colour;
    context.beginPath();
    context.moveTo(x, 0);
    context.lineTo(x + width, 0);
    context.lineTo(x + width, flagHeight - 3);
    context.lineTo(x + width - 3, flagHeight);
    context.lineTo(x, flagHeight);
    context.closePath();
    context.fill();
    context.fillStyle = mixedInk(cue.colour, palette);
    context.fillText(cue.label, x + 5, flagHeight / 2 + 0.5);
    boxes.push({ index: cue.index, x, width, height: flagHeight });
  }
  return boxes;
}

/** Memory cues and the cue point: small triangles on the bottom edge. */
export function drawTriangles(context: CanvasRenderingContext2D, view: SecondsView, positions: readonly number[], colour: string, size: number): void {
  context.fillStyle = colour;
  for (const seconds of positions) {
    const x = Math.round(xOf(view, seconds));
    if (x < -size || x > view.width + size) continue;
    context.beginPath();
    context.moveTo(x - size, view.height);
    context.lineTo(x + size, view.height);
    context.lineTo(x, view.height - size * 1.4);
    context.closePath();
    context.fill();
  }
}

/** The playhead: a 2 px line in `accent` over a dark keyline, so it reads on any waveform (critical contrast in Booth). */
export function drawPlayhead(context: CanvasRenderingContext2D, x: number, height: number, palette: Palette): void {
  const at = Math.round(x);
  context.fillStyle = alpha(palette.bg, 0.85);
  context.fillRect(at - 2, 0, 5, height);
  context.fillStyle = palette.accent;
  context.fillRect(at - 1, 0, 2, height);
  context.beginPath();
  context.moveTo(at - 5, 0);
  context.lineTo(at + 5, 0);
  context.lineTo(at, 6);
  context.closePath();
  context.fill();
}

/** The slip shadow playhead: a dashed line in `text`, with a hollow cap, where playback continues when the held action ends. */
export function drawGhost(context: CanvasRenderingContext2D, x: number, height: number, palette: Palette): void {
  const at = Math.round(x);
  context.fillStyle = alpha(palette.text, 0.75);
  for (let y = 0; y < height; y += 6) context.fillRect(at - 0.5, y, 1.5, 3);
  context.strokeStyle = alpha(palette.text, 0.9);
  context.lineWidth = 1.5;
  context.beginPath();
  context.moveTo(at - 4, height - 0.75);
  context.lineTo(at + 4, height - 0.75);
  context.lineTo(at, height - 7);
  context.closePath();
  context.stroke();
}

/** Diagonal hatching over a span (the overview's end warning). */
export function drawHatch(context: CanvasRenderingContext2D, from: number, to: number, height: number, colour: string): void {
  if (to <= from) return;
  context.save();
  context.beginPath();
  context.rect(from, 0, to - from, height);
  context.clip();
  context.strokeStyle = colour;
  context.lineWidth = 1.5;
  context.beginPath();
  for (let x = from - height; x < to; x += 5) {
    context.moveTo(x, height);
    context.lineTo(x + height, 0);
  }
  context.stroke();
  context.restore();
}

export interface SectionBlock {
  readonly from: number;
  readonly to: number;
  readonly label: string;
  /** 0–1. */
  readonly energy: number;
}

/**
 * The sections strip: one block per section filled with `accent` by energy (15–35 %, the low half of DESIGN.md's 15–60 % so the waveform
 * stays the loudest thing in the lane), its kind as text or its first letter.
 */
export function drawSections(context: CanvasRenderingContext2D, view: SecondsView, blocks: readonly SectionBlock[], palette: Palette): void {
  context.font = fontOf(context, Math.min(10, view.height - 3), 700);
  context.textBaseline = "middle";
  context.textAlign = "left";
  for (const block of blocks) {
    const a = Math.round(xOf(view, block.from));
    const b = Math.round(xOf(view, block.to));
    if (b < 0 || a > view.width || b - a < 1) continue;
    context.fillStyle = alpha(palette.accent, 0.15 + Math.max(0, Math.min(1, block.energy)) * 0.2);
    context.fillRect(a, 0, b - a - 1, view.height);
    const room = b - a - 6;
    const full = context.measureText(block.label).width;
    const text = full <= room ? block.label : context.measureText(block.label[0]!).width <= room ? block.label[0]! : "";
    if (!text) continue;
    context.fillStyle = palette.text;
    context.fillText(text, a + 3, view.height / 2 + 0.5);
  }
}
