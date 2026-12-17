import { MockEngine } from "./mockEngine";
import { MockHost } from "./mockHost";

import { isTauri } from "../storage/documentStore";
import { TauriEngine } from "./tauriEngine";
import { TauriHost } from "./tauriHost";

/** Inside Tauri the engine and plugin host are the Rust side; in a plain browser (dev, tests) they are the labelled mocks. */
export function createBridges() {
  if (isTauri()) return { engine: new TauriEngine(), host: new TauriHost(), mock: null };
  const engine = new MockEngine();
  const host = new MockHost();
  return { engine, host, mock: { engine, host } };
}
