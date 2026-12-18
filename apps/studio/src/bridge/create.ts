import { isTauri } from "../storage/documentStore";
import type { Bridges, MockBridges } from "./index";
import { TauriAnalysis } from "./tauri/analysis";
import { TauriControl } from "./tauri/control";
import { TauriLibrary } from "./tauri/library";
import { TauriSetup } from "./tauri/setup";
import { TauriSuggest } from "./tauri/suggest";
import { TauriSystem } from "./tauri/system";
import { TauriEngine } from "./tauriEngine";
import { TauriHost } from "./tauriHost";

/**
 * Inside Tauri every bridge is the Rust side; in a plain browser (dev) they are the labelled mocks with the demo collection. The mocks
 * are a separate chunk the Tauri app never loads.
 */
export async function createBridges(): Promise<Bridges & { readonly mock: MockBridges | null }> {
  if (!isTauri()) return (await import("./index")).createMockBridges({ demo: true, storage: window.localStorage });
  return {
    engine: new TauriEngine(), host: new TauriHost(), library: new TauriLibrary(), analysis: new TauriAnalysis(), setup: new TauriSetup(),
    suggest: new TauriSuggest(), control: new TauriControl(), system: new TauriSystem(), mock: null,
  };
}
