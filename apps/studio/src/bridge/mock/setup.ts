import type { Asset, AssetState, Benchmark, FirstRun, LicenseConsent, ModelLicense, ProviderId, ProvisionEvent, ProvisionStatus, RuntimePackPreview, SetupBridge, SetupPlan, SetupStep } from "../setup";
import { SetupError } from "../setup";
import { BEATS_MODEL, DEMO_GPU as GPU, KEY_MODEL, STEM_MODEL } from "./catalog";

const sleep = (ms: number) => (ms > 0 ? new Promise((done) => setTimeout(done, ms)) : Promise.resolve());
const MODEL_SHA = "3f1e0c9b8a7d6e5f4c3b2a1908f7e6d5c4b3a2918f0e7d6c5b4a39281f0e7d6c";
const ORT = "1.20.1";
const CPU = "AMD Ryzen 7 7840HS (8 cores)";

interface AssetInfo {
  readonly asset: Asset;
  readonly name: string;
  readonly size: number;
  readonly license?: ModelLicense;
  readonly task?: "beats" | "key";
  readonly provider?: ProviderId;
}

const ASSETS: readonly AssetInfo[] = [
  { asset: { kind: "model", id: STEM_MODEL }, name: "HT-Demucs (4 stems)", size: 168_042_112, license: { spdx: "MIT", verified: true, url: "https://opensource.org/license/mit" } },
  { asset: { kind: "runtime_pack", id: "cuda-windows" }, name: "CUDA runtime", size: 612_368_384, provider: "cuda" },
  { asset: { kind: "analysis_model", id: BEATS_MODEL.id }, name: "Beat tracker (small)", size: 81_264_640, task: "beats", license: { spdx: "MIT", verified: true } },
  { asset: { kind: "analysis_model", id: KEY_MODEL.id }, name: "Key detector", size: 12_582_912, task: "key", license: { spdx: "CC-BY-4.0", verified: false, url: "https://creativecommons.org/licenses/by/4.0/" } },
];
const keyOf = (asset: Asset) => `${asset.kind}/${asset.id}`;

/** Which stage the demo provisioning is in; Settings' demo controls switch it. */
export type SetupDemoState = "ready" | "not_installed";

const STORAGE_KEY = "mint-studio.mock-setup.v1";
const FIRST_RUN_STORAGE_KEY = "mint-studio.mock-setup.first-run.v1";

/** What the browser keeps between page loads, as the shell keeps its models, consents and benchmarks on disk. */
interface Saved {
  readonly downloaded: Readonly<Record<string, number>>;
  readonly consents: Readonly<Record<string, LicenseConsent>>;
  readonly benchmarks: readonly Benchmark[];
}

export interface MockSetupOptions {
  /** Keeps the installed (and part-downloaded) assets, licence consents and benchmarks across reloads, beside the mock library's. */
  readonly storage?: Pick<Storage, "getItem" | "setItem">;
  /** Saves apart from the demo's, as the mock library does for a first run. */
  readonly firstRun?: boolean;
}

/**
 * First-run provisioning (docs/stems.md, App setup) as a state machine in memory: assets go from missing through downloading (with
 * progress) and verifying to installed, the benchmark measures CUDA, DirectML and the CPU, and a failure can be armed for the next
 * download or benchmark. It starts `ready` (everything installed, a stored benchmark) unless told otherwise.
 */
export class MockSetup implements SetupBridge {
  private readonly listeners = new Set<(event: ProvisionEvent) => void>();
  private readonly consents = new Map<string, LicenseConsent>();
  private readonly downloaded = new Map<string, number>();
  private readonly running = new Map<string, { asset: Asset; cancelled: boolean }>();
  private benchmarks: Benchmark[] = [];
  private failDownload = false;
  private failBenchmark = false;
  private readonly storage: Pick<Storage, "getItem" | "setItem"> | undefined;
  private readonly storageKey: string;

  /** Starts in `state`, unless `storage` holds what an earlier page load provisioned. */
  constructor(private readonly latencyMs = 40, state: SetupDemoState = "ready", options: MockSetupOptions = {}) {
    this.storage = options.storage;
    this.storageKey = options.firstRun ? FIRST_RUN_STORAGE_KEY : STORAGE_KEY;
    if (!this.restore()) this.setDemoState(state);
  }

  /** Demo control: everything installed and benchmarked, or nothing installed yet. Running jobs are cancelled. */
  setDemoState(state: SetupDemoState): void {
    for (const job of this.running.values()) job.cancelled = true;
    this.consents.clear();
    this.downloaded.clear();
    this.benchmarks = [];
    if (state === "ready") {
      for (const info of ASSETS) this.downloaded.set(keyOf(info.asset), info.size);
      this.benchmarks = this.measure(STEM_MODEL, false);
    }
    this.save();
  }

  /** Brings back an earlier page load's provisioning; false when nothing (readable) was saved. */
  private restore(): boolean {
    let saved: Saved;
    try {
      const raw = this.storage?.getItem(this.storageKey);
      if (!raw) return false;
      saved = JSON.parse(raw) as Saved;
    } catch {
      return false;
    }
    for (const info of ASSETS) {
      const done = saved.downloaded?.[keyOf(info.asset)];
      if (typeof done === "number" && done > 0) this.downloaded.set(keyOf(info.asset), Math.min(done, info.size));
      const consent = saved.consents?.[keyOf(info.asset)];
      if (consent) this.consents.set(keyOf(info.asset), consent);
    }
    this.benchmarks = Array.isArray(saved.benchmarks) ? [...saved.benchmarks] : [];
    return true;
  }

  private save(): void {
    if (!this.storage) return;
    const saved: Saved = { downloaded: Object.fromEntries(this.downloaded), consents: Object.fromEntries(this.consents), benchmarks: this.benchmarks };
    this.storage.setItem(this.storageKey, JSON.stringify(saved));
  }

  /** Whether the stem model is installed: without it the mock host's splits fail as the shell's do (`model_missing`). */
  stemModelInstalled(): boolean {
    return this.downloaded.has(keyOf({ kind: "model", id: STEM_MODEL }));
  }

  /** Demo control: the next download stops part-way with `source_unreachable`; Retry resumes it. */
  failNextDownload(): void {
    this.failDownload = true;
  }

  /** Demo control: the next benchmark crashes on CUDA, so the first run falls back to DirectML. */
  failNextBenchmark(): void {
    this.failBenchmark = true;
  }

  private async later<T>(value: () => T): Promise<T> {
    await sleep(this.latencyMs);
    return value();
  }

  private emit(event: ProvisionEvent): void {
    for (const listener of [...this.listeners]) listener(event);
  }

  private info(asset: Asset): AssetInfo {
    const info = ASSETS.find((one) => keyOf(one.asset) === keyOf(asset));
    if (!info) throw new SetupError("manifest_invalid", `No asset ${asset.kind} "${asset.id}" in the sources file.`);
    return info;
  }

  private state(info: AssetInfo): AssetState {
    const done = this.downloaded.get(keyOf(info.asset)) ?? 0;
    return done >= info.size ? "installed" : done > 0 ? "partial" : "missing";
  }

  private measure(modelId: string, crash: boolean): Benchmark[] {
    const at = new Date().toISOString();
    const common = { ort_version: ORT, model_id: modelId, model_sha256: MODEL_SHA, timeout_seconds: 120, measured_at: at };
    const cuda: Benchmark = crash
      ? { ...common, provider: "cuda", device: { index: 0, name: GPU, driver_version: "552.22", vram_total_mb: 6144 }, status: "crashed", error_code: "provider_crashed", reason: "The CUDA worker exited during the first chunk (driver reset).", blacklisted: true }
      : { ...common, provider: "cuda", device: { index: 0, name: GPU, driver_version: "552.22", vram_total_mb: 6144 }, status: "ok", first_chunk_seconds: 0.91, steady_chunk_seconds: 0.27, projected_rtf: 22.4, peak_vram_mb: 2210 };
    return [
      cuda,
      { ...common, provider: "directml", device: { index: 0, name: GPU, driver_version: "31.0.15.5222", vram_total_mb: 6144 }, status: "ok", first_chunk_seconds: 1.4, steady_chunk_seconds: 0.44, projected_rtf: 13.8, peak_vram_mb: 2480 },
      { ...common, provider: "cpu", device: { name: CPU, driver_version: "n/a" }, status: "ok", first_chunk_seconds: 3.6, steady_chunk_seconds: 1.95, projected_rtf: 3.1 },
    ];
  }

  private best(): Benchmark | undefined {
    return this.benchmarks.filter((one) => one.status === "ok").sort((a, b) => (b.projected_rtf ?? 0) - (a.projected_rtf ?? 0))[0];
  }

  status = (): Promise<ProvisionStatus> => this.later(() => {
    const done = (info: AssetInfo) => this.downloaded.get(keyOf(info.asset)) ?? 0;
    const pack = (provider: ProviderId, id: string, devices: string[]) => {
      const info = ASSETS.find((one) => one.asset.id === id);
      const state = info ? this.state(info) : "installed";
      return { pack_id: id, provider, state: state === "installed" ? ("installed" as const) : state === "partial" ? ("partial" as const) : ("missing" as const), ...(state === "installed" ? { ort_version: ORT } : {}), source_configured: true, devices };
    };
    return {
      schema_version: 1, os: "windows",
      models: ASSETS.filter((info) => info.asset.kind === "model").map((info) => ({
        model_id: info.asset.id, name: info.name, license: info.license!, state: this.state(info), size_bytes: info.size, downloaded_bytes: done(info), source_configured: true, pipeline: ["demucs-v4"],
      })),
      analysis_models: ASSETS.filter((info) => info.asset.kind === "analysis_model").map((info) => ({
        model_id: info.asset.id, name: info.name, task: info.task!, license: info.license!, state: this.state(info), size_bytes: info.size, downloaded_bytes: done(info), source_configured: true,
      })),
      runtime_packs: [pack("cuda", "cuda-windows", [GPU]), pack("directml", "directml-windows", [GPU]), pack("cpu", "cpu-windows", [CPU])],
    };
  });

  plan = (request: { readonly model_id?: string; readonly analysis: boolean }): Promise<SetupPlan> => this.later(() => {
    const modelId = request.model_id ?? STEM_MODEL;
    if (modelId !== STEM_MODEL) throw new SetupError("manifest_invalid", `No model "${modelId}" in the sources file.`);
    const wanted = ASSETS.filter((info) => info.asset.kind !== "analysis_model" || request.analysis);
    const steps: SetupStep[] = wanted.map((info) => {
      const remaining_bytes = info.size - (this.downloaded.get(keyOf(info.asset)) ?? 0);
      if (info.license && !info.license.verified && !this.consents.has(keyOf(info.asset)) && remaining_bytes > 0) return { asset: info.asset, state: "needs_consent", remaining_bytes, license: info.license };
      return { asset: info.asset, state: "ready", remaining_bytes, ...(info.license ? { license: info.license } : {}) };
    });
    const best = this.best();
    return {
      schema_version: 1, os: "windows", model_id: modelId,
      reason: best ? `The last benchmark measured ${best.provider === "cpu" ? "the CPU" : best.provider.toUpperCase()} fastest on this machine.` : "An NVIDIA GPU with 6 GB is present, so CUDA is expected to be fastest.",
      expected: best ? { provider: best.provider, device: best.device.name, projected_rtf: best.projected_rtf! } : { provider: "cuda", device: GPU },
      steps, download_bytes: steps.reduce((sum, step) => sum + step.remaining_bytes, 0), benchmark_needed: !best,
    };
  });

  consent = (asset: Asset): Promise<LicenseConsent | null> => this.later(() => this.consents.get(keyOf(asset)) ?? null);

  recordConsent = (asset: Asset, spdx: string): Promise<LicenseConsent> => this.later(() => {
    const info = this.info(asset);
    const entry: LicenseConsent = { asset, spdx, ...(info.license?.url ? { url: info.license.url } : {}), sha256: MODEL_SHA, accepted_at: new Date().toISOString() };
    this.consents.set(keyOf(asset), entry);
    this.save();
    return entry;
  });

  install = (jobId: string, asset: Asset, options: { readonly acceptUnverifiedLicense: boolean }): Promise<void> => this.later(() => {
    const info = this.info(asset);
    if ([...this.running.values()].some((job) => keyOf(job.asset) === keyOf(asset))) throw new SetupError("install_busy", `${info.name} is already downloading.`);
    if (info.license && !info.license.verified && !this.consents.has(keyOf(asset)) && !options.acceptUnverifiedLicense) {
      throw new SetupError("license_unverified", `${info.name} is licensed ${info.license.spdx}, not verified by Mint Studio: accept the licence first.`);
    }
    void this.download(jobId, info);
  });

  private async download(jobId: string, info: AssetInfo): Promise<void> {
    const key = keyOf(info.asset);
    const job = { asset: info.asset, cancelled: false };
    this.running.set(jobId, job);
    const resumed = this.downloaded.get(key) ?? 0;
    await sleep(0);
    if (resumed >= info.size) {
      this.running.delete(jobId);
      this.emit({ type: "provision.done", job_id: jobId, asset: info.asset, already_installed: true });
      return;
    }
    this.emit({ type: "provision.started", job_id: jobId, asset: info.asset, total_bytes: info.size, resumed_bytes: resumed });
    const fail = this.failDownload;
    this.failDownload = false;
    const chunk = info.size / 40;
    const pace = this.latencyMs > 0 ? 120 : 0;
    for (let done = resumed; done < info.size;) {
      await sleep(pace);
      if (job.cancelled) {
        this.running.delete(jobId);
        this.emit({ type: "provision.cancelled", job_id: jobId, asset: info.asset });
        return;
      }
      done = Math.min(info.size, done + chunk);
      this.downloaded.set(key, Math.round(done));
      this.save();
      if (fail && done >= info.size * 0.4) {
        this.running.delete(jobId);
        this.emit({ type: "provision.failed", job_id: jobId, asset: info.asset, error_code: "source_unreachable", message: `The download of ${info.name} stopped at ${Math.round((done / info.size) * 100)}%: the connection was reset. Retry resumes it.` });
        return;
      }
      this.emit({ type: "provision.progress", job_id: jobId, asset: info.asset, stage: "download", done_bytes: Math.round(done), total_bytes: info.size, fraction: Math.round((done / info.size) * 1000) / 1000 });
    }
    await sleep(pace * 3);
    this.emit({ type: "provision.progress", job_id: jobId, asset: info.asset, stage: "verify", done_bytes: info.size, total_bytes: info.size, fraction: 1 });
    await sleep(pace * 2);
    this.running.delete(jobId);
    this.emit({ type: "provision.done", job_id: jobId, asset: info.asset, already_installed: false });
  }

  importFile = (jobId: string, asset: Asset, path: string): Promise<void> => this.later(() => {
    const info = this.info(asset);
    if (!/\.(onnx|ort|zip)$/i.test(path)) throw new SetupError("checksum_mismatch", `${path} is not the ${info.name} file: its hash does not match the pinned one.`);
    this.downloaded.set(keyOf(asset), info.size);
    this.save();
    queueMicrotask(() => this.emit({ type: "provision.done", job_id: jobId, asset, already_installed: false }));
  });

  inspectPack = (dir: string): Promise<RuntimePackPreview> => this.later(() => {
    throw new SetupError("manifest_invalid", `No pack.json in ${dir}.`);
  });

  importPack = (): Promise<void> => this.later(() => {
    throw new SetupError("pack_unconfirmed", "Inspect the pack and confirm its manifest hash first.");
  });

  cancel = (jobId: string): Promise<void> => this.later(() => {
    const job = this.running.get(jobId);
    if (job) job.cancelled = true;
  });

  discard = (asset: Asset): Promise<void> => this.later(() => {
    const info = this.info(asset);
    if (this.state(info) === "partial") this.downloaded.delete(keyOf(asset));
    this.save();
  });

  useSources = (path: string): Promise<void> => this.later(() => {
    if (!/\.json$/i.test(path)) throw new SetupError("manifest_invalid", `${path} is not a sources file.`);
  });

  firstRun = async (modelId: string): Promise<FirstRun> => {
    await sleep(this.latencyMs);
    const model = ASSETS.find((info) => info.asset.kind === "model" && info.asset.id === modelId);
    if (!model) throw new SetupError("model_missing", `No model "${modelId}".`);
    if (this.state(model) !== "installed") throw new SetupError("model_missing", `${model.name} is not installed yet.`);
    const started = Date.now();
    if (!this.best()) {
      await sleep(this.latencyMs > 0 ? 2600 : 0);
      this.benchmarks = this.measure(modelId, this.failBenchmark);
      this.failBenchmark = false;
      this.save();
    }
    const best = this.best()!;
    const crashed = this.benchmarks.find((one): one is Extract<Benchmark, { status: "failed" | "timeout" | "crashed" }> => one.status !== "ok");
    return {
      schema_version: 1, model_id: modelId, selected: { provider: best.provider, device: best.device.name, projected_rtf: best.projected_rtf! },
      ...(crashed && crashed.provider !== "cpu" ? { fallback_from: { provider: crashed.provider, error_code: crashed.error_code, reason: crashed.reason } } : {}),
      results: this.benchmarks, seconds: Math.round((Date.now() - started) / 100) / 10,
    };
  };

  benchmark = async (modelId: string, provider: ProviderId, force: boolean): Promise<readonly Benchmark[]> => {
    await sleep(this.latencyMs);
    if (force || this.benchmarks.length === 0) {
      await sleep(this.latencyMs > 0 ? 1800 : 0);
      this.benchmarks = this.measure(modelId, this.failBenchmark);
      this.failBenchmark = false;
      this.save();
    }
    return this.benchmarks.filter((one) => one.provider === provider);
  };

  subscribe(listener: (event: ProvisionEvent) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}
