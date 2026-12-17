import { describe, expect, it } from "vitest";
import { mockWaveform } from "./mockWaveform";
import { encodeWaveform, parseWaveform } from "./waveform";

const lane = (values: number[]) => ({ peak: values, rms: values.map((v) => v / 2) });

describe("waveform format", () => {
  it("round-trips the bytes the Rust side writes", () => {
    const data = parseWaveform(encodeWaveform(100, { voice: lane([0, 1]), drums: lane([1, 0.5]), bass: lane([0.5, 0.5]), rest: lane([0.25, 0]) }));
    expect(data.bins).toBe(2);
    expect(data.binsPerSecond).toBe(100);
    expect([...data.peak.voice]).toEqual([0, 255]);
    expect([...data.peak.drums]).toEqual([255, 128]);
    expect([...data.rms.bass]).toEqual([64, 64]);
  });

  it("refuses other versions and truncated data", () => {
    const bytes = encodeWaveform(100, { voice: lane([1]), drums: lane([1]), bass: lane([1]), rest: lane([1]) });
    expect(() => parseWaveform(bytes.slice(0, 15))).toThrow(/malformed/);
    new DataView(bytes).setUint32(0, 2, true);
    expect(() => parseWaveform(bytes)).toThrow(/format 2/);
    expect(() => parseWaveform(new ArrayBuffer(4))).toThrow(/truncated/);
  });

  it("the mock song has the length asked for and drums on the beat", () => {
    const data = parseWaveform(mockWaveform("00ff00ff", 60, 120, 0));
    expect(data.bins).toBe(6000);
    // 120 bpm from 0 s: a kick at every half second.
    expect(data.peak.drums[50]!).toBeGreaterThan(data.peak.drums[75]!);
  });
});
