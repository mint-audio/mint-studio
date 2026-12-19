// Typed from docs/plugin-api.md and schemas/plugin-manifest.schema.json, schemas/stem-event.schema.json.
import type { AnalysisResult } from "./analysis";
import type { BeatGrid, StemCacheRef, TrackRef } from "./engine";

export type ExtensionPoint = "source" | "mapping" | "effect" | "panel" | "theme" | "analyzer" | "stem-model" | "export-target";
export type Lifecycle = "installed" | "enabled" | "starting" | "ready" | "degraded" | "failed" | "disabled";
export type SourceCapability = "browse" | "search" | "metadata" | "resolve" | "likes.read" | "index" | "locate";
export type FolderPermission = "user-selected" | "plugin-data";

export interface PluginPermissions {
  /** Resolved hostnames the plugin may reach (a `{setting}` template shows its resolved value). */
  readonly network: readonly string[];
  readonly folders: readonly FolderPermission[];
  readonly keychain: readonly string[];
}

export interface PluginSetting {
  readonly key: string;
  readonly type: "string" | "url" | "boolean" | "number";
  readonly label: string;
  readonly required: boolean;
  readonly value?: string | number | boolean | null;
}

export type PluginAuthKind =
  | { readonly kind: "oidc-pkce"; readonly configurable?: boolean; readonly scopes?: readonly string[] }
  | { readonly kind: "token"; readonly configurable?: boolean }
  | { readonly kind: "folder"; readonly multiple?: boolean }
  | { readonly kind: "none" };

export interface PluginInfo {
  readonly id: string;
  readonly version: string;
  readonly name: string;
  readonly description: string;
  readonly extensionPoints: readonly ExtensionPoint[];
  readonly permissions: PluginPermissions;
  readonly lifecycle: Lifecycle;
  /** The last `status` message: required when `degraded` or `failed`. */
  readonly statusMessage?: string;
  readonly capabilities?: readonly SourceCapability[];
  readonly auth?: PluginAuthKind;
  readonly settings?: readonly PluginSetting[];
  readonly grantedFolders?: readonly string[];
}

export type PluginErrorCode = "unauthenticated" | "permission_denied" | "not_found" | "unavailable" | "rate_limited" | "unsupported" | "invalid_params" | "internal";

/** A plugin failure always names the plugin (DESIGN.md: failed states name the component). */
export class HostError extends Error {
  constructor(readonly code: PluginErrorCode, readonly pluginId: string, readonly pluginName: string, message: string) {
    super(message);
    this.name = "HostError";
  }
}

export interface Track {
  readonly id: string;
  readonly title: string;
  readonly artist: string;
  readonly album?: string;
  readonly durationSec?: number;
  readonly bpm?: number;
  readonly key?: string;
}

export type AuthState = { readonly state: "signed-out" | "expired" } | { readonly state: "signed-in"; readonly account: { id: string; name: string } };

export interface SourceBrowse {
  readonly tracks: readonly Track[];
  /** Set when the listing stopped early (a deep tree or a long library); the UI says so. */
  readonly truncated?: boolean;
  /** Whether stems for each track are already cached (so it can load without a split wait). */
  readonly stemReady: ReadonlySet<string>;
}

/** What a deck plays before its stems exist (`deck.load` `mix`, feature `mix_load`). */
export interface MixRef {
  readonly path: string;
  readonly track_hash: string;
}

/**
 * A prep job's events (`prep://event`): its stages, `prep.analysed` once the track is analysed (what a mix load needs, so the deck
 * plays while its stems split; `mix` null when the engine cannot decode the file's format), then the split's stem events.
 */
export type StemJobEvent =
  | { type: "prep.stage"; job_id: string; stage: "decode" | "analyse" | "stems" | "ready" }
  | { type: "prep.analysed"; job_id: string; track_hash: string; mix: MixRef | null; beat_grid: BeatGrid | null; gain_db: number | null; analysis: AnalysisResult }
  | { type: "stems.started"; job_id: string; track_hash: string; model_id: string; provider: "cuda" | "directml" | "coreml" | "cpu"; device: string; fallback_from?: { provider: string; error_code: string; reason: string } }
  | { type: "stems.progress"; job_id: string; stage: "load" | "split" | "encode"; fraction: number; eta_seconds?: number }
  | { type: "stems.done"; job_id: string; track_hash: string; model_id: string; cached: boolean; rtf?: number }
  | { type: "stems.failed"; job_id: string; error_code: string; message: string }
  | { type: "stems.cancelled"; job_id: string };

export interface PreparedTrack {
  readonly track: TrackRef;
  readonly stems: StemCacheRef;
  /** Null when analysis found no grid (beatless, or under 8 s): the deck loads gridless. */
  readonly beat_grid: BeatGrid | null;
  readonly job_id: string;
  readonly duration_seconds?: number;
  /** 0 to 1 from the grid fit; absent when no grid could be fitted. */
  readonly grid_trust?: number | null;
}

export interface HardwareDevice {
  readonly device: number;
  readonly port: string;
  readonly mapping: string;
  readonly hasOutput: boolean;
}

export interface HardwareMapping {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly origin: "shipped" | "user";
  readonly priority: number;
}

/** `hardware://notice`: hot-plug, learn and mapping notices, and the registry commands a controller binding fired. */
export interface HardwareNotice {
  readonly type: "connected" | "disconnected" | "rejected" | "open_failed" | "output_error" | "learned" | "command" | "command_failed" | "instance_state" | "mapping_warning";
  readonly message?: string;
  readonly port?: string;
  readonly device?: number;
  readonly mapping?: string;
  readonly on?: string;
  readonly hasOutput?: boolean;
  /** `command`, `command_failed`: the binding and the registry command it fired. */
  readonly binding?: string;
  readonly command?: string;
  readonly params?: Readonly<Record<string, unknown>>;
  /**
   * `command`: its params bind UI state (`{"$from": …}`: the focused deck, the selection), so the shell left it to the window, which runs
   * it through the command executor; without it the shell ran it already.
   */
  readonly needsBinding?: boolean;
  /** `rejected`, `command_failed`: the refusal's code. */
  readonly code?: string;
}

export interface HardwareSnapshot {
  readonly running: boolean;
  readonly ports: { readonly inputs: readonly string[]; readonly outputs: readonly string[]; readonly error: string | null };
  readonly devices: readonly HardwareDevice[];
  readonly mappings: readonly HardwareMapping[];
  readonly failures: readonly { readonly file: string; readonly errors: readonly string[] }[];
  readonly pins: Readonly<Record<string, string>>;
  readonly learning: readonly number[];
  readonly captured: readonly { readonly device: number; readonly on: string }[];
  readonly notices: readonly HardwareNotice[];
}

/** MIDI controllers. Every method may reject with an `Error` whose message is shown. */
export interface HardwareBridge {
  snapshot(): Promise<HardwareSnapshot>;
  pin(port: string, mapping: string | null): Promise<void>;
  learnStart(device: number): Promise<void>;
  learnCancel(device: number): Promise<void>;
  /** Binds what the device last sent to `control` in a user copy of its mapping; resolves with the saved file. */
  learnAssign(device: number, mapping: string, control: string, replace: boolean): Promise<string>;
  onNotice(listener: (notice: HardwareNotice) => void): () => void;
}

export interface AutomixDiagnostic {
  readonly code: string;
  readonly severity: "info" | "warning" | "error";
  readonly message: string;
  readonly ref?: string;
}

export interface AutomixSong {
  id: string;
  track: TrackRef;
  track_hash: string;
  /** Absent on a full-mix song: its stems are not split, so it plays its unsplit track on a mix-only deck (docs/automix.md, Full-mix songs). */
  model_id?: string;
  at_beat: number;
  start_beat: number;
  beats: number;
  counting: number;
  shift_semitones: number;
  locked: boolean;
  origin: "auto" | "user";
}

/** `schemas/automix-arrangement.schema.json`; fields the UI does not edit pass through untouched. */
export interface AutomixArrangement {
  id: string;
  revision: number;
  songs: AutomixSong[];
  transitions: { id: string; kind: string; from_song: string; to_song: string; at_beat: number; beats: number; locked: boolean; origin: "auto" | "user" }[];
  total_beats: number;
  diagnostics: AutomixDiagnostic[];
  [more: string]: unknown;
}

export interface AutomixTrack {
  track: TrackRef;
  title?: string;
  artist?: string;
  track_hash: string;
  duration_seconds: number;
  bpm: number;
  beats: readonly number[];
  downbeat_index: number;
  beats_per_bar: number;
  key: null;
  energy: number;
  stems: { state: "ready" | "pending" | "absent"; model_id?: string };
  sections: readonly never[];
}

export interface AutomixOptions {
  vibe: "smooth" | "build" | "party" | "wind";
  bold: "subtle" | "club" | "wild";
  stay: "short" | "medium" | "long";
  lead: boolean;
  max_decks: number;
}

export class AutomixError extends Error {
  constructor(readonly code: string, message: string, readonly diagnostics: readonly AutomixDiagnostic[]) {
    super(message);
    this.name = "AutomixError";
  }
}

export interface AutomixStatus {
  readonly active: boolean;
  readonly total: number;
  readonly sent: number;
  readonly waiting: number;
  readonly pending: number;
}

/** Planning and playing a set (docs/automix.md). Rejects with `AutomixError`. */
export interface AutomixBridge {
  plan(request: { seed: number; options: AutomixOptions; tracks: readonly AutomixTrack[]; base?: AutomixArrangement }): Promise<AutomixArrangement>;
  apply(arrangement: AutomixArrangement, tracks: readonly AutomixTrack[]): Promise<{ commands: number; warnings: readonly AutomixDiagnostic[] }>;
  stop(): Promise<void>;
  status(): Promise<AutomixStatus>;
}

export type AcceleratorProvider = "cuda" | "directml" | "coreml" | "cpu";
export interface Accelerator {
  readonly provider: AcceleratorProvider;
  readonly state: "active" | "available" | "unavailable";
  /** Why it is unavailable, in words. */
  readonly reason?: string;
}

/** Everything the UI asks of the Rust host (plugins, sources, stems). Every method may reject with `HostError`. */
export interface HostBridge {
  readonly label: string;
  listPlugins(): Promise<readonly PluginInfo[]>;
  setPluginEnabled(id: string, enabled: boolean): Promise<void>;
  retryPlugin(id: string): Promise<void>;
  /** Plugin lifecycle changes, pushed. Returns an unsubscribe. */
  onPluginsChanged(listener: () => void): () => void;
  authState(pluginId: string): Promise<AuthState>;
  signIn(pluginId: string): Promise<AuthState>;
  search(pluginId: string, query: string): Promise<SourceBrowse>;
  /**
   * `jobId` names the job in every `onStemJob` event it causes. Decodes and analyses the track (`prep.analysed` says what a mix load
   * needs), splits its stems (cache hit when already split), reporting through `onStemJob`, then returns what a stems `deck.load` needs.
   */
  prepareTrack(pluginId: string, track: Track, jobId: string): Promise<PreparedTrack>;
  onStemJob(listener: (event: StemJobEvent) => void): () => void;
  accelerators(): Promise<readonly Accelerator[]>;
  configurePlugin(id: string, settings: Readonly<Record<string, string | number | boolean>>): Promise<void>;
  /** Opens the system folder picker and grants the choice; resolves with the folder, or `null` when the user cancels. */
  grantFolder(id: string): Promise<string | null>;
  revokeFolder(id: string, folder: string): Promise<void>;
  signOut(pluginId: string): Promise<void>;
  readonly hardware: HardwareBridge;
  readonly automix: AutomixBridge;
}
