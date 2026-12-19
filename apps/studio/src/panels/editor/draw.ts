import type { Section, SectionKind } from "../../bridge/analysis";
import { STEM_NAMES, type StemName } from "../../bridge/engine";
import { alpha, type Palette } from "../../components/palette";
import { drawStems } from "../../components/waveDraw";
import { barTime, type Bars, type SectionSpan, type Span } from "./model";
import type { Wave } from "./useEditorData";

const FULL: Readonly<Record<StemName, number>> = Object.fromEntries(STEM_NAMES.map((stem) => [stem, 1])) as Record<StemName, number>;

export interface Box {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

/** Peak of `lane` over the bins covering seconds `[t0, t1)`, 0–1. */
function peakOver(lane: Uint8Array, binsPerSecond: number, t0: number, t1: number): number {
  const first = Math.max(0, Math.floor(t0 * binsPerSecond));
  const last = Math.min(lane.length - 1, Math.max(first, Math.ceil(t1 * binsPerSecond) - 1));
  let peak = 0;
  for (let bin = first; bin <= last; bin += 1) if (lane[bin]! > peak) peak = lane[bin]!;
  return peak / 255;
}

/**
 * Source seconds `[from, to)` of the waveform into `box`: three-band (low in the bass colour, mid in the drums colour, high in the text
 * colour, back to front) from the mix waveform, or the stacked stems when only those exist.
 */
export function drawWave(ctx: CanvasRenderingContext2D, wave: Wave, palette: Palette, box: Box, from: number, to: number, dim = false): void {
  if (box.w <= 0 || to <= from) return;
  if (wave.state === "stems") {
    ctx.save();
    ctx.beginPath();
    ctx.rect(box.x, box.y, box.w, box.h);
    ctx.clip();
    ctx.translate(box.x, box.y);
    drawStems(ctx, box.w, box.h, wave.data, { from, to }, palette, { gains: FULL, ...(dim ? { played: to } : {}) });
    ctx.restore();
    return;
  }
  if (wave.state !== "mix") return;
  const { detail, binsPerSecond } = wave.data;
  const mid = box.y + box.h / 2;
  const reach = box.h / 2 - 1;
  const perPx = (to - from) / box.w;
  const bands = [
    { lane: detail.low, color: alpha(palette.stems.bass, dim ? 0.35 : 0.9) },
    { lane: detail.mid, color: alpha(palette.stems.drums, dim ? 0.35 : 0.85) },
    { lane: detail.high, color: alpha(palette.text, dim ? 0.3 : 0.8) },
  ];
  for (const band of bands) {
    ctx.fillStyle = band.color;
    for (let x = 0; x < box.w; x += 1) {
      const t0 = from + x * perPx;
      const level = peakOver(band.lane, binsPerSecond, t0, t0 + perPx);
      if (level <= 0) continue;
      const half = Math.max(0.5, level * reach);
      ctx.fillRect(box.x + x, mid - half, 1, half * 2);
    }
  }
}

const SECTION_TONE: Readonly<Record<SectionKind, keyof Palette["stems"] | "accent" | "muted" | "text">> = {
  intro: "muted", outro: "muted", verse: "bass", bridge: "bass", build: "drums", chorus: "accent", drop: "accent", break: "voice", other: "text",
};

export const sectionColor = (palette: Palette, kind: SectionKind): string => {
  const tone = SECTION_TONE[kind];
  return tone === "accent" ? palette.accent : tone === "muted" ? palette.muted : tone === "text" ? palette.text : palette.stems[tone];
};

export const SECTION_LABEL: Readonly<Record<SectionKind, string>> = {
  intro: "Intro", verse: "Verse", build: "Build", chorus: "Chorus", drop: "Drop", break: "Break", bridge: "Bridge", outro: "Outro", other: "Other",
};

/** Canvas labels take the canvas's own CSS font (editor.css: 600 at `--studio-text-xs`), so they stay on the type scale and follow the theme. */
const fontOf = (ctx: CanvasRenderingContext2D) => {
  const style = getComputedStyle(ctx.canvas);
  return `${style.fontWeight || "600"} ${style.fontSize || "12px"} ${style.fontFamily || "sans-serif"}`;
};

/** One section band from x `a` to `b` with its name: the kind is written, never only coloured. */
function drawBand(ctx: CanvasRenderingContext2D, kind: SectionKind, a: number, b: number, palette: Palette, box: Box): void {
  if (b - a < 1) return;
  const color = sectionColor(palette, kind);
  ctx.fillStyle = alpha(color, 0.22);
  ctx.fillRect(a + 0.5, box.y, b - a - 1, box.h);
  ctx.fillStyle = alpha(color, 0.9);
  ctx.fillRect(a + 0.5, box.y, 2, box.h);
  if (b - a > 34) {
    ctx.fillStyle = palette.text;
    ctx.save();
    ctx.beginPath();
    ctx.rect(a, box.y, b - a - 2, box.h);
    ctx.clip();
    ctx.fillText(SECTION_LABEL[kind], a + 6, box.y + box.h / 2 + 0.5);
    ctx.restore();
  }
}

/** Section bands of the source, placed by the grid's beat times. */
export function drawSections(ctx: CanvasRenderingContext2D, sections: readonly Section[], bars: Bars, palette: Palette, box: Box, x: (seconds: number) => number): void {
  ctx.font = fontOf(ctx);
  ctx.textBaseline = "middle";
  for (const section of sections) {
    drawBand(ctx, section.kind, x(bars.beats[section.start_beat] ?? 0), x(bars.beats[Math.min(bars.beats.length - 1, section.start_beat + section.beats)] ?? 0), palette, box);
  }
}

/** Section bands on the edit lane, in timeline bars (`timelineSections`). */
export function drawSectionSpans(ctx: CanvasRenderingContext2D, spans: readonly SectionSpan[], palette: Palette, box: Box, xOf: (bar: number) => number): void {
  ctx.font = fontOf(ctx);
  ctx.textBaseline = "middle";
  for (const span of spans) drawBand(ctx, span.kind, xOf(span.from), xOf(span.to), palette, box);
}

/** A bar number is written this far right of its tick. */
const LABEL_INSET = 3;
/** The least space between one bar number and the next tick's number. */
const LABEL_GAP = 12;

/** Bars a label is written every: the smallest power of two whose span holds `labelPx` (the widest number with its inset and gap). */
function labelStep(pxPerBar: number, labelPx: number): number {
  let step = 1;
  while (step * pxPerBar < labelPx && step < 1024) step *= 2;
  return step;
}

/**
 * Bar lines over `box` and numbered ticks in the ruler strip `ruler`; phrase lines (every 4 bars) are stronger. Numbers are spaced by the
 * widest one as the canvas font measures it, so they never touch, and one that would run past the ruler's right edge is left out.
 */
export function drawBarLines(ctx: CanvasRenderingContext2D, count: number, palette: Palette, ruler: Box, box: Box, xOf: (bar: number) => number, number: (bar: number) => number = (bar) => bar + 1): void {
  const pxPerBar = (xOf(count) - xOf(0)) / Math.max(1, count);
  ctx.font = fontOf(ctx);
  ctx.textBaseline = "middle";
  const widest = Math.max(ctx.measureText(String(number(0))).width, ctx.measureText(String(number(Math.max(0, count - 1)))).width);
  const step = labelStep(pxPerBar, LABEL_INSET + widest + LABEL_GAP);
  for (let bar = 0; bar <= count; bar += 1) {
    const phrase = bar % 4 === 0;
    if (!phrase && pxPerBar < 5) continue;
    const at = Math.round(xOf(bar)) + 0.5;
    ctx.fillStyle = alpha(palette.text, phrase ? 0.22 : 0.08);
    ctx.fillRect(at - 0.5, box.y, 1, box.h);
    const label = String(number(bar));
    const labelled = bar % step === 0 && bar < count && at + LABEL_INSET + ctx.measureText(label).width <= ruler.x + ruler.w;
    ctx.fillStyle = alpha(palette.text, labelled ? 0.5 : phrase ? 0.3 : 0.15);
    ctx.fillRect(at - 0.5, ruler.y + (labelled ? 0 : ruler.h * 0.55), 1, labelled ? ruler.h : ruler.h * 0.45);
    if (labelled) {
      ctx.fillStyle = phrase ? palette.text : palette.muted;
      ctx.fillText(label, at + LABEL_INSET, ruler.y + ruler.h / 2);
    }
  }
}

/** Shades the source bars no region plays. */
export function drawUnused(ctx: CanvasRenderingContext2D, used: readonly boolean[], palette: Palette, box: Box, xOf: (bar: number) => number): void {
  ctx.fillStyle = alpha(palette.bg, 0.62);
  let bar = 0;
  while (bar < used.length) {
    if (used[bar]) {
      bar += 1;
      continue;
    }
    const from = bar;
    while (bar < used.length && !used[bar]) bar += 1;
    ctx.fillRect(xOf(from), box.y, xOf(bar) - xOf(from), box.h);
  }
}

export function drawSpan(ctx: CanvasRenderingContext2D, span: Span, palette: Palette, box: Box, xOf: (bar: number) => number, strength = 1): void {
  const a = xOf(span.from);
  const b = xOf(span.to);
  ctx.fillStyle = alpha(palette.accent, 0.16 * strength);
  ctx.fillRect(a, box.y, b - a, box.h);
  ctx.fillStyle = alpha(palette.accent, 0.9 * strength);
  ctx.fillRect(Math.round(a), box.y, 2, box.h);
  ctx.fillRect(Math.round(b) - 2, box.y, 2, box.h);
}

/** Seconds → x across `box` for a track of `duration` seconds. */
export const timeScale = (box: Box, duration: number) => (seconds: number) => box.x + (seconds / Math.max(1e-6, duration)) * box.w;

export const barScale = (bars: Bars, x: (seconds: number) => number) => (bar: number) => x(barTime(bars, bar));
