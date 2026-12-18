import type { AnalysisBridge } from "./analysis";
import type { ControlBridge } from "./control";
import type { EngineBridge } from "./engine";
import type { HostBridge } from "./host";
import type { LibraryBridge } from "./library";
import { MockAnalysis } from "./mock/analysis";
import { MockControl } from "./mock/control";
import { MockLibrary } from "./mock/library";
import { MockSetup } from "./mock/setup";
import { MockSuggest } from "./mock/suggest";
import { MockSystem } from "./mock/system";
import { MockEngine } from "./mockEngine";
import { MockHost } from "./mockHost";
import type { SetupBridge } from "./setup";
import type { SuggestBridge } from "./suggest";
import type { SystemBridge } from "./system";

/** Every bridge the UI talks through. Each is an interface; the Tauri and mock implementations are interchangeable. */
export interface Bridges {
  readonly engine: EngineBridge;
  readonly host: HostBridge;
  readonly library: LibraryBridge;
  readonly analysis: AnalysisBridge;
  readonly setup: SetupBridge;
  readonly suggest: SuggestBridge;
  readonly control: ControlBridge;
  readonly system: SystemBridge;
}

/** The mocks themselves, for demo controls and tests that drive what a real backend does on its own. */
export interface MockBridges {
  readonly engine: MockEngine;
  readonly host: MockHost;
  readonly library: MockLibrary;
  readonly analysis: MockAnalysis;
  readonly setup: MockSetup;
  readonly control: MockControl;
  readonly system: MockSystem;
}

/**
 * The labelled mocks, for a plain browser and tests (the app loads this module only outside Tauri, see `create.ts`); `latencyMs: 0` makes every call answer at once; tests may bring their own engine or
 * host. `demo` fills the library with the generated demo collection; `storage` keeps the library's and the analyser's changes across reloads. The mock host analyses through the
 * mock analysis and makes a finished split's stems waveform available there.
 */
export function createMockBridges(
  options: {
    readonly latencyMs?: number; readonly engine?: MockEngine; readonly host?: MockHost; readonly demo?: boolean; readonly storage?: Pick<Storage, "getItem" | "setItem">;
    /** Starts as a first run: no stem model installed, so Setup opens and loads play the full mix. */
    readonly firstRun?: boolean;
    /** How long the mock host's splits take, when it makes the host. */
    readonly splitMs?: number;
  } = {},
): Bridges & { readonly mock: MockBridges } {
  const latency = options.latencyMs === undefined ? {} : { latencyMs: options.latencyMs };
  const demo = options.demo ?? false;
  const engine = options.engine ?? new MockEngine(options.latencyMs === 0 ? { connectMs: 0, loadMs: 0, primeMs: 0 } : {});
  const library = new MockLibrary({ ...latency, demo, ...(options.storage ? { storage: options.storage } : {}) });
  const analysis = new MockAnalysis({ ...latency, library, demo, ...(options.storage ? { storage: options.storage } : {}) });
  const setup = new MockSetup(options.latencyMs, options.firstRun ? "not_installed" : "ready");
  const host = options.host ?? new MockHost({
    ...(options.latencyMs === 0 ? { latencyMs: 0, splitMs: 0 } : {}), ...(options.splitMs === undefined ? {} : { splitMs: options.splitMs }), ...(demo ? { library } : {}),
    engine, analysis, setup,
  });
  const control = new MockControl(library, options.latencyMs, engine);
  const system = new MockSystem();
  const suggest = new MockSuggest(library, analysis);
  return { engine, host, library, analysis, setup, suggest, control, system, mock: { engine, host, library, analysis, setup, control, system } };
}
