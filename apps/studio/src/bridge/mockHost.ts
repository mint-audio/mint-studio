import { analysisResultOf, DEMO_GPU, demoCatalog, gridBeats, hashHex, LOCAL_SOURCE as LOCAL_ID, MINT_SOURCE as MINT_ID, sourceTrack, STEM_MODEL, type CatalogEntry } from "./mock/catalog";
import type { MockAnalysis } from "./mock/analysis";
import type { MockLibrary } from "./mock/library";
import type { MockSetup } from "./mock/setup";
import { HostError, type Accelerator, type HardwareBridge, type HardwareNotice, type HardwareSnapshot, type AuthState, type HostBridge, type PluginInfo, type PreparedTrack, type SourceBrowse, type StemJobEvent, type Track } from "./host";
import type { EngineBridge } from "./engine";
import { MockAutomix } from "./mock/automix";

export interface MockHostOptions {
  /** Milliseconds each call takes; 0 in tests. */
  readonly latencyMs?: number;
  readonly splitMs?: number;
  /** The library a finished split marks (`has_stems`), when the demo runs. */
  readonly library?: MockLibrary;
  /** The engine the set player drives when a set plays; without one a set only reports itself running. */
  readonly engine?: EngineBridge;
  /** The analysis a prep job analyses through and whose stems waveforms a finished split makes available. */
  readonly analysis?: MockAnalysis;
  /** Stem setup: a split fails with `model_missing` while it has no stem model installed. */
  readonly setup?: MockSetup;
  /** A first run: no song's stems are in the cache yet (the demo's catalog otherwise has some split). */
  readonly firstRun?: boolean;
}

/** Where the nominal grid of a track the catalog does not know starts, in seconds. */
const FIRST_BEAT = 0.2;

/** The sources list the shared demo catalog: local files first, then the Mint server's tracks. */
const sourceEntries = (pluginId: string): readonly CatalogEntry[] => demoCatalog().filter((entry) => entry.plugin_id === pluginId);

const INITIAL_PLUGINS: readonly PluginInfo[] = [
  {
    id: MINT_ID, version: "0.1.0", name: "Mint", description: "Browse your Mint server's library.", extensionPoints: ["source"],
    permissions: { network: ["mint.example.test"], folders: [], keychain: ["token"] }, lifecycle: "ready", capabilities: ["browse", "search", "metadata", "likes.read"],
    auth: { kind: "oidc-pkce" },
  },
  {
    id: LOCAL_ID, version: "0.1.0", name: "Local files", description: "Songs from folders you choose.", extensionPoints: ["source"],
    permissions: { network: [], folders: ["user-selected", "plugin-data"], keychain: [] }, lifecycle: "ready", capabilities: ["browse", "search", "metadata", "resolve", "index", "locate"],
    auth: { kind: "folder", multiple: true },
  },
  {
    id: "example-effects", version: "0.3.2", name: "Example effects pack", description: "Echo and filter units.", extensionPoints: ["effect"],
    permissions: { network: [], folders: ["plugin-data"], keychain: [] }, lifecycle: "failed", statusMessage: "The process exited with code 1 after 3 restarts.",
  },
  {
    id: "night-theme", version: "1.0.0", name: "Night theme", description: "A dark theme with a violet accent.", extensionPoints: ["theme"],
    permissions: { network: [], folders: [], keychain: [] }, lifecycle: "disabled",
  },
];

class MockHardware implements HardwareBridge {
  private readonly notices = new Set<(notice: HardwareNotice) => void>();
  private pins: Record<string, string> = {};

  async snapshot(): Promise<HardwareSnapshot> {
    return {
      running: true,
      ports: { inputs: ["Mock Controller 1"], outputs: [], error: null },
      devices: [],
      mappings: [{ id: "org.mint.mapping.generic-2ch", name: "Generic 2-channel controller", version: "1.0.0", origin: "shipped", priority: 0 }],
      failures: [],
      pins: this.pins,
      learning: [],
      captured: [],
      notices: [],
    };
  }

  async pin(port: string, mapping: string | null): Promise<void> {
    const { [port]: _removed, ...rest } = this.pins;
    this.pins = mapping ? { ...rest, [port]: mapping } : rest;
  }

  async learnStart(): Promise<void> {
    throw new Error("The mock host has no MIDI devices to learn from.");
  }

  async learnCancel(): Promise<void> {}

  async learnAssign(): Promise<string> {
    throw new Error("The mock host has no MIDI devices to learn from.");
  }

  onNotice(listener: (notice: HardwareNotice) => void): () => void {
    this.notices.add(listener);
    return () => this.notices.delete(listener);
  }

  /** Test control: delivers a notice as the shell's `hardware://notice` would (a controller press, a hot-plug). */
  notify(notice: HardwareNotice): void {
    for (const listener of this.notices) listener(notice);
  }
}

/** In-memory host with fictional plugins and tracks. It answers like docs/plugin-api.md says a host would; it does no real work. */
export class MockHost implements HostBridge {
  readonly label = "Mock host (fictional plugins)";
  private plugins: PluginInfo[] = INITIAL_PLUGINS.map((plugin) => ({ ...plugin }));
  readonly hardware = new MockHardware();
  readonly automix: MockAutomix;
  private readonly auth = new Map<string, AuthState>([[MINT_ID, { state: "signed-out" }]]);
  private readonly changed = new Set<() => void>();
  private readonly stemListeners = new Set<(event: StemJobEvent) => void>();
  private readonly cached = new Set<string>();
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private readonly entries = new Map<string, Map<string, CatalogEntry>>(
    [LOCAL_ID, MINT_ID].map((id) => [id, new Map(sourceEntries(id).map((entry) => [entry.track_id, entry]))]),
  );
  private readonly sourceTracks = new Map<string, Track[]>([LOCAL_ID, MINT_ID].map((id) => [id, sourceEntries(id).map(sourceTrack)]));
  private readonly libraryLink: MockLibrary | undefined;
  private readonly analysis: MockAnalysis | undefined;
  private readonly setup: MockSetup | undefined;
  private failNextSplit = false;
  private readonly latencyMs: number;
  private readonly splitMs: number;

  constructor(options: MockHostOptions = {}) {
    this.latencyMs = options.latencyMs ?? 250;
    this.splitMs = options.splitMs ?? 2400;
    this.libraryLink = options.library;
    this.analysis = options.analysis;
    this.setup = options.setup;
    this.automix = new MockAutomix(options.engine ?? null, this.latencyMs);
    if (!options.firstRun) for (const source of this.entries.values()) for (const entry of source.values()) if (entry.hasStems) this.cached.add(entry.track_id);
  }

  async listPlugins(): Promise<readonly PluginInfo[]> {
    await this.delay();
    return this.plugins;
  }

  async setPluginEnabled(id: string, enabled: boolean): Promise<void> {
    await this.delay();
    const plugin = this.plugin(id);
    if (!enabled) return this.update(id, { lifecycle: "disabled" });
    if (plugin.lifecycle !== "disabled") return;
    this.update(id, { lifecycle: "starting" });
    this.later(this.latencyMs + 300, () => this.update(id, { lifecycle: "ready" }));
  }

  async retryPlugin(id: string): Promise<void> {
    await this.delay();
    this.plugin(id);
    this.update(id, { lifecycle: "starting" });
    // The mock effects pack keeps crashing, so Retry shows the failed state again with the reason.
    this.later(this.latencyMs + 400, () => this.update(id, id === "example-effects" ? { lifecycle: "failed" } : { lifecycle: "ready" }));
  }

  onPluginsChanged(listener: () => void): () => void {
    this.changed.add(listener);
    return () => this.changed.delete(listener);
  }

  async authState(pluginId: string): Promise<AuthState> {
    await this.delay();
    const plugin = this.plugin(pluginId);
    // As the shell: a folder or no-auth source has no account to report.
    if (plugin.auth?.kind !== "oidc-pkce" && plugin.auth?.kind !== "token") throw new HostError("unsupported", plugin.id, plugin.name, `${plugin.name} has no account.`);
    return this.auth.get(pluginId) ?? { state: "signed-in", account: { id: "local", name: "This computer" } };
  }

  async signIn(pluginId: string): Promise<AuthState> {
    await this.delay();
    this.plugin(pluginId);
    const next: AuthState = { state: "signed-in", account: { id: "acct-1", name: "Test Account" } };
    this.auth.set(pluginId, next);
    return next;
  }

  async search(pluginId: string, query: string): Promise<SourceBrowse> {
    await this.delay();
    const plugin = this.plugin(pluginId);
    this.assertRunning(plugin);
    if ((this.auth.get(pluginId) ?? { state: "signed-in" }).state !== "signed-in") throw new HostError("unauthenticated", plugin.id, plugin.name, "Sign in to browse this source.");
    const needle = query.trim().toLowerCase();
    const tracks = (this.sourceTracks.get(pluginId) ?? []).filter((track) => `${track.title} ${track.artist} ${track.album ?? ""}`.toLowerCase().includes(needle));
    return { tracks, stemReady: new Set(tracks.filter((track) => this.cached.has(track.id)).map((track) => track.id)) };
  }

  async configurePlugin(id: string, settings: Readonly<Record<string, string | number | boolean>>): Promise<void> {
    await this.delay();
    this.plugin(id);
    const current = this.plugin(id).settings ?? [];
    this.update(id, { settings: current.map((setting) => ({ ...setting, value: settings[setting.key] ?? setting.value ?? null })) });
  }

  async grantFolder(id: string): Promise<string | null> {
    await this.delay();
    const plugin = this.plugin(id);
    const folder = "C:\\Music (mock folder)";
    this.update(id, { grantedFolders: [...new Set([...(plugin.grantedFolders ?? []), folder])] });
    return folder;
  }

  async revokeFolder(id: string, folder: string): Promise<void> {
    await this.delay();
    this.update(id, { grantedFolders: (this.plugin(id).grantedFolders ?? []).filter((one) => one !== folder) });
  }

  async signOut(pluginId: string): Promise<void> {
    await this.delay();
    this.plugin(pluginId);
    this.auth.set(pluginId, { state: "signed-out" });
  }

  async prepareTrack(pluginId: string, track: Track, jobId: string): Promise<PreparedTrack> {
    await this.delay();
    const plugin = this.plugin(pluginId);
    this.assertRunning(plugin);
    if (!plugin.capabilities?.includes("resolve")) throw new HostError("unsupported", plugin.id, plugin.name, "This source is browse-only: its songs cannot be loaded on a deck yet.");
    const entry = this.entries.get(pluginId)?.get(track.id);
    if (entry?.missing) throw new HostError("not_found", plugin.id, plugin.name, `The file of "${track.title}" is missing (${entry.file?.path ?? track.id}). Relocate it in the library.`);
    const job_id = jobId;
    const stems = { track_hash: entry?.hash ?? hashHex(`${pluginId}/${track.id}`), model_id: STEM_MODEL };
    const seconds = entry ? entry.durationMs / 1000 : track.durationSec ?? 180;
    // A beatless track (no tempo known) has no grid, as analysis gives `grid: null`: the deck loads gridless.
    const bpm = entry ? entry.bpm : track.bpm ?? null;
    const firstBeat = entry?.firstBeat ?? FIRST_BEAT;
    const beats = entry ? gridBeats(entry) : bpm === null ? [] : Array.from({ length: Math.ceil((seconds * bpm) / 60) }, (_, at) => firstBeat + (at * 60) / bpm);
    const beat_grid = bpm === null ? null : { beats, bpm, downbeat_index: 0, beats_per_bar: 4 };
    this.stemEvent({ type: "prep.stage", job_id, stage: "decode" });
    this.stemEvent({ type: "prep.stage", job_id, stage: "analyse" });
    // The shell analyses at deck priority, or takes the cached analysis, and announces the mix load; the mock knows catalog tracks only.
    if (entry) {
      const analysis = (await this.analysis?.result(stems.track_hash)) ?? analysisResultOf(entry, new Date().toISOString());
      this.analysis?.recordPrep(`prep:${job_id}`, analysis, { plugin_id: pluginId, track_id: track.id });
      const mix = { path: entry.file?.path ?? `/mock/${pluginId}/${track.id}.flac`, track_hash: stems.track_hash };
      this.stemEvent({ type: "prep.analysed", job_id, track_hash: stems.track_hash, mix, beat_grid, gain_db: analysis.loudness.gain_db, analysis });
    }
    this.stemEvent({ type: "prep.stage", job_id, stage: "stems" });
    // The stems cache outlives a page load as the shell's does on disk: the library's `has_stems`, which a reload keeps, stands for it.
    const hit = this.cached.has(track.id) || (await this.splitInLibrary(pluginId, track.id));
    if (!hit && this.setup && !this.setup.stemModelInstalled()) {
      this.stemEvent({ type: "stems.failed", job_id, error_code: "model_missing", message: `The stem model ${STEM_MODEL} is not installed.` });
      throw new HostError("unavailable", "stems", "Stem splitter", `The stem model ${STEM_MODEL} is not installed: install it in Setup to split "${track.title}".`);
    }
    this.stemEvent({ type: "stems.started", job_id, ...stems, provider: "cuda", device: DEMO_GPU });
    if (hit) this.stemEvent({ type: "stems.done", job_id, ...stems, cached: true });
    else {
      await this.split(job_id, stems, track);
      if (this.libraryLink) {
        const link = this.libraryLink;
        link.tracksLookup({ plugin_id: pluginId, track_id: track.id }).then((stored) => link.markStems(stored.uid), () => undefined);
      }
    }
    this.cached.add(track.id);
    this.analysis?.markSplit(stems.track_hash, stems.model_id);
    this.stemEvent({ type: "prep.stage", job_id, stage: "ready" });
    return {
      track: { plugin_id: pluginId, track_id: track.id }, stems, duration_seconds: seconds, job_id, beat_grid,
      grid_trust: entry && bpm !== null ? entry.gridTrust : null,
    };
  }

  private async splitInLibrary(pluginId: string, trackId: string): Promise<boolean> {
    if (!this.libraryLink) return false;
    return this.libraryLink.tracksLookup({ plugin_id: pluginId, track_id: trackId }).then((stored) => stored.flags.has_stems, () => false);
  }

  onStemJob(listener: (event: StemJobEvent) => void): () => void {
    this.stemListeners.add(listener);
    return () => this.stemListeners.delete(listener);
  }

  async accelerators(): Promise<readonly Accelerator[]> {
    await this.delay();
    return [
      { provider: "cuda", state: "active" },
      { provider: "directml", state: "available" },
      { provider: "cpu", state: "available" },
      { provider: "coreml", state: "unavailable", reason: "Core ML runs on macOS only." },
    ];
  }

  failNextStemJob(): void {
    this.failNextSplit = true;
  }

  dispose(): void {
    for (const timer of this.timers) clearTimeout(timer);
    this.timers.clear();
    this.changed.clear();
    this.stemListeners.clear();
  }

  private async split(job_id: string, stems: { track_hash: string; model_id: string }, track: Track): Promise<void> {
    const steps = 12;
    const stages = ["load", "split", "encode"] as const;
    for (let step = 1; step <= steps; step += 1) {
      await new Promise<void>((resolve) => this.later(this.splitMs / steps, resolve));
      if (this.failNextSplit && step === 6) {
        this.failNextSplit = false;
        this.stemEvent({ type: "stems.failed", job_id, error_code: "out_of_memory", message: `Ran out of memory splitting "${track.title}".` });
        throw new HostError("internal", "stems", "Stem splitter", `Ran out of GPU memory splitting "${track.title}" on ${DEMO_GPU}.`);
      }
      this.stemEvent({ type: "stems.progress", job_id, stage: stages[Math.min(2, Math.floor((step - 1) / 4))]!, fraction: step / steps, eta_seconds: ((steps - step) * this.splitMs) / steps / 1000 });
    }
    this.stemEvent({ type: "stems.done", job_id, ...stems, cached: false, rtf: 22.4 });
  }

  private stemEvent(event: StemJobEvent): void {
    for (const listener of [...this.stemListeners]) listener(event);
  }

  private plugin(id: string): PluginInfo {
    const plugin = this.plugins.find((one) => one.id === id);
    if (!plugin) throw new HostError("not_found", id, id, `No plugin "${id}" is installed.`);
    return plugin;
  }

  private assertRunning(plugin: PluginInfo): void {
    if (plugin.lifecycle === "disabled") throw new HostError("unavailable", plugin.id, plugin.name, `${plugin.name} is disabled. Enable it in Plugins.`);
    if (plugin.lifecycle !== "ready" && plugin.lifecycle !== "degraded") throw new HostError("unavailable", plugin.id, plugin.name, `${plugin.name} is ${plugin.lifecycle}.`);
  }

  private update(id: string, change: Partial<PluginInfo>): void {
    this.plugins = this.plugins.map((plugin) => (plugin.id === id ? { ...plugin, ...change } : plugin));
    for (const listener of [...this.changed]) listener();
  }

  private delay(): Promise<void> {
    return this.latencyMs === 0 ? Promise.resolve() : new Promise((resolve) => this.later(this.latencyMs, resolve));
  }

  private later(ms: number, run: () => void): void {
    const timer = setTimeout(() => { this.timers.delete(timer); run(); }, ms);
    this.timers.add(timer);
  }
}
