import type { MixWaveform } from "../bridge/waveformV2";

/** Tile width in CSS px (DESIGN.md, Canvas performance). */
export const TILE_WIDTH = 512;
/** The cache's memory budget. */
export const TILE_BUDGET_BYTES = 96 * 1024 * 1024;
/** New tiles one lane may paint per frame; the rest wait for the next frames. */
export const TILES_PER_LANE_FRAME = 4;

/** Everything a tile's pixels depend on. `zoom` is the detail bins per CSS px, a power of two. */
export interface TileKey {
  readonly trackHash: string;
  readonly kind: "mix" | "stems";
  readonly modelId: string | null;
  readonly colour: string;
  readonly zoom: number;
  readonly index: number;
  readonly dpr: number;
  /** Bumped when the theme changes, so tiles in the old colours are never reused. */
  readonly theme: number;
}

export type TileSurface = OffscreenCanvas | HTMLCanvasElement;
export type TileContext = OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D;

const keyOf = (key: TileKey, height: number) =>
  `${key.trackHash}|${key.kind}|${key.modelId ?? ""}|${key.colour}|${key.zoom}|${key.index}|${key.dpr}|${key.theme}|${height}`;

const newSurface = (width: number, height: number): TileSurface => {
  if (typeof OffscreenCanvas !== "undefined") return new OffscreenCanvas(width, height);
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  return canvas;
};

/** Paints one tile: `context` is scaled to CSS px, `width` × `height`; the tile covers detail bins from `firstBin`, `zoom` per px. */
export type TilePainter = (context: TileContext, tile: { readonly firstBin: number; readonly zoom: number; readonly width: number; readonly height: number }) => void;

/** How many new tiles a lane may still paint this frame. */
export class LaneBudget {
  private left = TILES_PER_LANE_FRAME;

  /** Starts a new frame. */
  reset(): void {
    this.left = TILES_PER_LANE_FRAME;
  }

  take(): boolean {
    if (this.left <= 0) return false;
    this.left -= 1;
    return true;
  }
}

/**
 * Waveform tiles drawn once into offscreen canvases and blitted every frame, least recently used first out past the byte budget. A tile
 * missing this frame (over the lane's budget) is simply skipped and appears on a following frame.
 */
export class TileCache {
  private readonly tiles = new Map<string, { readonly surface: TileSurface; readonly bytes: number }>();
  private bytes = 0;

  constructor(
    private readonly budgetBytes = TILE_BUDGET_BYTES,
    private readonly create: (width: number, height: number) => TileSurface = newSurface,
  ) {}

  /** Bytes held now. */
  get size(): number {
    return this.bytes;
  }

  get count(): number {
    return this.tiles.size;
  }

  /** The tile, painting it if the lane's budget allows; null when it must wait. */
  tile(key: TileKey, height: number, paint: TilePainter, budget: LaneBudget): TileSurface | null {
    const id = keyOf(key, height);
    const known = this.tiles.get(id);
    if (known) {
      this.tiles.delete(id);
      this.tiles.set(id, known);
      return known.surface;
    }
    if (!budget.take()) return null;
    const surface = this.create(Math.ceil(TILE_WIDTH * key.dpr), Math.ceil(height * key.dpr));
    const context = surface.getContext("2d") as TileContext | null;
    if (!context) return null;
    context.scale(key.dpr, key.dpr);
    paint(context, { firstBin: key.index * TILE_WIDTH * key.zoom, zoom: key.zoom, width: TILE_WIDTH, height });
    const bytes = surface.width * surface.height * 4;
    this.tiles.set(id, { surface, bytes });
    this.bytes += bytes;
    this.evict();
    return surface;
  }

  /** Drops every tile of a track (re-analysed, or its stems re-split). */
  forget(trackHash: string): void {
    for (const [id, tile] of this.tiles) {
      if (id.startsWith(`${trackHash}|`)) {
        this.tiles.delete(id);
        this.bytes -= tile.bytes;
      }
    }
  }

  clear(): void {
    this.tiles.clear();
    this.bytes = 0;
  }

  private evict(): void {
    for (const [id, tile] of this.tiles) {
      if (this.bytes <= this.budgetBytes) return;
      this.tiles.delete(id);
      this.bytes -= tile.bytes;
    }
  }
}

/** The power-of-two zoom (detail bins per CSS px) nearest to showing `seconds` across `width` px at `binsPerSecond`. */
export function zoomFor(seconds: number, width: number, binsPerSecond: number): number {
  const exact = (seconds * binsPerSecond) / Math.max(1, width);
  return 2 ** Math.round(Math.log2(Math.max(1 / 64, exact)));
}

/**
 * Blits the tiles covering `[startPx, startPx + width)` of a lane (px at `key.zoom`, 0 = the track's first bin) into `target` at `x`,
 * painting missing ones within the lane's budget. Answers whether every tile was there (false: draw again next frame).
 */
export function blitLane(
  target: CanvasRenderingContext2D, cache: TileCache, key: Omit<TileKey, "index">, view: { readonly startPx: number; readonly width: number; readonly height: number; readonly x?: number },
  paint: TilePainter, budget: LaneBudget,
): boolean {
  let complete = true;
  const first = Math.max(0, Math.floor(view.startPx / TILE_WIDTH));
  const last = Math.floor((view.startPx + view.width - 1) / TILE_WIDTH);
  for (let index = first; index <= last; index += 1) {
    const surface = cache.tile({ ...key, index }, view.height, paint, budget);
    if (!surface) {
      complete = false;
      continue;
    }
    target.drawImage(surface, (view.x ?? 0) + index * TILE_WIDTH - view.startPx, 0, TILE_WIDTH, view.height);
  }
  return complete;
}

export interface BandColours {
  readonly low: string;
  readonly mid: string;
  readonly high: string;
}

/**
 * Paints a three-band mix tile (docs/analysis.md, Waveform data v2): per CSS px the bins it covers, low under mid under high, each band's
 * peak mirrored around the centre line, louder bands drawn first so quieter detail stays visible.
 */
export function paintThreeBand(waveform: MixWaveform, colours: BandColours): TilePainter {
  const { low, mid, high } = waveform.detail;
  return (context, { firstBin, zoom, width, height }) => {
    const centre = height / 2;
    const bands = [[low, colours.low], [mid, colours.mid], [high, colours.high]] as const;
    for (const [lane, colour] of bands) {
      context.fillStyle = colour;
      context.beginPath();
      for (let x = 0; x < width; x += 1) {
        const from = Math.floor(firstBin + x * zoom);
        if (from >= waveform.detailBins) break;
        const to = Math.min(waveform.detailBins, Math.max(from + 1, Math.floor(firstBin + (x + 1) * zoom)));
        let peak = 0;
        for (let bin = from; bin < to; bin += 1) peak = Math.max(peak, lane[bin] ?? 0);
        const half = (peak / 255) * centre;
        if (half > 0) context.rect(x, centre - half, 1, half * 2);
      }
      context.fill();
    }
  };
}
