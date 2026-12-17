import { createContext, useContext, useSyncExternalStore, type ReactNode } from "react";
import type { EngineBridge } from "./bridge/engine";
import type { HostBridge } from "./bridge/host";
import type { MockEngine } from "./bridge/mockEngine";
import type { MockHost } from "./bridge/mockHost";
import { Studio, type StudioState } from "./state/studio";
import type { Store } from "./state/store";
import type { DocumentStore } from "./storage/documentStore";
import type { ThemeController } from "./theme/themeController";
import type { ProfileController } from "./workspace/profiles";

/** Demo controls that exist only while the bridges are the mocks. */
export interface MockControls {
  readonly engine: MockEngine;
  readonly host: MockHost;
}

export interface Services {
  readonly studio: Studio;
  readonly engine: EngineBridge;
  readonly host: HostBridge;
  readonly documents: DocumentStore;
  readonly theme: ThemeController;
  readonly profiles: ProfileController;
  readonly mock: MockControls | null;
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
