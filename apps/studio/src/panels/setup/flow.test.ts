import { afterEach, describe, expect, it, vi } from "vitest";
import type { AnalysisBridge, AnalysisEvent } from "../../bridge/analysis";
import type { ControlResponse } from "../../bridge/control";
import { MockLibrary } from "../../bridge/mock/library";
import { MockSetup } from "../../bridge/mock/setup";
import { MockSystem } from "../../bridge/mock/system";
import { MockHost } from "../../bridge/mockHost";
import type { Commands } from "../../commands/executor";
import { memoryDocuments, testServices } from "../../testServices";
import { firstRunNeedsSetup } from "./firstRun";
import { measuredSecondsPerSong, readProgress, SetupFlow, type SetupFlowState } from "./flow";
import { stepStatus } from "./SetupPanel";
import { speedWords, splitSentence } from "./words";

const settle = () => new Promise((done) => setTimeout(done, 0));
async function until(check: () => boolean, tries = 200): Promise<void> {
  for (let at = 0; at < tries && !check(); at += 1) await settle();
  expect(check()).toBe(true);
}

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function services() {
  const all = testServices();
  all.commands.start();
  disposers.push(all.dispose);
  const flow = new SetupFlow(all);
  disposers.push(() => flow.dispose());
  return { all, flow };
}

describe("Setup progress", () => {
  it("lets the live facts beat a saved done mark after a reload", () => {
    const { flow } = services();
    const base = flow.state.get();
    const marked: SetupFlowState = { ...base, progress: { ...base.progress, marks: { analysis: "done", controller: "done" } } };
    const facts = (unanalysed: number, controller: boolean): SetupFlowState => ({ ...marked, facts: { folders: 1, songs: 1229, unanalysed, controller } });
    expect(stepStatus("analysis", facts(1229, true), true)).toEqual({ text: "1,229 to analyse", tone: "todo" });
    expect(stepStatus("controller", facts(0, false), true).tone).toBe("todo");
    expect(stepStatus("analysis", facts(0, true), true)).toEqual({ text: "Done", tone: "done" });
    expect(stepStatus("controller", facts(0, true), true)).toEqual({ text: "Done", tone: "done" });
  });

  it("reads stored progress leniently and drops what it does not know", () => {
    expect(readProgress(JSON.stringify({ v: 1, marks: { output: "done", music: "maybe", nope: "done" }, current: "stems", dismissed: true })))
      .toEqual({ marks: { output: "done" }, current: "stems", dismissed: true, secondsPerSong: null });
    expect(readProgress(JSON.stringify({ v: 1, current: "elsewhere", seconds_per_song: -3 }))).toEqual({ marks: {}, current: "output", dismissed: false, secondsPerSong: null });
    expect(readProgress(JSON.stringify({ v: 1, seconds_per_song: 2.5 })).secondsPerSong).toBe(2.5);
    expect(() => readProgress(JSON.stringify({ v: 2 }))).toThrow();
  });

  it("marks a step, moves to the next unmarked one, and keeps the marks across a restart", async () => {
    const { all, flow } = services();
    await until(() => flow.state.get().loaded);
    flow.mark("output", "skipped");
    expect(flow.state.get().progress.current).toBe("music");
    flow.mark("music", "done");
    flow.dismiss();
    await settle();
    const again = new SetupFlow(all);
    disposers.push(() => again.dispose());
    await until(() => again.state.get().loaded);
    expect(again.state.get().progress).toEqual({ marks: { output: "skipped", music: "done" }, current: "stems", dismissed: true, secondsPerSong: null });
  });

  it("only ever moves forward: past the last unmarked step it goes to the next one, never back to step 1", async () => {
    const { flow } = services();
    await until(() => flow.state.get().loaded);
    flow.mark("analysis", "done");
    flow.mark("controller", "done");
    flow.go("stems");
    flow.mark("stems", "skipped");
    expect(flow.state.get().progress.current).toBe("analysis");
    flow.mark("controller", "skipped");
    expect(flow.state.get().progress.current).toBe("controller");
  });

  it("finishes: marks what is visibly done as done, leaves a running step unmarked, skips the rest and answers the skipped steps", async () => {
    const { flow } = services();
    await until(() => flow.state.get().loaded);
    flow.mark("output", "done");
    const skipped = flow.finish("skipped", (step) => (step === "stems" ? "done" : step === "analysis" ? "working" : "open"));
    expect(skipped).toEqual(["music"]);
    expect(flow.state.get().progress).toMatchObject({ marks: { output: "done", music: "skipped", stems: "done", controller: "skipped" }, dismissed: true });
    expect(flow.state.get().progress.marks.analysis).toBeUndefined();
  });

  it("reads the real state behind the steps: shared folders, songs left to analyse and a controller with a mapping", async () => {
    const { all, flow } = services();
    await until(() => flow.state.get().facts.folders !== null && flow.state.get().facts.unanalysed !== null && flow.state.get().facts.controller !== null);
    const before = flow.state.get().facts;
    expect(before.songs).toBeGreaterThanOrEqual(0);
    // A folder shared from anywhere (Plugins, the CLI) counts once the host says the plugins changed.
    await all.host.grantFolder("org.mint.source.local-files");
    await until(() => flow.state.get().facts.folders === (before.folders ?? 0) + 1);
    // Pinning a mapping sets the controller step up.
    await all.host.hardware.pin("Mock Controller 1", "org.mint.mapping.generic-2ch");
    await flow.refreshController();
    expect(flow.state.get().facts.controller).toBe(true);
  });

  it("measures the batch's pace only once a few songs finished", () => {
    const batch = { phase: "running" as const, force: false, total: 10, done: 2, failures: [], stage: null, error: null, since: { at: 1000, done: 0 } };
    expect(measuredSecondsPerSong(batch, 9000)).toBeNull();
    expect(measuredSecondsPerSong({ ...batch, done: 4 }, 9000)).toBe(2);
    expect(measuredSecondsPerSong({ ...batch, since: null }, 9000)).toBeNull();
  });
});

describe("First run", () => {
  const flowState = (change: Partial<SetupFlowState>): SetupFlowState => ({
    progress: { marks: {}, current: "output", dismissed: false, secondsPerSong: null }, loaded: true, facts: { folders: null, songs: null, unanalysed: null, controller: null },
    provision: { status: { kind: "pending" }, plan: { kind: "pending" }, jobs: {}, declined: [], refusal: null, benchmark: null },
    scan: { pluginId: null, job: null, event: null, error: null }, scans: {},
    analysis: { phase: "idle", force: false, total: 0, done: 0, failures: [], stage: null, error: null, since: null }, ...change,
  });
  const status = (installed: boolean) => ({
    kind: "ready" as const,
    value: {
      schema_version: 1 as const, os: "windows" as const, analysis_models: [], runtime_packs: [],
      models: [{ model_id: "m", name: "M", license: { spdx: "MIT", verified: true }, state: installed ? ("installed" as const) : ("missing" as const), size_bytes: 1, downloaded_bytes: 0, source_configured: true }],
    },
  });
  const output = (mode: "none" | "shared") => ({ output: { host: null, mode, device: null, sampleRate: 48000, bufferFrames: 256, reportedLatencyMs: 5, measuredRoundTripMs: null, fallback: null } });

  it("waits until the output and the stem status are known", () => {
    expect(firstRunNeedsSetup(flowState({ loaded: false }), output("shared"))).toBeNull();
    expect(firstRunNeedsSetup(flowState({}), output("shared"))).toBeNull();
    expect(firstRunNeedsSetup(flowState({ provision: { ...flowState({}).provision, status: status(true) } }), { output: null })).toBeNull();
  });

  it("opens Setup with no output device or no stem model, and never after it was dismissed", () => {
    const ready = flowState({ provision: { ...flowState({}).provision, status: status(true) } });
    const missing = flowState({ provision: { ...flowState({}).provision, status: status(false) } });
    expect(firstRunNeedsSetup(ready, output("shared"))).toBe(false);
    expect(firstRunNeedsSetup(ready, output("none"))).toBe(true);
    expect(firstRunNeedsSetup(missing, output("shared"))).toBe(true);
    expect(firstRunNeedsSetup({ ...missing, progress: { ...missing.progress, dismissed: true } }, output("none"))).toBe(false);
  });
});

describe("Stem provisioning", () => {
  it("downloads every ready asset with progress, then reads the status again", async () => {
    const { all, flow } = services();
    all.mock.setup.setDemoState("not_installed");
    await flow.refreshProvision();
    const plan = flow.state.get().provision.plan;
    expect(plan.kind === "ready" && plan.value.download_bytes).toBeGreaterThan(0);
    const seen: string[] = [];
    flow.state.subscribe(() => Object.values(flow.state.get().provision.jobs).forEach((job) => seen.push(job.phase)));
    await flow.installAll();
    await until(() => Object.values(flow.state.get().provision.jobs).every((job) => job.phase === "done"));
    expect(seen).toContain("download");
    expect(seen).toContain("verify");
    await until(() => {
      const status = flow.state.get().provision.status;
      return status.kind === "ready" && status.value.models.every((model) => model.state === "installed");
    });
  });

  it("refuses an unverified licence until it is accepted, and a decline keeps the asset out of Download all", async () => {
    const { all, flow } = services();
    all.mock.setup.setDemoState("not_installed");
    await flow.refreshProvision();
    const plan = flow.state.get().provision.plan;
    if (plan.kind !== "ready") throw new Error("no plan");
    const consent = plan.value.steps.find((step) => step.state === "needs_consent")!;
    await flow.install(consent.asset);
    expect(flow.state.get().provision.refusal?.code).toBe("license_unverified");
    flow.decline(consent.asset);
    await flow.installAll();
    expect(flow.state.get().provision.jobs[`${consent.asset.kind}/${consent.asset.id}`]).toBeUndefined();
    flow.reconsider(consent.asset);
    expect(await flow.accept(consent)).toBe(true);
    const after = flow.state.get().provision.plan;
    expect(after.kind === "ready" && after.value.steps.find((step) => step.asset.id === consent.asset.id)?.state).toBe("ready");
  });

  it("keeps a failed download's bytes, so Retry resumes it", async () => {
    const { all, flow } = services();
    all.mock.setup.setDemoState("not_installed");
    await flow.refreshProvision();
    const plan = flow.state.get().provision.plan;
    if (plan.kind !== "ready") throw new Error("no plan");
    const model = plan.value.steps.find((step) => step.asset.kind === "model")!;
    all.mock.setup.failNextDownload();
    await flow.install(model.asset);
    const key = `model/${model.asset.id}`;
    await until(() => flow.state.get().provision.jobs[key]?.phase === "failed");
    expect(flow.state.get().provision.jobs[key]?.error?.code).toBe("source_unreachable");
    await flow.install(model.asset);
    await until(() => (flow.state.get().provision.jobs[key]?.resumedBytes ?? 0) > 0);
    await until(() => flow.state.get().provision.jobs[key]?.phase === "done");
  });

  it("measures the machine once, measures every installed runtime again on request, and says the split time in words", async () => {
    const { all, flow } = services();
    await flow.refreshProvision();
    await flow.benchmark(false);
    const first = flow.state.get().provision.benchmark;
    if (first?.kind !== "ready") throw new Error("benchmark did not finish");
    expect(first.value.selected.provider).toBe("cuda");
    expect(first.value.fallback_from).toBeUndefined();
    const measured = vi.spyOn(all.setup, "benchmark");
    await flow.benchmark(true);
    expect(measured.mock.calls.map((call) => [call[1], call[2]])).toEqual([["cuda", true], ["directml", true], ["cpu", true]]);
    expect(flow.state.get().provision.benchmark?.kind).toBe("ready");
    expect(splitSentence(13.8, "GPU X")).toBe("This machine splits a 4-minute song in 17 s on GPU X.");
    expect(speedWords(22.4)).toBe("about 22× faster than real time");
    expect(speedWords(3.1)).toBe("about 3.1× faster than real time");
  });
});

describe("Library analysis batch", () => {
  /** An analysis bridge whose jobs finish only when the test says so. */
  function scripted() {
    const listeners = new Set<(event: AnalysisEvent) => void>();
    const cancelled: string[] = [];
    const batches: (readonly string[])[] = [];
    let serial = 0;
    const analysis = {
      subscribe: (listener: (event: AnalysisEvent) => void) => { listeners.add(listener); return () => listeners.delete(listener); },
      cancel: async (job: string) => { cancelled.push(job); for (const listener of listeners) listener({ type: "analysis.cancelled", job_id: job }); },
      batch: async (target: { readonly tracks: readonly string[] }) => {
        batches.push(target.tracks);
        return { jobs: target.tracks.map((track) => ({ job_id: `j${(serial += 1)}`, track })) };
      },
    } as unknown as AnalysisBridge;
    const emit = (event: AnalysisEvent) => listeners.forEach((listener) => listener(event));
    const run = async (command: string): Promise<ControlResponse> => {
      if (command !== "analysis.run") throw new Error(command);
      const jobs = ["t1", "t2", "t3"].map((track) => ({ job_id: `j${(serial += 1)}`, track }));
      return { ok: true, command, result: { jobs } };
    };
    const flow = new SetupFlow({
      analysis, library: new MockLibrary({ latencyMs: 0 }), setup: new MockSetup(0), system: new MockSystem(), documents: memoryDocuments(), host: new MockHost({ latencyMs: 0 }),
      commands: { run } as unknown as Commands,
    });
    disposers.push(() => flow.dispose());
    return { flow, emit, cancelled, batches };
  }

  it("counts done and failed songs and finishes when every job answered", async () => {
    const { flow, emit } = scripted();
    await flow.analyse(false);
    expect(flow.state.get().analysis).toMatchObject({ phase: "running", total: 3, done: 0 });
    emit({ type: "analysis.progress", job_id: "j1", stage: "grid", fraction: 0.5 });
    expect(flow.state.get().analysis.stage).toBe("grid");
    emit({ type: "analysis.done", job_id: "j1", track_hash: "h", cached: false, seconds: 1 });
    emit({ type: "analysis.failed", job_id: "j2", error_code: "decode_failed", message: "Not audio." });
    emit({ type: "analysis.done", job_id: "j3", track_hash: "h", cached: false, seconds: 1 });
    expect(flow.state.get().analysis).toMatchObject({ phase: "done", done: 3, failures: [{ track: "t2", code: "decode_failed" }] });
  });

  it("pauses by withdrawing the unfinished jobs and resumes with only the songs left", async () => {
    const { flow, emit, cancelled, batches } = scripted();
    await flow.analyse(false);
    emit({ type: "analysis.done", job_id: "j1", track_hash: "h", cached: false, seconds: 1 });
    await flow.pauseAnalysis();
    expect(cancelled).toEqual(["j2", "j3"]);
    expect(flow.state.get().analysis).toMatchObject({ phase: "paused", done: 1 });
    await flow.resumeAnalysis();
    expect(batches).toEqual([["t2", "t3"]]);
    expect(flow.state.get().analysis.phase).toBe("running");
    emit({ type: "analysis.done", job_id: "j4", track_hash: "h", cached: false, seconds: 1 });
    emit({ type: "analysis.done", job_id: "j5", track_hash: "h", cached: false, seconds: 1 });
    expect(flow.state.get().analysis).toMatchObject({ phase: "done", done: 3 });
  });
});
