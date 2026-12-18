import { describe, expect, it } from "vitest";
import type { BeatGrid } from "../bridge/engine";
import type { StoredCue } from "../bridge/library";
import { emptySlot, IDLE_TRANSPORT } from "../state/decks";
import {
  BOOTH_BARS, barOf, beatOf, beatTime, boothBars, boothStep, describePosition, endWarningSpans, flagLabel, laneCues, laneGrid, laneWindow, loopHolds, loopSpans,
  memoryCues, nextCue, referenceBpm, regionSpans, remainingSeconds, sectionSpans, shownBeats, snapCue, zoomBy, zoomLabel,
} from "./laneModel";

/** 120 BPM from 0.5 s, 4/4, downbeat at beat 0, 200 analysed beats. */
const GRID: BeatGrid = { beats: Array.from({ length: 200 }, (_, at) => 0.5 + at * 0.5), bpm: 120, downbeat_index: 0, beats_per_bar: 4 };

const stored = (cue: Partial<StoredCue> & Pick<StoredCue, "kind" | "position_ms">): StoredCue => ({
  uid: `cue-${cue.kind}-${cue.index ?? cue.position_ms}`, name: "", colour: null, position_beats: null, loop: null, active_loop: false, ...cue,
});

describe("zoom", () => {
  it("Studio zooms continuously within the registry's 1–256 beats", () => {
    expect(zoomBy(16, Math.SQRT1_2)).toBeCloseTo(11.31, 2);
    expect(zoomBy(1, 0.5)).toBe(1);
    expect(zoomBy(200, 2)).toBe(256);
    expect(zoomLabel(16, false)).toBe("16 beats");
    expect(zoomLabel(11.31, false)).toBe("11.3 beats");
  });

  it("Booth snaps to 4, 8, 16, 32 and 64 bars and steps between them", () => {
    expect(BOOTH_BARS).toEqual([4, 8, 16, 32, 64]);
    expect(boothBars(16)).toBe(4);
    expect(boothBars(40)).toBe(8);
    expect(shownBeats(40, true)).toBe(32);
    expect(boothStep(32, 1)).toBe(64);
    expect(boothStep(32, -1)).toBe(16);
    expect(boothStep(16, -1)).toBeNull();
    expect(boothStep(256, 1)).toBeNull();
    expect(zoomLabel(64, true)).toBe("16 bars");
  });
});

describe("one time scale", () => {
  it("puts the playhead 40 % from the left and shows the same real time on every lane", () => {
    const window = laneWindow(60, 16, 120, 1);
    expect(window.to - window.from).toBeCloseTo(8);
    expect(60 - window.from).toBeCloseTo(3.2);
    // A deck playing 5 % fast covers 5 % more of its track in the same time.
    const faster = laneWindow(60, 16, 120, 1.05);
    expect(faster.to - faster.from).toBeCloseTo(8.4);
  });

  it("takes the master clock's tempo, else the first loaded deck's, else 120", () => {
    expect(referenceBpm(126, [120])).toBe(126);
    expect(referenceBpm(null, [null, 124])).toBe(124);
    expect(referenceBpm(null, [null, null])).toBe(120);
  });
});

describe("beats and bars", () => {
  it("converts between grid beats and track seconds, past the analysed beats too", () => {
    expect(beatTime(GRID, 4)).toBe(2.5);
    expect(beatTime(GRID, 4.5)).toBe(2.75);
    expect(beatTime(GRID, 210)).toBeCloseTo(0.5 + 210 * 0.5);
    expect(beatOf(GRID, 2.75)).toBeCloseTo(4.5);
    expect(beatOf(GRID, 0)).toBeCloseTo(-1);
    expect(barOf(GRID, 9)).toEqual({ bar: 3, beat: 2 });
  });

  it("snaps a dragged cue to the nearest beat only with quantize on", () => {
    expect(snapCue(GRID, 2.6, true)).toBe(2.5);
    expect(snapCue(GRID, 2.6, false)).toBe(2.6);
    expect(snapCue(null, 2.6, true)).toBe(2.6);
  });
});

describe("cues", () => {
  it("names hot cues from the library, cuts names to 12 characters and finds the next one", () => {
    const cues = laneCues({ 1: 10, 3: 40 }, [
      stored({ kind: "hot", index: 3, position_ms: 40_000, name: "Breakdown into the drop", colour: "#ff9f4a" }),
      stored({ kind: "memory", position_ms: 70_000 }),
    ]);
    expect(cues.map(flagLabel)).toEqual(["1", "3 Breakdown i…"]);
    expect(cues[1]!.colour).toBe("#ff9f4a");
    expect(nextCue(cues, 12)?.index).toBe(3);
    expect(nextCue(cues, 41)).toBeNull();
    expect(memoryCues([stored({ kind: "memory", position_ms: 70_000 })])).toEqual([70]);
  });

  it("describes the position, bar and next cue for screen readers", () => {
    const slot = { ...emptySlot(), grid: GRID };
    const cues = laneCues({ 2: 34.5 }, [stored({ kind: "hot", index: 2, position_ms: 34_500, name: "Drop" })]);
    expect(describePosition(slot, 18.5, 240, cues)).toBe("bar 10 of 120, 0:18 of 4:00, next cue 2 “Drop” in 8 bars");
    expect(describePosition({ ...slot, grid: null }, 18.5, 240, [])).toBe("0:18 of 4:00, no cue ahead, no beat grid");
  });
});

describe("spans", () => {
  it("places sections on the analysis grid's beats, and none without a grid", () => {
    const sections = [{ start_beat: 0, beats: 32, kind: "intro" as const, energy: 0.3 }, { start_beat: 32, beats: 64, kind: "drop" as const, energy: 0.9 }];
    expect(sectionSpans(sections, GRID, GRID.beats).map((span) => [span.from, span.to, span.kind])).toEqual([[0.5, 16.5, "intro"], [16.5, 48.5, "drop"]]);
    expect(sectionSpans(sections, null, GRID.beats)).toEqual([]);
  });

  it("draws edit-list regions in source time with their place on the timeline", () => {
    const spans = regionSpans([{ source_beat: 0, beats: 16 }, { source_beat: 64, beats: 32 }], GRID, 1);
    expect(spans).toEqual([{ from: 0.5, to: 8.5, number: 1, current: false }, { from: 32.5, to: 48.5, number: 2, current: true }]);
  });

  it("lists saved loops and the deck's loop, and knows when a loop holds the playhead", () => {
    const transport = { ...IDLE_TRANSPORT, loop: { active: true, startBeat: 8, endBeat: 16 } };
    const slot = { grid: GRID, savedLoops: { 2: { startBeat: 32, startMs: 16_500, beats: 8 } }, transport };
    expect(loopSpans(slot)).toEqual([{ from: 16.5, to: 20.5, index: 2, active: false }, { from: 4.5, to: 8.5, index: null, active: true }]);
    expect(loopHolds(slot, 6)).toBe(true);
    expect(loopHolds(slot, 10)).toBe(false);
  });

  it("hatches the last 30 heard seconds: the track's tail, or the tails of the last edit-list regions", () => {
    const plain = { grid: GRID, edit: null, transport: { ...IDLE_TRANSPORT, tempoRatio: 1 } };
    expect(endWarningSpans(plain, 200)).toEqual([{ from: 170, to: 200 }]);
    const edited = { grid: GRID, edit: { uid: null, name: "Short", regions: [{ source_beat: 0, beats: 64 }, { source_beat: 128, beats: 16 }] }, transport: plain.transport };
    // 30 s at 120 BPM is 60 beats: all 16 of the last region and 44 from the end of the first.
    expect(endWarningSpans(edited, 200)).toEqual([{ from: 64.5, to: 72.5 }, { from: 10.5, to: 32.5 }]);
  });

  it("counts remaining time on the edit-list timeline, divided by the tempo ratio", () => {
    const transport = { ...IDLE_TRANSPORT, tempoRatio: 2, edit: { region: 0, timelineBeat: 40, timelineBeats: 100 } };
    expect(remainingSeconds({ grid: GRID, transport }, 0, 999)).toBe(15);
    expect(remainingSeconds({ grid: GRID, transport: { ...IDLE_TRANSPORT, tempoRatio: 1 } }, 170, 200)).toBe(30);
  });
});

describe("laneGrid", () => {
  const full = (weight = 1) => ({ strip: false, weight });
  const strip = { strip: true, weight: 0 };

  it("stacks each lane's detail over its overview, and collapses empty lanes to 32 px strips without one", () => {
    const grid = laneGrid("stacked", [full(2), strip, full(1)]);
    expect(grid.template).toBe("minmax(0, 2fr) var(--wave-overview) 32px minmax(0, 1fr) var(--wave-overview)");
    expect(grid.rows).toEqual([
      { rail: "1 / span 2", detail: "1", overview: "2", tag: null, strip: false },
      { rail: "3", detail: "3", overview: null, tag: null, strip: true },
      { rail: "4 / span 2", detail: "4", overview: "5", tag: null, strip: false },
    ]);
  });

  it("puts parallel details together and only loaded lanes' overviews below", () => {
    const grid = laneGrid("parallel", [full(), strip, full()]);
    expect(grid.template).toBe("minmax(0, 1fr) 32px minmax(0, 1fr) var(--wave-overview) var(--wave-overview)");
    expect(grid.rows.map((row) => [row.detail, row.overview, row.tag])).toEqual([["1", "4", "4"], ["2", null, null], ["3", "5", "5"]]);
  });

  it("keeps strips at 32 px when no deck has a song, so empty lanes stay one drop row each", () => {
    expect(laneGrid("stacked", [strip, strip]).template).toBe("32px 32px");
  });
});
