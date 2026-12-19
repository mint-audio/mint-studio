import { createContext, useContext, useSyncExternalStore, type ReactNode } from "react";
import type { Bridges, MockBridges } from "./bridge";
import type { Commands } from "./commands/executor";
import type { BatchedAnalysis } from "./state/analysisBatches";
import { Studio, type StudioState } from "./state/studio";
import type { Store } from "./state/store";
import type { ViewState } from "./state/view";
import type { DocumentStore } from "./storage/documentStore";
import type { ThemeController } from "./theme/themeController";
import type { ProfileController } from "./workspace/profiles";

/** Everything panels reach: the bridges, the stores, and the command executor. */
export interface Services extends Bridges {
  /** The analysis bridge, counting the batches this window queued. */
  readonly analysis: BatchedAnalysis;
  readonly studio: Studio;
  readonly commands: Commands;
  /** Selection, focused deck and zoom: view state panels share, never sent to the engine. */
  readonly view: Store<ViewState>;
  readonly documents: DocumentStore;
  readonly theme: ThemeController;
  readonly profiles: ProfileController;
  /** Demo controls that exist only while the bridges are the mocks. */
  readonly mock: MockBridges | null;
}

const ServicesContext = createContext<Services | null>(null);

export function ServicesProvider({ services, children }: { services: Services; children: ReactNode }) {
  return <ServicesContext.Provider value={services}>{children}</ServicesContext.Provider>;
}

export function useServices(): Services {
  const services = useContext(ServicesContext);
  if (!services) throw new Error("ServicesProvider is missing.");
  return services;
}

export function useStore<T, S>(store: Store<T>, select: (value: T) => S): S {
  return useSyncExternalStore(store.subscribe, () => select(store.get()));
}

/** `select` must return a value that keeps its identity while unchanged (a slice of the state, not a new object). */
export function useStudio<S>(select: (state: StudioState) => S): S {
  return useStore(useServices().studio.state, select);
}
