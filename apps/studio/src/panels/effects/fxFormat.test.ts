import { describe, expect, it } from "vitest";
import type { FxParam } from "../../bridge/engine";
import { MOCK_FX_CATALOG } from "../../bridge/mockEngineFx";
import { beatFraction, readParam, stepIndex, stepLabel, stepWire } from "./fxFormat";

const param = (unit: string, index: number): FxParam => MOCK_FX_CATALOG.find((one) => one.id === unit)!.params.find((one) => one.index === index)!;

describe("effect parameter text", () => {
  it("writes beats as musical fractions", () => {
    expect([0.0625, 0.125, 0.25, 0.5, 0.75, 1, 2, 4, 1.5].map(beatFraction)).toEqual(["1/16", "1/8", "1/4", "1/2", "3/4", "1", "2", "4", "3/2"]);
  });

  it("picks steps as the protocol does and puts wire values mid-step", () => {
    expect(stepIndex(6, 0)).toBe(0);
    expect(stepIndex(6, 1)).toBe(5);
    expect(stepIndex(6, 0.5)).toBe(3);
    for (let at = 0; at < 8; at += 1) expect(stepIndex(8, stepWire(at, 8))).toBe(at);
  });

  it("shows a beat-synced step with its length at the tempo", () => {
    const time = param("echo", 1);
    expect(stepLabel(time, 0.25)).toBe("1/4");
    expect(readParam(time, stepWire(2, 6), 120)).toEqual({ text: "1/2 beat", spoken: "1/2 beat, 250 milliseconds", ms: "250 ms" });
    expect(readParam(time, stepWire(5, 6), 125)).toMatchObject({ text: "2 beats", ms: "960 ms" });
    expect(readParam(time, stepWire(5, 6), null).ms).toBeNull();
  });

  it("shows each unit in its own words", () => {
    expect(readParam(param("echo", 2), 0.5, 120).text).toBe("50%");
    expect(readParam(param("flanger", 1), 0, 120).text).toBe("0.05 Hz");
    expect(readParam(param("flanger", 1), 1, 120)).toMatchObject({ text: "5.0 Hz", spoken: "5.0 hertz" });
    expect(readParam(param("bitcrush", 1), 0.5, 120).text).toBe("9 bits");
    expect(readParam(param("bitcrush", 2), 1, 120).text).toBe("32×");
  });
});
