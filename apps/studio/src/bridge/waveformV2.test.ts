import { describe, expect, it } from "vitest";
import { encodeWaveformV2, parseWaveformV2 } from "./waveformV2";

const ramp = (bins: number, scale: number) => Array.from({ length: bins }, (_, at) => ((at % 10) / 10) * scale);

describe("waveform data v2", () => {
  it("round-trips a three-band mix file with the contract's overview", () => {
    const bins = 3000;
    const lanes = [ramp(bins, 1), ramp(bins, 0.5), ramp(bins, 0.9), ramp(bins, 0.6), ramp(bins, 0.3)];
    const buffer = encodeWaveformV2("mix", lanes, 48000, 1_440_000);
    expect(buffer.byteLength).toBe(32 + 5 * (3000 + 1024));
    const parsed = parseWaveformV2(buffer);
    if (parsed.kind !== "mix") throw new Error("expected mix");
    expect(parsed).toMatchObject({ detailBins: 3000, overviewBins: 1024, binsPerSecond: 100, sampleRate: 48000, frames: 1_440_000 });
    expect(parsed.detail.low[9]).toBe(Math.round(0.9 * 0.9 * 255));
    expect(parsed.overview.peak[0]).toBe(Math.round(0.1 * 255));
    expect(parsed.overview.peak.length).toBe(1024);
  });

  it("reads a stems file lane by stem", () => {
    const lanes = Array.from({ length: 8 }, (_, at) => ramp(50, (at + 1) / 8));
    const parsed = parseWaveformV2(encodeWaveformV2("stems", lanes, 44100, 22050));
    if (parsed.kind !== "stems") throw new Error("expected stems");
    expect(parsed.overviewBins).toBe(50);
    expect(parsed.detail.rest.rms[9]).toBe(Math.round(0.9 * 255));
    expect(parsed.detail.voice.peak[9]).toBe(Math.round(0.9 * (1 / 8) * 255));
  });

  it("refuses other files with the reason", () => {
    expect(() => parseWaveformV2(new ArrayBuffer(8))).toThrow(/truncated/);
    const wrong = encodeWaveformV2("mix", Array.from({ length: 5 }, () => ramp(10, 1)), 48000, 4800);
    new DataView(wrong).setUint16(4, 1, true);
    expect(() => parseWaveformV2(wrong)).toThrow(/version 1/);
    expect(() => parseWaveformV2(encodeWaveformV2("mix", Array.from({ length: 5 }, () => ramp(10, 1)), 48000, 4800).slice(0, 60))).toThrow(/malformed/);
  });
});
