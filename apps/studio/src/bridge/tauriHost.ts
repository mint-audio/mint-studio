import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  AutomixError, HostError, type Accelerator, type AuthState, type AutomixArrangement, type AutomixBridge, type AutomixDiagnostic, type AutomixStatus, type HardwareBridge,
  type HardwareNotice, type HardwareSnapshot, type HostBridge, type PluginErrorCode, type PluginInfo, type PreparedTrack, type SourceBrowse, type StemJobEvent, type Track,
} from "./host";
import type { StemCacheRef } from "./engine";
import { parseWaveform, type WaveformData } from "./waveform";

const TREE_DEPTH = 3;
const TREE_TRACKS = 500;
const TREE_FOLDERS = 60;

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;

/** Rust rejects with the serialized `PluginError` or `PrepError`; anything else is a transport failure. */
function asHostError(error: unknown): Error {
  if (isRecord(error) && typeof error.message === "string") {
    if (typeof error.pluginName === "string") return new HostError(error.code as PluginErrorCode, String(error.pluginId), error.pluginName, error.message);
    return new HostError("internal", "stems", "Track preparation", error.message);
  }
  return error instanceof Error ? error : new Error(String(error));
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw asHostError(error);
  }
}

interface RpcNode { id: string; kind: "folder" | "playlist" | "album" | "track"; title: string; track?: Track }
interface Listing { nodes: RpcNode[]; next?: string }

class TauriHardware implements HardwareBridge {
  snapshot = () => call<HardwareSnapshot>("hardware_snapshot");
  pin = (port: string, mapping: string | null) => call<void>("hardware_pin", { port, mapping });
  learnStart = (device: number) => call<void>("hardware_learn_start", { device });
  learnCancel = (device: number) => call<void>("hardware_learn_cancel", { device });
  learnAssign = (device: number, mapping: string, control: string, replace: boolean) => call<string>("hardware_learn_assign", { device, mapping, control, replace });

  onNotice(listener: (notice: HardwareNotice) => void): () => void {
    return subscribe<HardwareNotice>("hardware://notice", listener);
  }
}

function asAutomixError(error: unknown): Error {
  if (isRecord(error) && typeof error.code === "string" && typeof error.message === "string") {
    return new AutomixError(error.code, error.message, Array.isArray(error.diagnostics) ? (error.diagnostics as AutomixDiagnostic[]) : []);
  }
  return error instanceof Error ? error : new Error(String(error));
}

class TauriAutomix implements AutomixBridge {
  private async run<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    try {
      return await invoke<T>(command, args);
    } catch (error) {
      throw asAutomixError(error);
    }
  }

  plan(request: Parameters<AutomixBridge["plan"]>[0]): Promise<AutomixArrangement> {
    return this.run("automix_plan", { request: { schema_version: 1, ...request } });
  }

  apply(arrangement: AutomixArrangement, tracks: Parameters<AutomixBridge["apply"]>[1]) {
    return this.run<{ commands: number; warnings: AutomixDiagnostic[] }>("automix_apply", { arrangement, tracks });
  }

  stop = () => this.run<void>("automix_stop");
  status = () => this.run<AutomixStatus>("automix_status");
}

/** Wraps Tauri's async `listen` into the synchronous unsubscribe the bridges promise. */
function subscribe<T>(event: string, listener: (payload: T) => void): () => void {
  let off: (() => void) | null = null;
  let cancelled = false;
  void listen<T>(event, ({ payload }) => listener(payload)).then((stop) => {
    if (cancelled) stop();
    else off = stop;
  });
  return () => {
    cancelled = true;
    off?.();
  };
}

/** The Rust plugin host, stem preparation, hardware and automix. */
export class TauriHost implements HostBridge {
  readonly label = "Mint Studio host";
  readonly hardware = new TauriHardware();
  readonly automix = new TauriAutomix();
  private lastRun: Accelerator | null = null;

  listPlugins = () => call<PluginInfo[]>("plugins_list");
  setPluginEnabled = (id: string, enabled: boolean) => call<void>("plugins_set_enabled", { id, enabled });
  configurePlugin = (id: string, settings: Readonly<Record<string, string | number | boolean>>) => call<void>("plugins_configure", { id, settings });
  grantFolder = (id: string) => call<string | null>("plugins_grant_folder", { id });
  revokeFolder = (id: string, folder: string) => call<void>("plugins_revoke_folder", { id, folder });
  authState = (pluginId: string) => call<AuthState>("plugins_auth_state", { id: pluginId });
  signIn = (pluginId: string) => call<AuthState>("plugins_sign_in", { id: pluginId });
  signOut = (pluginId: string) => call<void>("plugins_sign_out", { id: pluginId });

  async retryPlugin(id: string): Promise<void> {
    await this.setPluginEnabled(id, false);
    await this.setPluginEnabled(id, true);
  }

  onPluginsChanged(listener: () => void): () => void {
    return subscribe<null>("plugins://changed", () => listener());
  }

  /** An empty query lists the library tree (an empty search is invalid in the plugin API); stem-cache state is not known until a track is prepared. */
  async search(pluginId: string, query: string): Promise<SourceBrowse> {
    if (query !== "") {
      const found = await call<{ tracks: Track[] }>("source_search", { id: pluginId, query });
      return { tracks: found.tracks, stemReady: new Set() };
    }
    const tracks: Track[] = [];
    let truncated = false;
    const queue: { node?: string; depth: number }[] = [{ depth: 0 }];
    let folders = 0;
    while (queue.length > 0 && !truncated) {
      const { node, depth } = queue.shift()!;
      let cursor: string | undefined;
      do {
        const page = await call<Listing>("source_list", { id: pluginId, node: node ?? null, cursor: cursor ?? null });
        for (const child of page.nodes) {
          if (child.kind === "track" && child.track) tracks.push(child.track);
          else if (child.kind !== "track") {
            if (depth + 1 < TREE_DEPTH && folders < TREE_FOLDERS) { folders += 1; queue.push({ node: child.id, depth: depth + 1 }); } else truncated = true;
          }
        }
        cursor = page.next;
        if (tracks.length >= TREE_TRACKS) { truncated = truncated || queue.length > 0 || cursor !== undefined; break; }
      } while (cursor);
      if (tracks.length >= TREE_TRACKS) break;
    }
    return { tracks: tracks.slice(0, TREE_TRACKS), stemReady: new Set(), truncated };
  }

  async prepareTrack(pluginId: string, track: Track, jobId: string): Promise<PreparedTrack> {
    const done = await call<{ track_hash: string; model_id: string; beat_grid: PreparedTrack["beat_grid"]; duration_seconds: number; grid_trust: number | null; provider: Accelerator["provider"]; device: string }>(
      "track_prepare",
      { args: { jobId, pluginId, trackId: track.id } },
    );
    this.lastRun = { provider: done.provider, state: "active", reason: done.device };
    return {
      track: { plugin_id: pluginId, track_id: track.id }, stems: { track_hash: done.track_hash, model_id: done.model_id }, beat_grid: done.beat_grid,
      job_id: jobId, duration_seconds: done.duration_seconds, grid_trust: done.grid_trust,
    };
  }

  onStemJob(listener: (event: StemJobEvent) => void): () => void {
    return subscribe<StemJobEvent>("prep://event", (event) => {
      if (event.type === "stems.started") this.lastRun = { provider: event.provider, state: "active", reason: event.device };
      listener(event);
    });
  }

  async waveform(stems: StemCacheRef): Promise<WaveformData> {
    try {
      return parseWaveform(await invoke<ArrayBuffer>("track_waveform", { trackHash: stems.track_hash, modelId: stems.model_id }));
    } catch (error) {
      const message = isRecord(error) && typeof error.message === "string" ? error.message : error instanceof Error ? error.message : String(error);
      throw new HostError(isRecord(error) && error.code === "stems_not_ready" ? "not_found" : "internal", "stems", "Waveform", message);
    }
  }

  /** Only what the splitter has reported: the runtime is probed when a split runs, not at startup. */
  async accelerators(): Promise<readonly Accelerator[]> {
    return this.lastRun ? [this.lastRun] : [];
  }
}
