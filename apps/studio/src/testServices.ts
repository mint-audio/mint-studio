import { createMockBridges, type MockBridges } from "./bridge";
import { MockEngine } from "./bridge/mockEngine";
import { MockHost } from "./bridge/mockHost";
import type { Services } from "./services";
import { createServices } from "./services.factory";
import { browserDocumentStore, type DocumentStore } from "./storage/documentStore";
import { ThemeController } from "./theme/themeController";
import { ProfileController } from "./workspace/profiles";

/** An app-data store in memory, for tests. */
export function memoryDocuments(): DocumentStore {
  const data = new Map<string, string>();
  return browserDocumentStore({
    getItem: (key) => data.get(key) ?? null, setItem: (key, value) => void data.set(key, value), removeItem: (key) => void data.delete(key),
    key: (at) => [...data.keys()][at] ?? null, get length() { return data.size; },
  });
}

/** Services over the mocks answering at once (stems split in `splitMs`), for tests. Call `dispose` after. */
export function testServices(options: { readonly splitMs?: number; readonly clock?: () => number; readonly documents?: DocumentStore } = {}): Services & { readonly mock: MockBridges; dispose(): void } {
  const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
  const host = new MockHost({ latencyMs: 0, splitMs: options.splitMs ?? 0 });
  const bridges = createMockBridges({ latencyMs: 0, engine, host });
  const documents = options.documents ?? memoryDocuments();
  const theme = new ThemeController(documents, document.documentElement, { matches: false, addEventListener: () => undefined, removeEventListener: () => undefined });
  const services = createServices({ bridges, documents, theme, profiles: new ProfileController(documents), ...(options.clock ? { clock: options.clock } : {}) });
  return {
    ...services, mock: bridges.mock,
    dispose: () => {
      services.commands.stop();
      services.studio.stop();
      engine.dispose();
    },
  };
}
