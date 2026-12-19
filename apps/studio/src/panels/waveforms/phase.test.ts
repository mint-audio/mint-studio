import { describe, expect, it } from "vitest";
import { emptySlot, IDLE_TRANSPORT } from "../../state/decks";
import { initialState, type StudioState } from "../../state/studio";
import { phaseFigure, phaseOffset, phaseText, wrapPhase } from "./phase";

const grid = { beats: Array.from({ length: 400 }, (_, at) => at * 0.5), bpm: 120, downbeat_index: 0 };

function state(playing: boolean, master: 1 | 2 = 1): StudioState {
  const base = initialState();
  const deck = (id: 1 | 2) => ({ ...emptySlot(), stage: "ready" as const, grid, transport: { ...IDLE_TRANSPORT, playing, master: id === master, bpm: 120 } });
  return { ...base, decks: { ...base.decks, 1: deck(1), 2: deck(2) } };
}

describe("phase meter", () => {
  it("folds a beat difference into half a beat either way", () => {
    expect(wrapPhase(3.1)).toBeCloseTo(0.1);
    expect(wrapPhase(-2.25)).toBeCloseTo(-0.25);
    expect(wrapPhase(0.5)).toBe(-0.5);
  });

  it("measures a deck against the master deck's beat, and never the master against itself", () => {
    const at = { 1: 10, 2: 10.05 } as Record<number, number>;
    const offset = phaseOffset(state(true), 2, (deck) => at[deck]!);
    expect(offset).toBeCloseTo(0.1);
    expect(phaseOffset(state(true), 1, (deck) => at[deck]!)).toBeNull();
    expect(phaseText(offset!)).toBe("10 % of a beat ahead of the master");
    expect(phaseText(-0.01)).toBe("In phase with the master");
  });

  it("has nothing to show for a paused pair or a deck without a grid", () => {
    expect(phaseOffset(state(false), 2, () => 10)).toBeNull();
    const gridless = state(true);
    expect(phaseOffset({ ...gridless, decks: { ...gridless.decks, 2: { ...gridless.decks[2], grid: null } } }, 2, () => 10)).toBeNull();
  });

  it("writes the lane's figure signed, and 0 % within the in-phase band", () => {
    expect(phaseFigure(0.123)).toBe("+12 %");
    expect(phaseFigure(-0.08)).toBe("−8 %");
    expect(phaseFigure(0.01)).toBe("0 %");
  });
});
