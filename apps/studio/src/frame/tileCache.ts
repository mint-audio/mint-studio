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
