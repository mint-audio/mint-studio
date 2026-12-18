import { describe, expect, it } from "vitest";
import { demoCatalog, sourceTrack } from "./mock/catalog";
import { MockHost } from "./mockHost";

describe("mock host stem prepare", () => {
  const host = () => new MockHost({ latencyMs: 0, splitMs: 0 });

  it("gives a beatless track no grid, so the deck loads gridless", async () => {
    const beatless = demoCatalog().find((entry) => entry.bpm === null)!;
    const prepared = await host().prepareTrack(beatless.plugin_id, sourceTrack(beatless), "job-beatless");
    expect(prepared.beat_grid).toBeNull();
    expect(prepared.grid_trust).toBeNull();
    expect(prepared.duration_seconds).toBe(beatless.durationMs / 1000);
  });

  it("draws a beatless track without drums", async () => {
    const beatless = demoCatalog().find((entry) => entry.bpm === null)!;
    const mock = host();
    const prepared = await mock.prepareTrack(beatless.plugin_id, sourceTrack(beatless), "job-wave");
    const data = await mock.waveform(prepared.stems);
    expect(Math.max(...data.peak.drums)).toBe(0);
    expect(Math.max(...data.peak.rest)).toBeGreaterThan(0);
  });

  it("gives an analysed track its catalog grid and trust", async () => {
    const entry = demoCatalog().find((one) => one.plugin_id === "org.mint.source.local-files" && one.bpm !== null && one.analysed && !one.missing)!;
    const prepared = await host().prepareTrack(entry.plugin_id, sourceTrack(entry), "job-grid");
    expect(prepared.beat_grid).toMatchObject({ bpm: entry.bpm, downbeat_index: 0, beats_per_bar: 4 });
    expect(prepared.beat_grid!.beats[0]).toBeCloseTo(entry.firstBeat, 3);
    expect(prepared.grid_trust).toBe(entry.gridTrust);
  });
});
