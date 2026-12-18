import { describe, expect, it } from "vitest";
import type { StemJobEvent } from "./host";
import { MockAnalysis } from "./mock/analysis";
import { demoCatalog, sourceTrack } from "./mock/catalog";
import { MockSetup } from "./mock/setup";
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

  it("announces the mix load after analysis, then serves the stems waveform once the split is done", async () => {
    const beatless = demoCatalog().find((entry) => entry.bpm === null && !entry.hasStems && !entry.missing)!;
    const analysis = new MockAnalysis({ latencyMs: 0, demo: true });
    const mock = new MockHost({ latencyMs: 0, splitMs: 0, analysis });
    const events: StemJobEvent[] = [];
    mock.onStemJob((event) => events.push(event));
    await expect(analysis.waveformStems(beatless.hash, "htdemucs")).rejects.toMatchObject({ code: "stems_not_ready" });
    const prepared = await mock.prepareTrack(beatless.plugin_id, sourceTrack(beatless), "job-wave");
    const analysed = events.find((event) => event.type === "prep.analysed");
    expect(analysed).toMatchObject({ job_id: "job-wave", track_hash: prepared.stems.track_hash, mix: { track_hash: prepared.stems.track_hash }, beat_grid: null });
    expect(events.indexOf(analysed!)).toBeLessThan(events.findIndex((event) => event.type === "stems.done"));
    await expect(analysis.result(prepared.stems.track_hash)).resolves.not.toBeNull();
    const data = await analysis.waveformStems(prepared.stems.track_hash, prepared.stems.model_id);
    expect(Math.max(...data.detail.drums.peak)).toBe(0);
    expect(Math.max(...data.detail.rest.peak)).toBeGreaterThan(0);
  });

  it("fails the split without an installed stem model, after announcing the mix load", async () => {
    const entry = demoCatalog().find((one) => one.plugin_id === "org.mint.source.local-files" && !one.hasStems && !one.missing)!;
    const mock = new MockHost({ latencyMs: 0, splitMs: 0, setup: new MockSetup(0, "not_installed") });
    const events: StemJobEvent[] = [];
    mock.onStemJob((event) => events.push(event));
    await expect(mock.prepareTrack(entry.plugin_id, sourceTrack(entry), "job-first-run")).rejects.toMatchObject({ pluginName: "Stem splitter" });
    expect(events.map((event) => event.type)).toEqual(["prep.stage", "prep.stage", "prep.analysed", "prep.stage", "stems.failed"]);
  });

  it("gives an analysed track its catalog grid and trust", async () => {
    const entry = demoCatalog().find((one) => one.plugin_id === "org.mint.source.local-files" && one.bpm !== null && one.analysed && !one.missing)!;
    const prepared = await host().prepareTrack(entry.plugin_id, sourceTrack(entry), "job-grid");
    expect(prepared.beat_grid).toMatchObject({ bpm: entry.bpm, downbeat_index: 0, beats_per_bar: 4 });
    expect(prepared.beat_grid!.beats[0]).toBeCloseTo(entry.firstBeat, 3);
    expect(prepared.grid_trust).toBe(entry.gridTrust);
  });
});
