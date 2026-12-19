import { STEM_NAMES, type StemName } from "../bridge/engine";
import type { Lane, MixWaveform, StemsWaveform } from "../bridge/waveformV2";
import { TILE_WIDTH, type LaneBudget, type TileCache, type TileContext, type TileKey, type TilePainter } from "../frame/tileCache";
import { alpha, type Palette } from "./palette";

/** How a lane colours its waveform (DESIGN.md, Waveforms: colour modes). */
export type WaveMode = "stems" | "three-band" | "mono";

/** Concrete fills of every mode, derived from the theme's tokens. */
export interface WaveColours {
  readonly low: string;
  readonly mid: string;
  readonly high: string;
  readonly peak: string;
  readonly rms: string;
  readonly stems: Readonly<Record<StemName, { readonly peak: string; readonly rms: string }>>;
  /** The stretched overview shown where a tile is still being painted. */
  readonly placeholder: string;
}

const channels = (color: string): readonly number[] | null => {
  const match = /rgba?\(([^)]+)\)/.exec(color);
  if (!match) return null;
  return match[1]!.split(/[\s,/]+/).filter(Boolean).slice(0, 3).map(Number);
};

/** `a` mixed `amount` (0–1) toward `b`, like CSS `color-mix(in srgb, b amount, a)`; works on the `rgb()` strings of `resolvePalette`. */
export function mixColour(a: string, b: string, amount: number): string {
  const from = channels(a);
  const to = channels(b);
  if (!from || !to) return a;
  const [r, g, bl] = from.map((value, at) => Math.round(value + (to[at]! - value) * amount));
  return `rgb(${r}, ${g}, ${bl})`;
}

export function waveColours(palette: Palette): WaveColours {
  return {
    low: palette.stems.bass,
    mid: palette.stems.drums,
    high: palette.text,
    peak: palette.accent,
    rms: mixColour(palette.accent, palette.bg, 0.45),
    stems: Object.fromEntries(STEM_NAMES.map((stem) => [stem, { peak: alpha(palette.stems[stem], 0.5), rms: palette.stems[stem] }])) as WaveColours["stems"],
    placeholder: alpha(palette.muted, 0.35),
  };
}

/** The level (0–1) of `lane` over px `x` at `zoom` bins per px: the loudest bin it covers, or interpolated when a bin spans several px. */
export function sample(lane: Lane, bins: number, firstBin: number, x: number, zoom: number): number {
  if (zoom >= 1) {
    const from = Math.floor(firstBin + x * zoom);
    if (from >= bins || from + zoom <= 0) return 0;
    const to = Math.min(bins, Math.max(from + 1, Math.floor(firstBin + (x + 1) * zoom)));
    let peak = 0;
    for (let bin = Math.max(0, from); bin < to; bin += 1) if (lane[bin]! > peak) peak = lane[bin]!;
    return peak / 255;
  }
  const at = firstBin + (x + 0.5) * zoom - 0.5;
  if (at < -1 || at >= bins) return 0;
  const low = Math.floor(at);
  const fraction = at - low;
  const a = low >= 0 ? lane[low]! : 0;
  const b = low + 1 < bins ? lane[low + 1]! : 0;
  return (a + (b - a) * fraction) / 255;
}

const loudestMix = new WeakMap<object, Map<string, number>>();

/** The loudest level (0–1) of a mix's lanes over the whole track, from its overview, so every track fills its lane the same way. */
function mixScale(waveform: MixWaveform, lanes: readonly ("peak" | "low" | "mid" | "high")[]): number {
  const known = loudestMix.get(waveform.overview) ?? new Map<string, number>();
  loudestMix.set(waveform.overview, known);
  const id = lanes.join();
  const held = known.get(id);
  if (held !== undefined) return held;
  let most = 1;
  for (const name of lanes) for (const value of waveform.overview[name]) if (value > most) most = value;
  known.set(id, most / 255);
  return most / 255;
}

/** Fills one mirrored column per px from `levels(x)`: `mirror` around the centre, else from the bottom up. */
function fillColumns(context: TileContext, colour: string, width: number, height: number, level: (x: number) => number, mirror: boolean): void {
  const centre = mirror ? height / 2 : height;
  const reach = mirror ? height / 2 - 0.5 : height;
  context.fillStyle = colour;
  context.beginPath();
  for (let x = 0; x < width; x += 1) {
    const size = level(x) * reach;
    if (size > 0.2) context.rect(x, centre - size, 1, mirror ? size * 2 : size);
  }
  context.fill();
}

/** Three-band (`low` bass, `mid` drums, `high` text; drawn back to front low, mid, high). */
export function paintThreeBand(waveform: MixWaveform, colours: WaveColours, mirror = true): TilePainter {
  const { low, mid, high } = waveform.detail;
  const bins = waveform.detailBins;
  const scale = mixScale(waveform, ["low", "mid", "high"]);
  return (context, { firstBin, zoom, width, height }) => {
    for (const [lane, colour] of [[low, colours.low], [mid, colours.mid], [high, colours.high]] as const) {
      fillColumns(context, colour, width, height, (x) => sample(lane, bins, firstBin, x, zoom) / scale, mirror);
    }
  };
}

/** Mono: the peak in `accent`, the RMS core darker over it. */
export function paintMono(waveform: MixWaveform, colours: WaveColours, mirror = true): TilePainter {
  const { peak, rms } = waveform.detail;
  const bins = waveform.detailBins;
  const scale = mixScale(waveform, ["peak"]);
  return (context, { firstBin, zoom, width, height }) => {
    fillColumns(context, colours.peak, width, height, (x) => sample(peak, bins, firstBin, x, zoom) / scale, mirror);
    fillColumns(context, colours.rms, width, height, (x) => sample(rms, bins, firstBin, x, zoom) / scale, mirror);
  };
}

/** Centre-out order of the stacked stems: the low end on the axis, vocal and music outside. */
const STACK: readonly StemName[] = ["bass", "drums", "voice", "rest"];
const loudest = new WeakMap<object, number>();

/** The loudest stacked column of a stems waveform, so every track fills its lane the same way. */
function stackScale(lanes: StemsWaveform["detail"], bins: number): number {
  const known = loudest.get(lanes);
  if (known !== undefined) return known;
  let most = 1;
  for (let bin = 0; bin < bins; bin += 1) {
    let sum = 0;
    for (const stem of STACK) sum += lanes[stem].peak[bin]!;
    if (sum > most) most = sum;
  }
  const scale = most / 255;
  loudest.set(lanes, scale);
  return scale;
}

/** Stems: four layers in the stem colours stacked outward, each a light peak edge around a solid RMS body. */
export function paintStems(waveform: StemsWaveform, colours: WaveColours, mirror = true): TilePainter {
  const lanes = waveform.detail;
  const bins = waveform.detailBins;
  const scale = stackScale(lanes, bins);
  return (context, { firstBin, zoom, width, height }) => {
    const centre = mirror ? height / 2 : height;
    const reach = (mirror ? height / 2 - 0.5 : height) / scale;
    const below = new Float32Array(width);
    for (const stem of STACK) {
      const peaks = new Float32Array(width);
      const cores = new Float32Array(width);
      for (let x = 0; x < width; x += 1) {
        peaks[x] = sample(lanes[stem].peak, bins, firstBin, x, zoom);
        cores[x] = Math.min(peaks[x]!, sample(lanes[stem].rms, bins, firstBin, x, zoom));
      }
      for (const [values, colour] of [[peaks, colours.stems[stem].peak], [cores, colours.stems[stem].rms]] as const) {
        context.fillStyle = colour;
        context.beginPath();
        for (let x = 0; x < width; x += 1) {
          const inner = below[x]! * reach;
          const size = values[x]! * reach;
          if (size < 0.2) continue;
          context.rect(x, centre - inner - size, 1, size);
          if (mirror) context.rect(x, centre + inner, 1, size);
        }
        context.fill();
      }
      for (let x = 0; x < width; x += 1) below[x] = below[x]! + peaks[x]!;
    }
  };
}

/** The painter of a mode, or null when its data is missing (stems before a split). */
export function painterFor(mode: WaveMode, mix: MixWaveform | null, stems: StemsWaveform | null, colours: WaveColours, mirror = true): TilePainter | null {
  if (mode === "stems") return stems ? paintStems(stems, colours, mirror) : null;
  if (!mix) return null;
  return mode === "mono" ? paintMono(mix, colours, mirror) : paintThreeBand(mix, colours, mirror);
}

/** A lane's detail view in waveform bins. */
export interface BinView {
  /** The bin at the left edge (fractional, may be negative before the track starts). */
  readonly startBin: number;
  /** Bins per CSS px; any positive value, tiles are drawn at the nearest power of two and scaled. */
  readonly binsPerPx: number;
  readonly width: number;
  readonly height: number;
  readonly bins: number;
}

/** The power of two of bins per px a lane's tiles are painted at. */
export const tileZoom = (binsPerPx: number): number => 2 ** Math.round(Math.log2(Math.max(1 / 64, binsPerPx)));

/**
 * Blits the tiles covering a lane's view, scaled from their power-of-two zoom to the exact one, painting missing tiles within the lane's
 * budget; a tile still missing shows `placeholder(x, width)` (the overview stretched) instead. Answers whether every tile was there (a
 * lane with no area needs none).
 */
export function blitTiles(
  target: CanvasRenderingContext2D, cache: TileCache, key: Omit<TileKey, "index" | "zoom">, view: BinView, paint: TilePainter, budget: LaneBudget,
  placeholder: (x: number, width: number) => void,
): boolean {
  // A lane squeezed to no height or width shows nothing: a zero-sized tile cannot be drawn (`drawImage` throws on one).
  if (view.height <= 0 || view.width <= 0) return true;
  const zoom = tileZoom(view.binsPerPx);
  const scale = zoom / view.binsPerPx;
  const span = TILE_WIDTH * zoom;
  const first = Math.max(0, Math.floor(view.startBin / span));
  const last = Math.min(Math.ceil(view.bins / span) - 1, Math.floor((view.startBin + view.width * view.binsPerPx) / span));
  let complete = true;
  for (let index = first; index <= last; index += 1) {
    const x = (index * span - view.startBin) / view.binsPerPx;
    const width = TILE_WIDTH * scale;
    const surface = cache.tile({ ...key, zoom, index }, view.height, paint, budget);
    if (surface) target.drawImage(surface, x, 0, width, view.height);
    else {
      complete = false;
      placeholder(Math.max(0, x), Math.min(view.width, x + width) - Math.max(0, x));
    }
  }
  return complete;
}

/** The stretched overview for a span of the detail view: the overview's peak, in `colour`, mirrored. */
export function drawPlaceholder(
  context: CanvasRenderingContext2D, peak: Lane, overviewBins: number, detailBins: number, view: BinView, x: number, width: number, colour: string,
): void {
  const perBin = detailBins / overviewBins;
  context.fillStyle = colour;
  context.beginPath();
  const centre = view.height / 2;
  for (let px = Math.floor(x); px < x + width; px += 1) {
    const bin = Math.floor((view.startBin + px * view.binsPerPx) / perBin);
    if (bin < 0 || bin >= overviewBins) continue;
    const size = (peak[bin]! / 255) * (centre - 0.5);
    context.rect(px, centre - size, 1, size * 2);
  }
  context.fill();
}

/** Paints a whole overview (overview lanes, one side, bottom up) into `context` at `width` × `height`. */
export function paintOverview(context: TileContext, mode: WaveMode, mix: MixWaveform | null, stems: StemsWaveform | null, colours: WaveColours, width: number, height: number): boolean {
  const source = mode === "stems" ? stems : mix;
  if (!source) return false;
  const overview = { ...source, detail: source.overview, detailBins: source.overviewBins } as MixWaveform | StemsWaveform;
  const paint = mode === "stems"
    ? paintStems(overview as StemsWaveform, colours, false)
    : mode === "mono" ? paintMono(overview as MixWaveform, colours, false) : paintThreeBand(overview as MixWaveform, colours, false);
  paint(context, { firstBin: 0, zoom: source.overviewBins / Math.max(1, width), width, height });
  return true;
}
