import { describe, expect, it } from "vitest";
import { LaneBudget, TILE_WIDTH, TileCache, TILES_PER_LANE_FRAME, zoomFor, type TileKey, type TileSurface } from "./tileCache";

/** A surface whose 2D context records nothing: the cache's bookkeeping is under test, not pixels. */
const surface = (width: number, height: number) =>
  ({ width, height, getContext: () => ({ scale: () => undefined }) }) as unknown as TileSurface;

const key = (index: number, extra: Partial<TileKey> = {}): TileKey =>
  ({ trackHash: "t", kind: "mix", modelId: null, colour: "bands", zoom: 1, index, dpr: 1, theme: 0, ...extra });

describe("TileCache", () => {
  it("paints a tile once and reuses it", () => {
    const cache = new TileCache(10 ** 9, surface);
    let painted = 0;
    const paint = () => { painted += 1; };
    const budget = new LaneBudget();
    expect(cache.tile(key(0), 100, paint, budget)).not.toBeNull();
    expect(cache.tile(key(0), 100, paint, budget)).not.toBeNull();
    expect(painted).toBe(1);
    expect(cache.tile(key(0, { theme: 1 }), 100, paint, budget)).not.toBeNull();
    expect(painted).toBe(2);
  });

  it("paints at most four new tiles per lane per frame", () => {
    const cache = new TileCache(10 ** 9, surface);
    const budget = new LaneBudget();
    const made = Array.from({ length: 6 }, (_, at) => cache.tile(key(at), 100, () => undefined, budget));
    expect(made.filter(Boolean)).toHaveLength(TILES_PER_LANE_FRAME);
    budget.reset();
    expect(cache.tile(key(5), 100, () => undefined, budget)).not.toBeNull();
  });

  it("evicts the least recently used tiles past the byte budget, and forgets a track", () => {
    const one = TILE_WIDTH * 100 * 4;
    const cache = new TileCache(one * 2, surface);
    const budget = new LaneBudget();
    cache.tile(key(0), 100, () => undefined, budget);
    cache.tile(key(1), 100, () => undefined, budget);
    cache.tile(key(0), 100, () => undefined, budget);
    cache.tile(key(2), 100, () => undefined, budget);
    expect(cache.count).toBe(2);
    expect(cache.size).toBe(one * 2);
    let repainted = false;
    budget.reset();
    cache.tile(key(1), 100, () => { repainted = true; }, budget);
    expect(repainted).toBe(true);
    cache.forget("t");
    expect(cache.count).toBe(0);
  });

  it("zooms in powers of two", () => {
    expect(zoomFor(8, 800, 100)).toBe(1);
    expect(zoomFor(32, 800, 100)).toBe(4);
  });
});
