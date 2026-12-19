import { describe, expect, it } from "vitest";
import type { ClockInfo } from "../state/clock";
import { initialState, type Studio, type StudioState } from "../state/studio";
import { barBeatText, liveBarBeat } from "./clockText";

const FREE: ClockInfo = { bpm: 120, beat: 401, bar: 100, barBeat: 1, beatsPerBar: 4, source: "deck", masterDeck: null, pinned: false, epoch: 0 };
const SAMPLE_RATE = 48_000;

/** A studio frozen at `state`: the clock's beat is the one it last sent, deck A sits at `seconds`. */
function studioAt(state: StudioState, seconds: number): Studio {
  return {
    state: { get: () => state },
    liveClockBeat: () => state.clock?.beat ?? null,
    livePosition: () => seconds,
  } as unknown as Studio;
}

function withDeckA(state: StudioState, seconds: number): StudioState {
  return {
    ...state,
    decks: {
      ...state.decks,
      1: {
        ...state.decks[1], stage: "ready",
        // 120 BPM, a beat every 0.5 s from 0.
        grid: { beats: Array.from({ length: 64 }, (_, at) => at * 0.5), bpm: 120, downbeat_index: 0, beats_per_bar: 4 },
        transport: { ...state.decks[1].transport, playing: true, positionFrame: seconds * SAMPLE_RATE, sampleRate: SAMPLE_RATE },
      },
    },
  };
}

describe("liveBarBeat", () => {
  it("counts the master deck's bar as its readouts do, not the clock's bars since engine start", () => {
    // 5.25 s is beat 10: bar 3, beat 3. The clock has counted 100 bars since start.
    const state = withDeckA({ ...initialState(), clock: { ...FREE, masterDeck: 1 } }, 5.25);
    const position = liveBarBeat(studioAt(state, 5.25));
    expect(position).toEqual({ bar: 3, beat: 3 });
    expect(barBeatText(position)).toBe("3.3");
  });

  it("keeps only the beat in the bar while the clock runs free, so no bar number counts from engine start", () => {
    const state = withDeckA({ ...initialState(), clock: FREE }, 5.25);
    const position = liveBarBeat(studioAt(state, 5.25));
    expect(position).toEqual({ bar: null, beat: 2 });
    expect(barBeatText(position)).toBe("–.–");
  });

  it("falls back to the playing master deck's grid on an engine without the clock", () => {
    const state = withDeckA(initialState(), 2.25);
    expect(barBeatText(liveBarBeat(studioAt(state, 2.25)))).toBe("2.1");
  });
});
