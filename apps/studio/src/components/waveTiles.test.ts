import { describe, expect, it } from "vitest";
import { STEM_NAMES } from "../bridge/engine";
import { encodeWaveformV2, parseWaveformV2, type MixWaveform, type StemsWaveform } from "../bridge/waveformV2";
import { LaneBudget, TILE_WIDTH, TileCache, type TileContext, type TileSurface } from "../frame/tileCache";
import type { Palette } from "./palette";
import { blitTiles, mixColour, paintOverview, painterFor, sample, tileZoom, waveColours } from "./waveTiles";

const PALETTE: Palette = {
  bg: "rgb(17, 19, 20)", surface: "rgb(25, 29, 32)", elevated: "rgb(37, 43, 46)", line: "rgb(66, 78, 80)", text: "rgb(244, 246, 241)", muted: "rgb(176, 187, 177)",
  accent: "rgb(63, 224, 160)", danger: "rgb(255, 122, 107)",
  stems: { voice: "rgb(63, 224, 160)", drums: "rgb(224, 140, 63)", bass: "rgb(120, 63, 224)", rest: "rgb(176, 187, 177)" },
  cues: ["rgb(63, 224, 160)"], reducedMotion: false,
};

/** A 2D context that records rects per fill colour and every image drawn. */
function recorder() {
  const rects: { colour: string; x: number; y: number; w: number; h: number }[] = [];
  const images: { x: number; w: number }[] = [];
  let fill = "";
  let pending: { x: number; y: number; w: number; h: number }[] = [];
  const context = {
    set fillStyle(value: string) { fill = value; },
    get fillStyle() { return fill; },
    beginPath: () => { pending = []; },
    rect: (x: number, y: number, w: number, h: number) => pending.push({ x, y, w, h }),
    fill: () => { rects.push(...pending.map((rect) => ({ ...rect, colour: fill }))); pending = []; },
    fillRect: (x: number, y: number, w: number, h: number) => rects.push({ x, y, w, h, colour: fill }),
    scale: () => undefined,
    drawImage: (_surface: unknown, x: number, _y: number, w: number) => images.push({ x, w }),
  };
  return { context: context as unknown as TileContext & CanvasRenderingContext2D, rects, images };
}

/** A mix waveform of `seconds` at 100 bins a second: every lane at `level`, the high band silent after half. */
function mix(seconds: number, level = 0.5): MixWaveform {
  const bins = seconds * 100;
  const lane = (value: (bin: number) => number) => Float32Array.from({ length: bins }, (_, bin) => value(bin));
  const flat = lane(() => level);
  return parseWaveformV2(encodeWaveformV2("mix", [flat, flat, flat, flat, lane((bin) => (bin < bins / 2 ? level : 0))], 48000, seconds * 48000)) as MixWaveform;
}

function stems(seconds: number): StemsWaveform {
  const bins = seconds * 100;
  const lanes = STEM_NAMES.flatMap(() => [Float32Array.from({ length: bins }, () => 0.25), Float32Array.from({ length: bins }, () => 0.125)]);
  return parseWaveformV2(encodeWaveformV2("stems", lanes, 48000, seconds * 48000)) as StemsWaveform;
}

describe("sampling", () => {
  it("takes the loudest bin a px covers, and interpolates when a bin spans several px", () => {
    const lane = Uint8Array.from([0, 255, 0, 102]);
    expect(sample(lane, 4, 0, 0, 2)).toBe(1);
    expect(sample(lane, 4, 0, 1, 2)).toBe(0.4);
    expect(sample(lane, 4, 0, 1, 0.5)).toBeCloseTo(0.25);
    expect(sample(lane, 4, 0, 2, 0.5)).toBeCloseTo(0.75);
    expect(sample(lane, 4, 0, 9, 1)).toBe(0);
  });
});

describe("painters", () => {
  const colours = waveColours(PALETTE);

  it("draws three-band low, mid, then high in the bass, drums and text colours, mirrored around the centre and scaled to the track", () => {
    const { context, rects } = recorder();
    painterFor("three-band", mix(20, 0.5), null, colours)!(context, { firstBin: 0, zoom: 1, width: 4, height: 40 });
    expect([...new Set(rects.map((rect) => rect.colour))]).toEqual([PALETTE.stems.bass, PALETTE.stems.drums, PALETTE.text]);
    // The loudest band of the track (0.5) fills the lane.
    const low = rects[0]!;
    expect(low.y).toBeCloseTo(0.5, 1);
    expect(low.h).toBeCloseTo(39, 0);
  });

  it("draws mono as the peak in accent with a darker RMS core", () => {
    const { context, rects } = recorder();
    painterFor("mono", mix(20), null, colours)!(context, { firstBin: 0, zoom: 1, width: 2, height: 40 });
    expect(rects.map((rect) => rect.colour)).toEqual([PALETTE.accent, PALETTE.accent, colours.rms, colours.rms]);
    expect(colours.rms).toBe(mixColour(PALETTE.accent, PALETTE.bg, 0.45));
  });

  it("stacks the four stems outward from the centre and has no painter until the stems exist", () => {
    const { context, rects } = recorder();
    expect(painterFor("stems", mix(20), null, colours)).toBeNull();
    painterFor("stems", null, stems(20), colours)!(context, { firstBin: 0, zoom: 1, width: 1, height: 100 });
    // Bass is nearest the centre line: its upper peak band ends where drums begins.
    const bass = rects.filter((rect) => rect.colour === colours.stems.bass.peak);
    const drums = rects.filter((rect) => rect.colour === colours.stems.drums.peak);
    expect(bass[0]!.y + bass[0]!.h).toBeCloseTo(50, 5);
    expect(drums[0]!.y + drums[0]!.h).toBeCloseTo(bass[0]!.y, 5);
  });

  it("paints an overview from the overview lanes, bottom up", () => {
    const { context, rects } = recorder();
    expect(paintOverview(context, "stems", mix(20), null, colours, 100, 20)).toBe(false);
    expect(paintOverview(context, "three-band", mix(20), null, colours, 100, 20)).toBe(true);
    expect(rects.every((rect) => Math.abs(rect.y + rect.h - 20) < 1e-6)).toBe(true);
  });
});

describe("tiles", () => {
  const fakeSurface = (width: number, height: number) => ({ width, height, getContext: () => recorder().context }) as unknown as TileSurface;

  it("paints at the nearest power of two and scales tiles to the exact zoom", () => {
    expect(tileZoom(0.7)).toBe(0.5);
    expect(tileZoom(3)).toBe(4);
    const cache = new TileCache(1e9, fakeSurface);
    const { context, images } = recorder();
    const key = { trackHash: "a".repeat(64), kind: "mix" as const, modelId: null, colour: "three-band", dpr: 1, theme: 1 };
    const view = { startBin: 100, binsPerPx: 0.7, width: 1000, height: 60, bins: 20_000 };
    const complete = blitTiles(context, cache, key, view, painterFor("three-band", mix(200), null, waveColours(PALETTE))!, new LaneBudget(), () => undefined);
    expect(complete).toBe(true);
    // Tiles of 512 px at 0.5 bins/px cover 256 bins; at 0.7 bins/px each is drawn 365.7 px wide.
    expect(images[0]!.w).toBeCloseTo((TILE_WIDTH * 0.5) / 0.7);
    expect(images[0]!.x).toBeCloseTo(-100 / 0.7);
    expect(images).toHaveLength(4);
  });

  it("paints at most four new tiles per lane per frame and shows the overview where one is missing", () => {
    const cache = new TileCache(1e9, fakeSurface);
    const { context, images } = recorder();
    const key = { trackHash: "b".repeat(64), kind: "mix" as const, modelId: null, colour: "mono", dpr: 1, theme: 1 };
    const view = { startBin: 0, binsPerPx: 1, width: 3000, height: 60, bins: 20_000 };
    const placeholders: number[] = [];
    const paint = painterFor("mono", mix(200), null, waveColours(PALETTE))!;
    expect(blitTiles(context, cache, key, view, paint, new LaneBudget(), (x) => placeholders.push(x))).toBe(false);
    expect(images).toHaveLength(4);
    expect(placeholders).toEqual([2048, 2560]);
    expect(blitTiles(context, cache, key, view, paint, new LaneBudget(), (x) => placeholders.push(x))).toBe(true);
    expect(cache.count).toBe(6);
  });

  it("draws nothing and paints no tile for a lane squeezed to no height or width", () => {
    const created: { width: number; height: number }[] = [];
    const cache = new TileCache(1e9, (width, height) => {
      created.push({ width, height });
      return fakeSurface(width, height);
    });
    const { context, images } = recorder();
    const key = { trackHash: "c".repeat(64), kind: "mix" as const, modelId: null, colour: "mono", dpr: 2, theme: 1 };
    const paint = painterFor("mono", mix(200), null, waveColours(PALETTE))!;
    const placeholders: number[] = [];
    for (const size of [{ width: 800, height: 0 }, { width: 0, height: 60 }]) {
      expect(blitTiles(context, cache, key, { startBin: 0, binsPerPx: 1, bins: 20_000, ...size }, paint, new LaneBudget(), (x) => placeholders.push(x))).toBe(true);
    }
    expect(created).toEqual([]);
    expect(images).toEqual([]);
    expect(placeholders).toEqual([]);
  });
});
