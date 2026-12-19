import { AnalysisError, type AnalysisBridge, type AnalysisEvent, type AnalysisPriority, type AnalysisResult, type AnalysisStage } from "../analysis";
import { primaryLocation, type LibraryTrack, type Uid } from "../library";
import { mockMixWaveformV2, mockStemsWaveformV2 } from "../mockWaveform";
import { parseWaveformV2, type MixWaveform, type StemsWaveform } from "../waveformV2";
import { STEM_MODEL, analysisResultOf, entryByHash, hashHex, shapeOf, type CatalogEntry } from "./catalog";
import type { MockLibrary } from "./library";

export interface MockAnalysisOptions {
  /** Milliseconds each call takes; 0 in tests. */
  readonly latencyMs?: number;
  /** The library whose tracks jobs name; finished analyses are written back to it. */
  readonly library?: MockLibrary;
  /** Serves the demo catalog's results and waveforms. */
  readonly demo?: boolean;
  /** With `demo`, a first run: nothing is analysed or split yet, so only jobs make results (kept apart from the demo's). */
  readonly firstRun?: boolean;
  readonly now?: () => number;
  /** Keeps the demo's finished analyses across reloads (the browser's localStorage), as the shell keeps them in its cache. */
  readonly storage?: Pick<Storage, "getItem" | "setItem">;
}

const STORAGE_KEY = "mint-studio.mock-analysis.v1";
const FIRST_RUN_STORAGE_KEY = "mint-studio.mock-analysis.first-run.v1";
/** A finished demo analysis as saved: when it ran and the library track it names; the result is made again from the catalog. */
type SavedAnalyses = Record<string, { readonly at: string; readonly track: Uid | null }>;

const sleep = (ms: number) => (ms > 0 ? new Promise((done) => setTimeout(done, ms)) : Promise.resolve());
/** Stages and their share of a job's `fraction` (docs/analysis.md). */
const STAGES: readonly (readonly [AnalysisStage, number])[] = [["decode", 0.1], ["waveform", 0.05], ["loudness", 0.05], ["grid", 0.55], ["key", 0.1], ["sections", 0.1], ["write", 0.05]];
const WAVEFORM_CACHE = 12;

interface Job {
  readonly job_id: string;
  readonly track: Uid;
  priority: AnalysisPriority;
  readonly force: boolean;
  cancelled: boolean;
}

/**
 * Analysis results, waveforms and the job queue (docs/analysis.md), in memory. In the demo, the catalog's tracks have results and
 * waveforms, and a job walks through the stages, writes its result and updates the library track. Without the demo, results come in
 * through `putResult` and `putWaveform`, and a job for a track without one fails with `decode_failed` (there is no audio).
 */
export class MockAnalysis implements AnalysisBridge {
  private readonly listeners = new Set<(event: AnalysisEvent) => void>();
  private readonly results = new Map<string, AnalysisResult>();
  private readonly mixes = new Map<string, MixWaveform>();
  private readonly stems = new Map<string, StemsWaveform>();
  /** Which track hash each library track resolves to, for jobs named by uid. */
  private readonly hashes = new Map<string, string>();
  /** Generated waveforms, newest last, so the demo keeps a few in memory and not 2,000. */
  private readonly generated = new Map<string, MixWaveform | StemsWaveform>();
  /** Tracks whose job has passed the `waveform` stage: their mix waveform is in place before the job finishes (docs/analysis.md). */
  private readonly written = new Set<string>();
  /** `<hash>/<model>` stems entries a split finished since start (the demo's catalog tracks with stems have theirs already). */
  private readonly splits = new Set<string>();
  private readonly queue: Job[] = [];
  private running: Job | null = null;
  private serial = 0;
  private readonly latencyMs: number;
  private readonly library: MockLibrary | undefined;
  private readonly demo: boolean;
  /** A first run: the catalog's own analyses and splits do not exist yet. */
  private readonly firstRun: boolean;
  private readonly storageKey: string;
  private readonly now: () => number;
  private readonly storage: Pick<Storage, "getItem" | "setItem"> | undefined;

  constructor(options: MockAnalysisOptions = {}) {
    this.latencyMs = options.latencyMs ?? 40;
    this.library = options.library;
    this.demo = options.demo ?? false;
    this.firstRun = this.demo && options.firstRun === true;
    this.storageKey = this.firstRun ? FIRST_RUN_STORAGE_KEY : STORAGE_KEY;
    this.now = options.now ?? (() => Date.now());
    this.storage = options.storage;
    this.restore();
  }

  private saved(): SavedAnalyses {
    try {
      return JSON.parse(this.storage?.getItem(this.storageKey) ?? "{}") as SavedAnalyses;
    } catch {
      return {};
    }
  }

  /** Brings back the demo analyses an earlier page load finished. */
  private restore(): void {
    if (!this.demo) return;
    for (const [hash, { at, track }] of Object.entries(this.saved())) {
      const entry = entryByHash(hash);
      if (!entry) continue;
      this.results.set(hash, analysisResultOf(entry, at));
      if (track) this.hashes.set(track, hash);
    }
  }

  /** Records a finished demo analysis so a reload keeps it. */
  private keep(result: AnalysisResult, track: Uid | null): void {
    if (!this.storage || !this.demo) return;
    this.storage.setItem(this.storageKey, JSON.stringify({ ...this.saved(), [result.track_hash]: { at: result.analysed_at, track } }));
  }

  putResult(result: AnalysisResult, track?: string): void {
    this.results.set(result.track_hash, result);
    if (track) this.hashes.set(track, result.track_hash);
  }

  putWaveform(trackHash: string, waveform: MixWaveform | StemsWaveform, modelId?: string): void {
    if (waveform.kind === "mix") this.mixes.set(trackHash, waveform);
    else this.stems.set(`${trackHash}/${modelId ?? ""}`, waveform);
  }

  /**
   * A track the host's prep job analysed at deck priority (`prep:<job>`): its result and mix waveform are in place, announced as the
   * shell's analysis service does (`analysis.started`, `analysis.waveform`, `analysis.done`; a cached result reports no waveform).
   */
  recordPrep(jobId: string, result: AnalysisResult, location: { readonly plugin_id: string; readonly track_id: string }): void {
    const cached = this.stored(result.track_hash) !== null;
    if (!cached) {
      this.results.set(result.track_hash, result);
      this.written.add(result.track_hash);
      // The shell records a prep's analysis on the library track it loaded, as a batch job would.
      const library = this.library;
      library?.tracksLookup(location).then((track) => {
        this.hashes.set(track.uid, result.track_hash);
        this.keep(result, track.uid);
        this.writeBack(track.uid, result);
      }, () => undefined);
    }
    this.emit({ type: "analysis.started", job_id: jobId, priority: "deck" });
    if (!cached) this.emit({ type: "analysis.waveform", job_id: jobId, track_hash: result.track_hash });
    this.emit({ type: "analysis.done", job_id: jobId, track_hash: result.track_hash, cached, seconds: 0 });
  }

  /** A split finished: its stems waveform can be built from the stems entry (docs/analysis.md, `waveform_stems`). */
  markSplit(trackHash: string, modelId: string): void {
    this.splits.add(`${trackHash}/${modelId}`);
  }

  /** Jobs waiting and the one running, for demo controls and tests. */
  get pending(): number {
    return this.queue.length + (this.running ? 1 : 0);
  }

  private emit(event: AnalysisEvent): void {
    for (const listener of [...this.listeners]) listener(event);
  }

  /** A demo entry whose analysis exists: analysed in the catalog (not on a first run) or by a job since. */
  private analysedEntry(hash: string): CatalogEntry | undefined {
    if (!this.demo || this.firstRun) return undefined;
    const entry = entryByHash(hash);
    return entry && entry.analysed ? entry : undefined;
  }

  private stored(hash: string): AnalysisResult | null {
    const held = this.results.get(hash);
    if (held) return held;
    const entry = this.analysedEntry(hash);
    return entry ? analysisResultOf(entry, new Date(this.now() - entry.addedDaysAgo * 86_400_000 + 3_600_000).toISOString()) : null;
  }

  private async hashOf(track: Uid): Promise<{ hash: string; record: LibraryTrack | undefined }> {
    const known = this.hashes.get(track);
    if (known) return { hash: known, record: undefined };
    const record = this.library ? (await this.library.tracksGet([track])).tracks[0] : undefined;
    if (!record) return { hash: "", record: undefined };
    const location = primaryLocation(record);
    return { hash: record.content_hash ?? hashHex(`${location.plugin_id}/${location.track_id}`), record };
  }

  private enqueue(job: Job): void {
    if (job.priority === "deck") {
      const at = this.queue.findIndex((one) => one.priority === "batch");
      this.queue.splice(at < 0 ? this.queue.length : at, 0, job);
    } else this.queue.push(job);
    if (!this.running) void this.drain();
  }

  private async drain(): Promise<void> {
    while (this.queue.length > 0) {
      const job = this.queue.shift()!;
      this.running = job;
      await this.work(job);
      this.running = null;
    }
  }

  private async work(job: Job): Promise<void> {
    await sleep(0);
    const { hash, record } = await this.hashOf(job.track);
    this.emit({ type: "analysis.started", job_id: job.job_id, priority: job.priority });
    const existing = hash ? this.stored(hash) : null;
    if (existing && !job.force) {
      this.emit({ type: "analysis.done", job_id: job.job_id, track_hash: hash, cached: true, seconds: 0 });
      return;
    }
    const entry = hash && this.demo ? entryByHash(hash) : undefined;
    if (!entry) {
      this.emit({ type: "analysis.failed", job_id: job.job_id, error_code: "decode_failed", message: "The mock analyser has no audio for this track." });
      return;
    }
    if (entry.missing || record?.flags.missing) {
      this.emit({ type: "analysis.failed", job_id: job.job_id, error_code: "decode_failed", message: `The file of "${entry.title}" is missing: relocate it, then analyse again.` });
      return;
    }
    const stepMs = this.latencyMs > 0 ? 90 + (entry.durationMs / 60_000) * 12 : 0;
    let fraction = 0;
    for (const [stage, share] of STAGES) {
      for (const part of [0.5, 1]) {
        await sleep(stepMs * share * 3);
        if (job.cancelled) {
          this.emit({ type: "analysis.cancelled", job_id: job.job_id });
          return;
        }
        this.emit({ type: "analysis.progress", job_id: job.job_id, stage, fraction: Math.min(1, Math.round((fraction + share * part) * 1000) / 1000) });
      }
      fraction += share;
      if (stage === "waveform") {
        this.written.add(hash);
        this.emit({ type: "analysis.waveform", job_id: job.job_id, track_hash: hash });
      }
    }
    const result = analysisResultOf(entry, new Date(this.now()).toISOString());
    this.results.set(hash, result);
    this.hashes.set(job.track, hash);
    this.keep(result, job.track);
    this.writeBack(job.track, result);
    this.emit({ type: "analysis.done", job_id: job.job_id, track_hash: hash, cached: false, seconds: Math.round((entry.durationMs / 60_000) * 1.4 * 10) / 10 });
  }

  /** Stores a finished analysis' summary on its library track. */
  private writeBack(track: Uid, result: AnalysisResult): void {
    this.library?.applyAnalysis(track, {
      content_hash: result.track_hash,
      analysis: {
        bpm: result.bpm, key: result.key ? { tonic: result.key.tonic, mode: result.key.mode } : null, key_confidence: result.key?.confidence ?? null,
        energy: result.energy, loudness_lufs: result.loudness.integrated_lufs,
        grid_trust: result.grid?.trust ?? null, beats_per_bar: result.grid?.beats_per_bar ?? null,
        downbeat_index: result.grid?.downbeat_index ?? null, analyzed_at: result.analysed_at, analysis_version: result.analysis_version,
      },
    });
  }

  async result(trackHash: string): Promise<AnalysisResult | null> {
    await sleep(this.latencyMs);
    return this.stored(trackHash);
  }

  async submit(job: Parameters<AnalysisBridge["submit"]>[0]): Promise<void> {
    await sleep(this.latencyMs);
    if (this.queue.some((one) => one.job_id === job.job_id) || this.running?.job_id === job.job_id) throw new AnalysisError("invalid_input", `Job ${job.job_id} is already queued.`);
    this.enqueue({ job_id: job.job_id, track: job.track, priority: job.priority, force: job.force ?? false, cancelled: false });
  }

  async batch(target: Parameters<AnalysisBridge["batch"]>[0], options: { readonly force?: boolean } = {}): Promise<{ readonly jobs: readonly { readonly job_id: string; readonly track: string }[] }> {
    await sleep(this.latencyMs);
    const tracks = await this.targetTracks(target, options.force ?? false);
    const queued = new Set([...this.queue.map((job) => job.track), ...(this.running ? [this.running.track] : [])]);
    const jobs = tracks.filter((track) => !queued.has(track)).map((track) => ({ job_id: `batch-${(this.serial += 1).toString(36)}`, track }));
    for (const job of jobs) this.enqueue({ ...job, priority: "batch", force: options.force ?? false, cancelled: false });
    return { jobs };
  }

  /** The library tracks a batch names; without `force`, only those without an analysis. */
  private async targetTracks(target: Parameters<AnalysisBridge["batch"]>[0], force: boolean): Promise<Uid[]> {
    if ("tracks" in target) return [...target.tracks];
    if (!this.library) return "all" in target ? [...this.hashes.keys()] : [];
    const out: Uid[] = [];
    let cursor: string | undefined;
    do {
      const page = await this.library.tracksQuery({
        limit: 500, ...("crate" in target ? { scope: { crate: target.crate } } : {}), ...(cursor ? { cursor } : {}),
        ...(force ? {} : { filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: false }, { field: "missing", op: "is", value: false }] } }),
      });
      out.push(...page.tracks.map((track) => track.uid));
      cursor = page.next ?? undefined;
    } while (cursor);
    return out;
  }

  async setPriority(jobId: string, priority: AnalysisPriority): Promise<void> {
    await sleep(this.latencyMs);
    const at = this.queue.findIndex((one) => one.job_id === jobId);
    if (at < 0) return;
    const [job] = this.queue.splice(at, 1);
    job!.priority = priority;
    this.enqueue(job!);
  }

  async cancel(jobId: string): Promise<void> {
    await sleep(this.latencyMs);
    if (this.running?.job_id === jobId) {
      this.running.cancelled = true;
      return;
    }
    const at = this.queue.findIndex((one) => one.job_id === jobId);
    if (at >= 0) this.queue.splice(at, 1);
    this.emit({ type: "analysis.cancelled", job_id: jobId });
  }

  /** Keeps a generated waveform, dropping the oldest past the cache size. */
  private remember<T extends MixWaveform | StemsWaveform>(key: string, make: () => T): T {
    const held = this.generated.get(key);
    if (held) {
      this.generated.delete(key);
      this.generated.set(key, held);
      return held as T;
    }
    const made = make();
    this.generated.set(key, made);
    if (this.generated.size > WAVEFORM_CACHE) this.generated.delete(this.generated.keys().next().value!);
    return made;
  }

  async waveformMix(trackHash: string): Promise<MixWaveform> {
    await sleep(this.latencyMs);
    const found = this.mixes.get(trackHash);
    if (found) return found;
    const entry = this.analysedEntry(trackHash) ?? ((this.results.has(trackHash) || this.written.has(trackHash)) && this.demo ? entryByHash(trackHash) : undefined);
    if (!entry) throw new AnalysisError("invalid_input", "No mix waveform for this track yet.");
    return this.remember(`mix/${trackHash}`, () => parseWaveformV2(mockMixWaveformV2(shapeOf(entry), entry.sampleRate)) as MixWaveform);
  }

  async waveformStems(trackHash: string, modelId: string): Promise<StemsWaveform> {
    await sleep(this.latencyMs);
    const found = this.stems.get(`${trackHash}/${modelId}`);
    if (found) return found;
    // In the demo, the host's split of a catalog track makes one, and the catalog's tracks with stems have theirs from the start.
    const entry = this.demo ? entryByHash(trackHash) : undefined;
    const split = this.splits.has(`${trackHash}/${modelId}`) || (!this.firstRun && entry?.hasStems === true && modelId === STEM_MODEL);
    if (!entry || !split) throw new AnalysisError("stems_not_ready", "No stems waveform for this track and model: its split is not done.");
    return this.remember(`stems/${trackHash}`, () => parseWaveformV2(mockStemsWaveformV2(shapeOf(entry), entry.sampleRate)) as StemsWaveform);
  }

  subscribe(listener: (event: AnalysisEvent) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}
