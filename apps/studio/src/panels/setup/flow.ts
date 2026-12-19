import type { AnalysisBridge, AnalysisEvent } from "../../bridge/analysis";
import type { ControlFailure } from "../../bridge/control";
import type { HardwareSnapshot, PluginInfo } from "../../bridge/host";
import type { LibraryJobEvent, Uid } from "../../bridge/library";
import type { Asset, FirstRun, ProvisionEvent, ProvisionStatus, SetupPlan, SetupStep } from "../../bridge/setup";
import type { Services } from "../../services";
import { Store } from "../../state/store";

/** The steps of Setup, in order (DESIGN.md, Setup). */
export type StepId = "output" | "music" | "stems" | "analysis" | "controller";
export const STEP_IDS: readonly StepId[] = ["output", "music", "stems", "analysis", "controller"];
export const STEP_TITLE: Readonly<Record<StepId, string>> = {
  output: "Output", music: "Music", stems: "Stems", analysis: "Analysis", controller: "Controller",
};

/** The heading of a step's page. */
export const STEP_HEADING: Readonly<Record<StepId, string>> = {
  output: "Audio output", music: "Music folders", stems: "Stem model and runtime", analysis: "Library analysis", controller: "Controller",
};

/** How the DJ left a step: finished it, or skipped it (every step is skippable). */
export type StepMark = "done" | "skipped";

/** What Setup remembers between runs: per-step marks, where the DJ was, and whether they closed it for good. */
export interface SetupProgress {
  readonly marks: Readonly<Partial<Record<StepId, StepMark>>>;
  readonly current: StepId;
  /** Closed with "Finish later" or finished: first run does not open it again (Settings still does). */
  readonly dismissed: boolean;
  /** Wall-clock seconds per song of the last analysis batch on this machine, measured; null before one ran. */
  readonly secondsPerSong: number | null;
}

/** Something loaded from a bridge: still loading, loaded, or failed with the bridge's code. */
export type Load<T> =
  | { readonly kind: "pending" }
  | { readonly kind: "ready"; readonly value: T }
  | { readonly kind: "failed"; readonly code: string | null; readonly message: string };

/** One asset's install as `provision.*` events report it. */
export interface AssetJob {
  readonly jobId: string;
  readonly asset: Asset;
  readonly phase: "starting" | "download" | "verify" | "done" | "failed" | "cancelled";
  readonly doneBytes: number;
  readonly totalBytes: number;
  readonly resumedBytes: number;
  readonly error: { readonly code: string; readonly message: string } | null;
}

export interface ProvisionState {
  readonly status: Load<ProvisionStatus>;
  /** The plan with analysis models (docs/stems.md: `plan {analysis: true}`). */
  readonly plan: Load<SetupPlan>;
  /** Install jobs by asset key (`kind/id`). */
  readonly jobs: Readonly<Record<string, AssetJob>>;
  /** Assets whose licence the DJ declined: never installed, so their feature stays unavailable. */
  readonly declined: readonly string[];
  /** The last refusal of a consent, install, import or sources call, said in words. */
  readonly refusal: { readonly asset: string | null; readonly code: string | null; readonly message: string } | null;
  /** The first-run benchmark: null before it was asked for. */
  readonly benchmark: Load<FirstRun> | null;
}

export interface ScanState {
  readonly pluginId: string | null;
  readonly job: Uid | null;
  /** The latest `library.job` event of the scan. */
  readonly event: LibraryJobEvent | null;
  readonly error: { readonly code: string | null; readonly message: string } | null;
}

export interface AnalysisFailure {
  readonly track: Uid;
  readonly code: string;
  readonly message: string;
}

/** A library-wide analysis batch: started, paused (queued jobs withdrawn), resumed (re-queued), done. */
export interface AnalysisBatchState {
  readonly phase: "idle" | "starting" | "running" | "pausing" | "paused" | "done" | "failed";
  /** Whether the batch re-analyses songs that already have a result. */
  readonly force: boolean;
  readonly total: number;
  readonly done: number;
  readonly failures: readonly AnalysisFailure[];
  /** The stage of the job that reported last, for "Now: grid". */
  readonly stage: string | null;
  readonly error: { readonly code: string | null; readonly message: string } | null;
  /** When the batch last started running (`performance.now()`) and how many songs were done then: the base of its time left. */
  readonly since: { readonly at: number; readonly done: number } | null;
}

/**
 * What the machine says now, so a step's chip follows real state, not only the DJ's marks (null until read, or when the read failed):
 * the folders shared with running folder sources, the present songs, those without an analysis, and whether a controller has a mapping.
 */
export interface SetupFacts {
  readonly folders: number | null;
  readonly songs: number | null;
  readonly unanalysed: number | null;
  readonly controller: boolean | null;
}

/** Sources that read folders the DJ chooses (permission `user-selected`): Local files, and any plugin like it. */
export const folderSources = (plugins: readonly PluginInfo[]): readonly PluginInfo[] =>
  plugins.filter((plugin) => plugin.extensionPoints.includes("source") && plugin.permissions.folders.includes("user-selected"));

const RUNNING_SOURCE = new Set(["ready", "degraded", "starting"]);

/** Folders shared with folder sources that are on: a folder of a source that is off adds no music. */
export const sharedFolders = (plugins: readonly PluginInfo[]): number =>
  folderSources(plugins).filter((plugin) => RUNNING_SOURCE.has(plugin.lifecycle)).reduce((sum, plugin) => sum + (plugin.grantedFolders?.length ?? 0), 0);

/** A controller is set up when a mapping is pinned to a port or a plugged-in device opened with one. */
export const controllerSet = (snapshot: HardwareSnapshot): boolean => Object.keys(snapshot.pins).length > 0 || snapshot.devices.length > 0;

export interface SetupFlowState {
  readonly progress: SetupProgress;
  readonly facts: SetupFacts;
  /** False until the stored progress was read. */
  readonly loaded: boolean;
  readonly provision: ProvisionState;
  readonly scan: ScanState;
  /**
   * The latest scan event of every source since the app started, whoever started it (Setup, Settings, Plugins, the start-up scan, a
   * script), with when it arrived: the Plugins sheet's library index reads it, so it agrees with Settings.
   */
  readonly scans: Readonly<Record<string, { readonly event: LibraryJobEvent; readonly at: number }>>;
  readonly analysis: AnalysisBatchState;
}

export const keyOf = (asset: Asset): string => `${asset.kind}/${asset.id}`;
const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));
const codeOf = (error: unknown): string | null => (typeof error === "object" && error !== null && typeof (error as { code?: unknown }).code === "string" ? (error as { code: string }).code : null);
const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);

/** The code a refused registry command names: the domain's own (`unsupported_command`, `busy`, …) when it gave one. */
export const failureCode = (error: ControlFailure): string => error.domain_code ?? error.code;

const INITIAL_PROGRESS: SetupProgress = { marks: {}, current: "output", dismissed: false, secondsPerSong: null };
const INITIAL_ANALYSIS: AnalysisBatchState = { phase: "idle", force: false, total: 0, done: 0, failures: [], stage: null, error: null, since: null };

/** Songs finished before the running rate counts as a measurement (fewer swing too much to promise a time). */
const MEASURED_AFTER = 3;

/** Seconds per song measured since the batch last started running, or null while too few songs finished. */
export function measuredSecondsPerSong(batch: AnalysisBatchState, now: number): number | null {
  if (!batch.since) return null;
  const songs = batch.done - batch.since.done;
  return songs >= MEASURED_AFTER ? (now - batch.since.at) / 1000 / songs : null;
}
const DOCUMENT = "setup";

/** Reads the stored progress leniently: unknown steps and marks are dropped. */
export function readProgress(text: string): SetupProgress {
  const raw: unknown = JSON.parse(text);
  if (!isRecord(raw) || raw.v !== 1) throw new Error("not a Setup progress document");
  const marks: Partial<Record<StepId, StepMark>> = {};
  if (isRecord(raw.marks)) {
    for (const id of STEP_IDS) {
      const mark = raw.marks[id];
      if (mark === "done" || mark === "skipped") marks[id] = mark;
    }
  }
  const seconds = raw.seconds_per_song;
  return {
    marks, current: STEP_IDS.includes(raw.current as StepId) ? (raw.current as StepId) : "output", dismissed: raw.dismissed === true,
    secondsPerSong: typeof seconds === "number" && Number.isFinite(seconds) && seconds > 0 ? seconds : null,
  };
}

const writeProgress = (progress: SetupProgress): string => JSON.stringify({
  v: 1, marks: progress.marks, current: progress.current, dismissed: progress.dismissed, seconds_per_song: progress.secondsPerSong,
}, null, 2);

/** True when every model of the status is missing or broken: stems cannot split yet. */
export const noStemModel = (status: ProvisionStatus): boolean => !status.models.some((model) => model.state === "installed");

/** The plan's steps still waiting for the DJ to accept their licence: not installed, not installing and not declined. */
export function awaitingConsent(provision: ProvisionState): readonly Extract<SetupStep, { state: "needs_consent" }>[] {
  if (provision.plan.kind !== "ready") return [];
  return provision.plan.value.steps.filter((step): step is Extract<SetupStep, { state: "needs_consent" }> => {
    const key = keyOf(step.asset);
    return step.state === "needs_consent" && step.remaining_bytes > 0 && provision.jobs[key] === undefined && !provision.declined.includes(key);
  });
}

let serial = 0;
const newJobId = (kind: string) => `setup-${kind}-${Date.now().toString(36)}-${(serial += 1)}`;

type FlowServices = Pick<Services, "setup" | "library" | "commands" | "documents" | "system" | "host"> & { readonly analysis: AnalysisBridge };

/**
 * Setup's state outside the sheet: closing the sheet (or switching to Booth) keeps downloads, the scan and the analysis batch running and
 * their progress here, so reopening resumes where the DJ left (DESIGN.md, Setup: dismissible and resumable).
 */
export class SetupFlow {
  readonly state: Store<SetupFlowState>;
  private readonly stops: (() => void)[] = [];
  /** Analysis jobs of the batch: job id → track. */
  private analysisJobs = new Map<string, Uid>();
  /** Tracks of the batch that finished (done or failed), so a resume re-queues only the rest. */
  private readonly analysed = new Set<Uid>();
  private batchTracks: readonly Uid[] = [];

  constructor(private readonly services: FlowServices) {
    this.state = new Store<SetupFlowState>({
      progress: INITIAL_PROGRESS, loaded: false, facts: { folders: null, songs: null, unanalysed: null, controller: null },
      provision: { status: { kind: "pending" }, plan: { kind: "pending" }, jobs: {}, declined: [], refusal: null, benchmark: null },
      scan: { pluginId: null, job: null, event: null, error: null }, scans: {},
      analysis: INITIAL_ANALYSIS,
    });
    this.stops.push(services.setup.subscribe((event) => this.onProvision(event)));
    this.stops.push(services.library.subscribe((event) => { if (event.type === "library.job") this.onLibraryJob(event); }));
    this.stops.push(services.analysis.subscribe((event) => this.onAnalysis(event)));
    this.stops.push(services.library.subscribe((event) => {
      if (event.type === "library.changed" && (event.external || event.tracks)) this.refreshSongs();
    }));
    this.stops.push(services.host.onPluginsChanged(() => void this.refreshFolders()));
    this.stops.push(services.host.hardware.onNotice(() => void this.refreshController()));
    void this.loadProgress();
    void this.refreshProvision();
    void this.refreshFolders();
    this.refreshSongs();
    void this.refreshController();
  }

  // Facts ------------------------------------------------------------------------------------------------------------------------

  private setFact<K extends keyof SetupFacts>(key: K, value: SetupFacts[K]): void {
    this.patch("facts", (facts) => (facts[key] === value ? facts : { ...facts, [key]: value }));
  }

  async refreshFolders(): Promise<void> {
    try { this.setFact("folders", sharedFolders(await this.services.host.listPlugins())); } catch { this.setFact("folders", null); }
  }

  /** Called after a pin or any hardware notice: the controller step is done once a mapping is in use or pinned. */
  async refreshController(): Promise<void> {
    try { this.setFact("controller", controllerSet(await this.services.host.hardware.snapshot())); } catch { this.setFact("controller", null); }
  }

  private songsRead: Promise<void> | null = null;
  private songsAgain = false;

  /** Counts present songs and those without an analysis; a change while a count runs counts once more after it, not once per change. */
  private refreshSongs(): void {
    if (this.songsRead) {
      this.songsAgain = true;
      return;
    }
    const present = { field: "missing", op: "is", value: false } as const;
    this.songsRead = Promise.all([
      this.services.library.tracksQuery({ limit: 1, filter: { match: "all", rules: [present] } }),
      this.services.library.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: false }, present] } }),
    ]).then(([songs, unanalysed]) => {
      this.setFact("songs", songs.total);
      this.setFact("unanalysed", unanalysed.total);
    }, () => {
      this.setFact("songs", null);
      this.setFact("unanalysed", null);
    }).finally(() => {
      this.songsRead = null;
      if (this.songsAgain) {
        this.songsAgain = false;
        this.refreshSongs();
      }
    });
  }

  dispose(): void {
    this.stops.splice(0).forEach((stop) => stop());
  }

  private patch<K extends keyof SetupFlowState>(key: K, change: (value: SetupFlowState[K]) => SetupFlowState[K]): void {
    this.state.update((state) => ({ ...state, [key]: change(state[key]) }));
  }

  // Progress ------------------------------------------------------------------------------------------------------------------------

  private async loadProgress(): Promise<void> {
    let progress = INITIAL_PROGRESS;
    try {
      const text = await this.services.documents.read("settings", DOCUMENT);
      if (text !== null) progress = readProgress(text);
    } catch {
      progress = INITIAL_PROGRESS;
    }
    this.state.update((state) => ({ ...state, loaded: true, progress: { ...progress, marks: { ...progress.marks, ...state.progress.marks } } }));
  }

  private saveProgress(change: (progress: SetupProgress) => SetupProgress): void {
    this.patch("progress", change);
    void this.services.documents.write("settings", DOCUMENT, writeProgress(this.state.get().progress)).catch(() => undefined);
  }

  go(step: StepId): void {
    this.saveProgress((progress) => ({ ...progress, current: step }));
  }

  /** Marks a step and moves forward: to the next step not yet marked, else the next one (never back; the last stays). */
  mark(step: StepId, mark: StepMark): void {
    this.saveProgress((progress) => {
      const marks = { ...progress.marks, [step]: mark };
      const later = STEP_IDS.slice(STEP_IDS.indexOf(step) + 1);
      return { ...progress, marks, current: later.find((id) => !marks[id]) ?? later[0] ?? step };
    });
  }

  /**
   * Finish on the last step: marks the last step, every unmarked step whose work is visibly finished done, leaves a step whose work is
   * still running unmarked (its chip keeps following it: an analysis at 2 % is not done), skips every other one, and dismisses Setup.
   * Answers the steps it skipped, so the DJ hears once what was left.
   */
  finish(last: StepMark, verdict: (step: StepId) => "done" | "working" | "open"): readonly StepId[] {
    const before = this.state.get().progress.marks;
    const earlier = STEP_IDS.slice(0, -1).filter((id) => !before[id]);
    const skipped = earlier.filter((id) => verdict(id) === "open");
    const done = earlier.filter((id) => verdict(id) === "done");
    this.saveProgress((progress) => {
      const marks: Partial<Record<StepId, StepMark>> = { ...progress.marks };
      for (const id of skipped) marks[id] = "skipped";
      for (const id of done) marks[id] = "done";
      marks[STEP_IDS[STEP_IDS.length - 1]!] = last;
      return { ...progress, marks, dismissed: true };
    });
    return skipped;
  }

  /** "Finish later" and "Done": first run will not open Setup again; Settings still can. */
  dismiss(): void {
    this.saveProgress((progress) => ({ ...progress, dismissed: true }));
  }

  /** Setup from Settings: every step can be visited again; marks stay. */
  reopen(): void {
    this.saveProgress((progress) => ({ ...progress, dismissed: false }));
  }

  // Stem models, runtime and benchmark -------------------------------------------------------------------------------------------

  async refreshProvision(): Promise<void> {
    const { setup } = this.services;
    const fail = (error: unknown) => ({ kind: "failed" as const, code: codeOf(error), message: messageOf(error) });
    const [status, plan] = await Promise.all([
      setup.status().then((value) => ({ kind: "ready" as const, value }), fail),
      setup.plan({ analysis: true }).then((value) => ({ kind: "ready" as const, value }), fail),
    ]);
    this.patch("provision", (provision) => ({ ...provision, status, plan }));
  }

  private refuse(asset: Asset | null, error: unknown): void {
    this.patch("provision", (provision) => ({ ...provision, refusal: { asset: asset ? keyOf(asset) : null, code: codeOf(error), message: messageOf(error) } }));
  }

  private clearRefusal(): void {
    this.patch("provision", (provision) => ({ ...provision, refusal: null }));
  }

  /** Records the licence acceptance (the DJ ticked "I accept" first), then asks for the plan again. Answers whether it was recorded. */
  async accept(step: SetupStep): Promise<boolean> {
    if (!step.license) return false;
    this.clearRefusal();
    const response = await this.services.commands.run("stems.setup.consent", { asset: step.asset, spdx: step.license.spdx });
    if (!response.ok) {
      this.refuse(step.asset, Object.assign(new Error(response.error.message), { code: failureCode(response.error) }));
      return false;
    }
    this.patch("provision", (provision) => ({ ...provision, declined: provision.declined.filter((key) => key !== keyOf(step.asset)) }));
    await this.refreshProvision();
    return true;
  }

  decline(asset: Asset): void {
    this.patch("provision", (provision) => ({ ...provision, declined: [...new Set([...provision.declined, keyOf(asset)])] }));
  }

  /** Takes back a decline: the consent question shows again. */
  reconsider(asset: Asset): void {
    this.patch("provision", (provision) => ({ ...provision, declined: provision.declined.filter((key) => key !== keyOf(asset)) }));
  }

  /** Starts (or resumes: the bridge keeps partial downloads) one asset's install. */
  async install(asset: Asset): Promise<void> {
    this.clearRefusal();
    const jobId = newJobId("install");
    this.patch("provision", (provision) => ({
      ...provision,
      jobs: { ...provision.jobs, [keyOf(asset)]: { jobId, asset, phase: "starting", doneBytes: 0, totalBytes: 0, resumedBytes: 0, error: null } },
    }));
    try {
      await this.services.setup.install(jobId, asset, { acceptUnverifiedLicense: false });
    } catch (error) {
      this.patch("provision", (provision) => {
        const { [keyOf(asset)]: _dropped, ...jobs } = provision.jobs;
        return { ...provision, jobs };
      });
      this.refuse(asset, error);
    }
  }

  /** Installs every ready step of the plan that still has bytes to fetch and was not declined. */
  async installAll(): Promise<void> {
    const plan = this.state.get().provision.plan;
    if (plan.kind !== "ready") return;
    const { declined, jobs } = this.state.get().provision;
    for (const step of plan.value.steps) {
      const key = keyOf(step.asset);
      const running = jobs[key] && ["starting", "download", "verify"].includes(jobs[key]!.phase);
      if (step.state === "ready" && step.remaining_bytes > 0 && !declined.includes(key) && !running) await this.install(step.asset);
    }
  }

  async cancel(asset: Asset): Promise<void> {
    const job = this.state.get().provision.jobs[keyOf(asset)];
    if (!job) return;
    try {
      await this.services.setup.cancel(job.jobId);
    } catch (error) {
      this.refuse(asset, error);
    }
  }

  /** `blocked` with `source_missing`: the DJ picks a sources file, then the plan is asked again. */
  async chooseSources(): Promise<void> {
    this.clearRefusal();
    const path = await this.services.system.pickFile({ title: "Choose a model sources file", filters: [{ name: "Sources file", extensions: ["json"] }] });
    if (path === null) return;
    try {
      await this.services.setup.useSources(path);
      await this.refreshProvision();
    } catch (error) {
      this.refuse(null, error);
    }
  }

  /** `blocked`: the DJ picks the weights by hand; they are verified against the pinned hash and report like a download. */
  async chooseFile(asset: Asset): Promise<void> {
    this.clearRefusal();
    const path = await this.services.system.pickFile({ title: "Choose the model file", filters: [{ name: "Model", extensions: ["onnx", "ort", "zip"] }] });
    if (path === null) return;
    const jobId = newJobId("import");
    this.patch("provision", (provision) => ({
      ...provision,
      jobs: { ...provision.jobs, [keyOf(asset)]: { jobId, asset, phase: "starting", doneBytes: 0, totalBytes: 0, resumedBytes: 0, error: null } },
    }));
    try {
      await this.services.setup.importFile(jobId, asset, path);
    } catch (error) {
      this.refuse(asset, error);
    }
  }

  /**
   * Verifies the model and measures every provider (`stems.benchmark`, the first run of docs/stems.md). Stored results are reused unless
   * `again`: then each installed runtime is measured anew (`benchmark` with `force`) before the selection is read.
   */
  async benchmark(again: boolean): Promise<void> {
    this.patch("provision", (provision) => ({ ...provision, benchmark: { kind: "pending" } }));
    const { plan, status } = this.state.get().provision;
    const modelId = plan.kind === "ready" ? plan.value.model_id : null;
    try {
      if (again && modelId !== null && status.kind === "ready") {
        const providers = status.value.runtime_packs.filter((pack) => pack.state === "installed" || pack.state === "unmanaged").map((pack) => pack.provider);
        for (const provider of new Set(providers)) await this.services.setup.benchmark(modelId, provider, true);
      }
    } catch (error) {
      this.patch("provision", (provision) => ({ ...provision, benchmark: { kind: "failed", code: codeOf(error), message: messageOf(error) } }));
      return;
    }
    const response = await this.services.commands.run("stems.benchmark", modelId !== null ? { model_id: modelId } : {});
    const benchmark: Load<FirstRun> = response.ok
      ? { kind: "ready", value: response.result as FirstRun }
      : { kind: "failed", code: failureCode(response.error), message: response.error.message };
    this.patch("provision", (provision) => ({ ...provision, benchmark }));
    if (response.ok) await this.refreshProvision();
  }

  private onProvision(event: ProvisionEvent): void {
    const key = keyOf(event.asset);
    const job = this.state.get().provision.jobs[key];
    if (!job || job.jobId !== event.job_id) return;
    const next: AssetJob = (() => {
      switch (event.type) {
        case "provision.started": return { ...job, phase: "download", totalBytes: event.total_bytes, resumedBytes: event.resumed_bytes, doneBytes: event.resumed_bytes };
        case "provision.progress": return { ...job, phase: event.stage, doneBytes: event.done_bytes, totalBytes: event.total_bytes };
        case "provision.done": return { ...job, phase: "done", doneBytes: job.totalBytes, error: null };
        case "provision.failed": return { ...job, phase: "failed", error: { code: event.error_code, message: event.message } };
        case "provision.cancelled": return { ...job, phase: "cancelled" };
      }
    })();
    this.patch("provision", (provision) => ({ ...provision, jobs: { ...provision.jobs, [key]: next } }));
    if (event.type === "provision.done" || event.type === "provision.failed" || event.type === "provision.cancelled") void this.refreshProvision();
  }

  // Music folder scan ----------------------------------------------------------------------------------------------------------------

  async scan(pluginId: string): Promise<void> {
    this.patch("scan", () => ({ pluginId, job: null, event: null, error: null }));
    const response = await this.services.commands.run("library.scan", { plugin_id: pluginId });
    if (!response.ok) {
      this.patch("scan", (scan) => ({ ...scan, error: { code: failureCode(response.error), message: response.error.message } }));
      return;
    }
    const job = (response.result as { readonly job: Uid }).job;
    this.patch("scan", (scan) => ({ ...scan, job }));
  }

  async cancelScan(): Promise<void> {
    const { job } = this.state.get().scan;
    if (!job) return;
    try {
      await this.services.library.jobCancel(job);
    } catch (error) {
      this.patch("scan", (scan) => ({ ...scan, error: { code: codeOf(error), message: messageOf(error) } }));
    }
  }

  private onLibraryJob(event: LibraryJobEvent): void {
    if (event.kind === "scan" && event.source) {
      const source = event.source;
      this.patch("scans", (scans) => ({ ...scans, [source]: { event, at: Date.now() } }));
    }
    const { scan } = this.state.get();
    // The scan's job id arrives with the command's answer; events of a scan of the same source before that belong to it too.
    if (event.kind !== "scan" || (scan.job ? event.job !== scan.job : event.source !== scan.pluginId)) return;
    this.patch("scan", (current) => ({ ...current, job: event.job, event }));
  }

  // Library analysis -------------------------------------------------------------------------------------------------------------------

  /** How many songs `analyse(false)` would queue: present songs without an analysis. */
  async countUnanalysed(): Promise<number> {
    const page = await this.services.library.tracksQuery({
      limit: 1, filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: false }, { field: "missing", op: "is", value: false }] },
    });
    return page.total;
  }

  /** Keeps the batch's measured pace for the next estimate on this machine. */
  private rememberPace(): void {
    const seconds = measuredSecondsPerSong(this.state.get().analysis, performance.now());
    if (seconds !== null) this.saveProgress((progress) => ({ ...progress, secondsPerSong: seconds }));
  }

  /** Queues every song without an analysis (with `force`, every song) at batch priority. */
  async analyse(force: boolean): Promise<void> {
    this.analysisJobs = new Map();
    this.analysed.clear();
    this.patch("analysis", () => ({ ...INITIAL_ANALYSIS, phase: "starting", force }));
    const response = await this.services.commands.run("analysis.run", force ? { all: true, force: true } : { all: true });
    if (!response.ok) {
      this.patch("analysis", (analysis) => ({ ...analysis, phase: "failed", error: { code: failureCode(response.error), message: response.error.message } }));
      return;
    }
    const { jobs } = response.result as { readonly jobs: readonly { readonly job_id: string; readonly track: Uid }[] };
    this.batchTracks = jobs.map((job) => job.track);
    this.track(jobs);
    this.patch("analysis", (analysis) => ({ ...analysis, phase: jobs.length === 0 ? "done" : "running", total: jobs.length, since: { at: performance.now(), done: 0 } }));
  }

  private track(jobs: readonly { readonly job_id: string; readonly track: Uid }[]): void {
    for (const job of jobs) this.analysisJobs.set(job.job_id, job.track);
  }

  /** Withdraws the batch's unfinished jobs; finished results stay. Resume queues the rest again. */
  async pauseAnalysis(): Promise<void> {
    if (this.state.get().analysis.phase !== "running") return;
    this.rememberPace();
    this.patch("analysis", (analysis) => ({ ...analysis, phase: "pausing", since: null }));
    const open = [...this.analysisJobs.keys()];
    this.analysisJobs = new Map();
    await Promise.all(open.map((job) => this.services.analysis.cancel(job).catch(() => undefined)));
    this.patch("analysis", (analysis) => ({ ...analysis, phase: "paused", stage: null }));
  }

  async resumeAnalysis(): Promise<void> {
    const { phase, force } = this.state.get().analysis;
    if (phase !== "paused") return;
    const rest = this.batchTracks.filter((track) => !this.analysed.has(track));
    if (rest.length === 0) {
      this.patch("analysis", (analysis) => ({ ...analysis, phase: "done" }));
      return;
    }
    this.patch("analysis", (analysis) => ({ ...analysis, phase: "starting" }));
    try {
      const { jobs } = await this.services.analysis.batch({ tracks: rest }, force ? { force: true } : {});
      this.track(jobs);
      this.patch("analysis", (analysis) => ({ ...analysis, phase: "running", since: { at: performance.now(), done: analysis.done } }));
    } catch (error) {
      this.patch("analysis", (analysis) => ({ ...analysis, phase: "failed", error: { code: codeOf(error), message: messageOf(error) } }));
    }
  }

  private onAnalysis(event: AnalysisEvent): void {
    const track = this.analysisJobs.get(event.job_id);
    if (track === undefined) return;
    if (event.type === "analysis.progress") {
      this.patch("analysis", (analysis) => ({ ...analysis, stage: event.stage }));
      return;
    }
    if (event.type !== "analysis.done" && event.type !== "analysis.failed" && event.type !== "analysis.cancelled") return;
    this.analysisJobs.delete(event.job_id);
    if (event.type === "analysis.cancelled") return;
    this.analysed.add(track);
    this.patch("analysis", (analysis) => {
      const failures = event.type === "analysis.failed" ? [...analysis.failures, { track, code: event.error_code, message: event.message }] : analysis.failures;
      const done = analysis.done + 1;
      return { ...analysis, done, failures, phase: done >= analysis.total ? "done" : analysis.phase };
    });
    if (this.state.get().analysis.phase === "done") this.rememberPace();
  }
}

const flows = new WeakMap<object, SetupFlow>();

/** The one Setup flow of a window (keyed by its setup bridge), shared by the Setup sheet and Settings. */
export function setupFlowFor(services: FlowServices): SetupFlow {
  let flow = flows.get(services.setup);
  if (!flow) {
    flow = new SetupFlow(services);
    flows.set(services.setup, flow);
  }
  return flow;
}
