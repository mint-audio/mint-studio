import { describe, expect, it } from "vitest";
import type { BeatGrid } from "../../bridge/engine";
import {
  barsOf, blocksOf, extendIntro, extendOutro, insertSource, lengthSeconds, MAX_REGIONS, move, moveTo, regionsOf, remove, removeSource, repeat, sourceSpans,
  split, totalBars, trim, unchanged, wholeTrack, type Block, type Outcome,
} from "./model";
import { stepSelection } from "./selection";

/** 33 beats at 120 BPM from 0.5 s: 8 whole bars of 4 from the downbeat at beat 0. */
const GRID: BeatGrid = { beats: Array.from({ length: 33 }, (_, at) => 0.5 + at * 0.5), bpm: 120, downbeat_index: 0, beats_per_bar: 4 };
const bars = barsOf(GRID)!;

const blocks = (outcome: Outcome): readonly Block[] => {
  if (!outcome.ok) throw new Error(outcome.reason);
  return outcome.blocks;
};

describe("track editor model", () => {
  it("counts whole bars from the first downbeat and maps regions both ways", () => {
    expect(bars).toMatchObject({ first: 0, perBar: 4, count: 8 });
    expect(barsOf({ ...GRID, downbeat_index: 6 })).toMatchObject({ first: 2, count: 7 });
    const list = [{ start: 2, bars: 2 }, { start: 0, bars: 1 }];
    expect(regionsOf(list, bars)).toEqual([{ source_beat: 8, beats: 8 }, { source_beat: 0, beats: 4 }]);
    expect(blocksOf(regionsOf(list, bars), bars)).toEqual(list);
    expect(lengthSeconds(list, bars)).toBeCloseTo(6);
  });

  it("refuses stored regions that do not fit the grid, saying why", () => {
    expect(blocksOf([{ source_beat: 2, beats: 4 }], bars)).toMatch(/not whole bars/);
    expect(blocksOf([{ source_beat: 28, beats: 8 }], bars)).toMatch(/past the end/);
    expect(blocksOf([], bars)).toMatch(/1 to 512/);
  });

  it("splits, cuts, duplicates and repeats whole bars", () => {
    const whole = wholeTrack(bars);
    const halves = blocks(split(whole, 4));
    expect(halves).toEqual([{ start: 0, bars: 4 }, { start: 4, bars: 4 }]);
    expect(split(halves, 4)).toEqual({ ok: false, reason: expect.stringMatching(/boundary/) });
    expect(blocks(remove(halves, { from: 2, to: 6 }))).toEqual([{ start: 0, bars: 2 }, { start: 6, bars: 2 }]);
    const twice = repeat(halves, { from: 0, to: 4 }, 1);
    expect(twice).toMatchObject({ ok: true, selection: { from: 4, to: 8 }, message: "Duplicated bars 1 to 4; 3 regions, 12 bars." });
    expect(totalBars(blocks(repeat(halves, { from: 4, to: 8 }, 3)))).toBe(20);
    expect(remove(whole, { from: 0, to: 8 })).toMatchObject({ ok: false });
  });

  it("extends the intro and outro, moves and trims regions", () => {
    const whole = wholeTrack(bars);
    expect(blocks(extendIntro(whole, 2))).toEqual([{ start: 0, bars: 2 }, { start: 0, bars: 2 }, { start: 2, bars: 6 }]);
    expect(blocks(extendOutro(whole, 2))).toEqual([{ start: 0, bars: 6 }, { start: 6, bars: 2 }, { start: 6, bars: 2 }]);
    const list = [{ start: 0, bars: 2 }, { start: 4, bars: 2 }];
    expect(blocks(move(list, 0, 1))).toEqual([{ start: 4, bars: 2 }, { start: 0, bars: 2 }]);
    expect(move(list, 0, -1)).toMatchObject({ ok: false, reason: "This region is already first." });
    expect(blocks(moveTo([...list, { start: 7, bars: 1 }], 2, 0))[0]).toEqual({ start: 7, bars: 1 });
    expect(blocks(trim(list, 1, "start", -1, bars))[1]).toEqual({ start: 3, bars: 3 });
    expect(blocks(trim(list, 1, "end", 2, bars))[1]).toEqual({ start: 4, bars: 4 });
    expect(trim(list, 1, "end", 3, bars)).toMatchObject({ ok: false, reason: "The region already ends at the last bar." });
    expect(trim(list, 0, "start", 2, bars)).toMatchObject({ ok: false, reason: "A region keeps at least one bar." });
  });

  it("inserts source bars at the cursor and keeps the engine's region limit", () => {
    expect(blocks(insertSource([{ start: 0, bars: 4 }], 2, { from: 6, to: 8 }))).toEqual([{ start: 0, bars: 2 }, { start: 6, bars: 2 }, { start: 2, bars: 2 }]);
    const many = Array.from({ length: MAX_REGIONS }, () => ({ start: 0, bars: 1 }));
    expect(repeat(many, { from: 0, to: 1 }, 1)).toMatchObject({ ok: false, reason: expect.stringMatching(/at most 512/) });
  });

  it("maps source bars to where they play and removes them there, not the region at the cursor", () => {
    const extended = blocks(extendIntro(wholeTrack(bars), 2));
    expect(sourceSpans(extended, { from: 4, to: 6 })).toEqual([{ from: 6, to: 8 }]);
    expect(sourceSpans(extended, { from: 1, to: 3 })).toEqual([{ from: 1, to: 2 }, { from: 3, to: 5 }]);
    expect(removeSource(extended, { from: 4, to: 6 })).toMatchObject({
      ok: true, blocks: [{ start: 0, bars: 2 }, { start: 0, bars: 2 }, { start: 2, bars: 2 }, { start: 6, bars: 2 }], cursor: 6,
      message: "Removed source bars 5 to 6 (timeline bars 7 to 8); 4 regions, 8 bars.",
    });
    expect(blocks(removeSource(extended, { from: 0, to: 1 }))).toEqual([{ start: 1, bars: 1 }, { start: 1, bars: 1 }, { start: 2, bars: 6 }]);
    expect(removeSource([{ start: 0, bars: 4 }], { from: 5, to: 7 })).toMatchObject({ ok: false, reason: expect.stringMatching(/not in the edit/) });
  });

  it("tells an edit that plays the whole track once from one that changes it", () => {
    expect(unchanged(wholeTrack(bars), bars)).toBe(true);
    expect(unchanged(blocks(split(wholeTrack(bars), 3)), bars)).toBe(true);
    expect(unchanged(blocks(extendIntro(wholeTrack(bars), 2)), bars)).toBe(false);
    expect(unchanged([{ start: 0, bars: 7 }], bars)).toBe(false);
  });

  it("extends a selection from its anchor and collapses it when the ends meet", () => {
    expect(stepSelection(4, null, 5)).toEqual({ from: 4, to: 5 });
    expect(stepSelection(5, { from: 4, to: 5 }, 6)).toEqual({ from: 4, to: 6 });
    expect(stepSelection(5, { from: 4, to: 5 }, 4)).toBeNull();
    expect(stepSelection(4, { from: 4, to: 6 }, 3)).toEqual({ from: 3, to: 6 });
  });
});
