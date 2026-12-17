import { AutomixError, HostError, type Accelerator, type AutomixArrangement, type AutomixBridge, type HardwareBridge, type HardwareNotice, type HardwareSnapshot, type AuthState, type HostBridge, type PluginInfo, type PreparedTrack, type SourceBrowse, type StemJobEvent, type Track } from "./host";
import type { StemCacheRef } from "./engine";
import { mockWaveform } from "./mockWaveform";
import { parseWaveform, type WaveformData } from "./waveform";

export interface MockHostOptions {
  /** Milliseconds each call takes; 0 in tests. */
  readonly latencyMs?: number;
  readonly splitMs?: number;
}

const LOCAL_ID = "local-files";
const FIRST_BEAT = 0.2;
const MINT_ID = "mint";
const ADJECTIVES = ["Amber", "Hollow", "Neon", "Quiet", "Velvet", "Paper", "Static", "Golden", "Midnight", "Slow"];
const NOUNS = ["Harbor", "Signal", "Garden", "Engine", "Lantern", "Circuit", "Meadow", "Orbit", "Station", "Echo"];
const ARTISTS = ["The Test Cards", "Fictional Friends", "Sample Rate", "Low Latency", "Dry Run"];
const KEYS = ["1A", "4A", "6B", "8A", "9B", "11A"];

/** Fictional library: generated, never real titles or private data. */
const makeTracks = (prefix: string, count: number): Track[] =>
  Array.from({ length: count }, (_, at) => ({
    id: `${prefix}-${at + 1}`,
    title: `${ADJECTIVES[at % ADJECTIVES.length]} ${NOUNS[(at * 3) % NOUNS.length]}`,
    artist: ARTISTS[at % ARTISTS.length]!,
    album: `Test Set ${(at % 4) + 1}`,
    durationSec: 150 + ((at * 37) % 150),
    bpm: 100 + ((at * 7) % 50),
    key: KEYS[at % KEYS.length]!,
  }));

const hashHex = (text: string): string => {
  let out = "";
  for (let round = 0; out.length < 64; round += 1) {
    let h = 2166136261 ^ round;
    for (const char of text) h = Math.imul(h ^ char.charCodeAt(0), 16777619);
    out += (h >>> 0).toString(16).padStart(8, "0");
  }
  return out.slice(0, 64);
};

const INITIAL_PLUGINS: readonly PluginInfo[] = [
  {
    id: MINT_ID, version: "0.1.0", name: "Mint", description: "Browse your Mint server's library.", extensionPoints: ["source"],
    permissions: { network: ["mint.example.test"], folders: [], keychain: ["token"] }, lifecycle: "ready", capabilities: ["browse", "search", "metadata", "likes.read"],
  },
  {
    id: LOCAL_ID, version: "0.1.0", name: "Local files", description: "Songs from folders you choose.", extensionPoints: ["source"],
    permissions: { network: [], folders: ["user-selected", "plugin-data"], keychain: [] }, lifecycle: "ready", capabilities: ["browse", "search", "metadata", "resolve"],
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
}

/** Lays the tracks end to end with a fade between them. It is a stand-in for `crates/automix`, which only the Rust host runs. */
class MockAutomix implements AutomixBridge {
  private running = false;

  async plan(request: Parameters<AutomixBridge["plan"]>[0]): Promise<AutomixArrangement> {
    const usable = request.tracks.filter((track) => track.stems.state === "ready");
    if (usable.length === 0) throw new AutomixError("no_usable_track", "No track with ready stems to place.", []);
    const base = request.base;
    const songs = usable.map((track, at) => {
      const kept = base?.songs.find((song) => song.locked && song.track.track_id === track.track.track_id);
      return kept ?? {
        id: `song-${at + 1}`, track: track.track, track_hash: track.track_hash, model_id: track.stems.model_id ?? "mock-4stem", at_beat: at * 64, start_beat: 0, beats: 64,
        counting: 1, shift_semitones: 0, locked: false, origin: "auto" as const,
      };
    });
    return {
      schema_version: 1, id: "mock-arrangement", revision: (base?.revision ?? 0) + 1, songs, total_beats: songs.length * 64, diagnostics: [],
      transitions: songs.slice(1).map((song, at) => ({ id: `t-${at + 1}`, kind: "fade", from_song: songs[at]!.id, to_song: song.id, at_beat: song.at_beat, beats: 16, locked: false, origin: "auto" as const })),
    };
  }

  async apply(arrangement: AutomixArrangement) {
    this.running = true;
    return { commands: arrangement.songs.length * 8, warnings: [] };
  }

  async stop(): Promise<void> {
    this.running = false;
  }

  async status() {
    return { active: this.running, total: 0, sent: 0, waiting: 0, pending: 0 };
  }
}

/** In-memory host with fictional plugins and tracks. It answers like docs/plugin-api.md says a host would; it does no real work. */
export class MockHost implements HostBridge {
  readonly label = "Mock host (fictional plugins)";
  private plugins: PluginInfo[] = INITIAL_PLUGINS.map((plugin) => ({ ...plugin }));
  readonly hardware = new MockHardware();
  readonly automix = new MockAutomix();
  private readonly auth = new Map<string, AuthState>([[MINT_ID, { state: "signed-out" }]]);
  private readonly changed = new Set<() => void>();
  private readonly stemListeners = new Set<(event: StemJobEvent) => void>();
  private readonly cached = new Set<string>();
  /** What `waveform` draws for each prepared track hash. */
  private readonly shapes = new Map<string, { seconds: number; bpm: number; firstBeat: number }>();
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private readonly library = new Map<string, Track[]>([[LOCAL_ID, makeTracks("local", 400)], [MINT_ID, makeTracks("mint", 60)]]);
  private failNextSplit = false;
  private readonly latencyMs: number;
  private readonly splitMs: number;

  constructor(options: MockHostOptions = {}) {
    this.latencyMs = options.latencyMs ?? 250;
    this.splitMs = options.splitMs ?? 2400;
    for (const track of this.library.get(LOCAL_ID)!.slice(0, 20)) this.cached.add(track.id);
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
    this.plugin(pluginId);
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
    const tracks = (this.library.get(pluginId) ?? []).filter((track) => `${track.title} ${track.artist}`.toLowerCase().includes(needle));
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
    const job_id = jobId;
    const stems = { track_hash: hashHex(`${pluginId}/${track.id}`), model_id: "mock-4stem" };
    const hit = this.cached.has(track.id);
    this.stemEvent({ type: "stems.started", job_id, ...stems, provider: "cpu", device: "Mock CPU" });
    if (hit) this.stemEvent({ type: "stems.done", job_id, ...stems, cached: true });
    else await this.split(job_id, stems, track);
    this.cached.add(track.id);
    const bpm = track.bpm ?? 120;
    this.shapes.set(stems.track_hash, { seconds: track.durationSec ?? 180, bpm, firstBeat: FIRST_BEAT });
    const count = Math.ceil(((track.durationSec ?? 180) * bpm) / 60);
    return { track: { plugin_id: pluginId, track_id: track.id }, stems, duration_seconds: track.durationSec ?? 180, beat_grid: { beats: Array.from({ length: count }, (_, at) => FIRST_BEAT + (at * 60) / bpm), bpm, downbeat_index: 0, beats_per_bar: 4 }, job_id };
  }

  onStemJob(listener: (event: StemJobEvent) => void): () => void {
    this.stemListeners.add(listener);
    return () => this.stemListeners.delete(listener);
  }

  async waveform(stems: StemCacheRef): Promise<WaveformData> {
    await this.delay();
    const shape = this.shapes.get(stems.track_hash);
    if (!shape) throw new HostError("not_found", "stems", "Waveform", "The stems of this track are not split yet.");
    return parseWaveform(mockWaveform(stems.track_hash, shape.seconds, shape.bpm, shape.firstBeat));
  }

  async accelerators(): Promise<readonly Accelerator[]> {
    await this.delay();
    return [
      { provider: "cuda", state: "unavailable", reason: "The mock host has no GPU runtime." },
      { provider: "directml", state: "unavailable", reason: "The mock host has no GPU runtime." },
      { provider: "cpu", state: "active" },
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
        throw new HostError("internal", "stems", "Stem splitter", `Ran out of memory splitting "${track.title}" on Mock CPU.`);
      }
      this.stemEvent({ type: "stems.progress", job_id, stage: stages[Math.min(2, Math.floor((step - 1) / 4))]!, fraction: step / steps, eta_seconds: ((steps - step) * this.splitMs) / steps / 1000 });
    }
    this.stemEvent({ type: "stems.done", job_id, ...stems, cached: false, rtf: 12 });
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
