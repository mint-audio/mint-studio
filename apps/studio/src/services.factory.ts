import type { Bridges, MockBridges } from "./bridge";
import { Commands } from "./commands/executor";
import type { Services } from "./services";
import { Studio } from "./state/studio";
import { createViewStore } from "./state/view";
import type { DocumentStore } from "./storage/documentStore";
import type { ThemeController } from "./theme/themeController";
import type { ProfileController } from "./workspace/profiles";

export interface ServiceParts {
  readonly bridges: Bridges & { readonly mock: MockBridges | null };
  readonly documents: DocumentStore;
  readonly theme: ThemeController;
  readonly profiles: ProfileController;
  /** Milliseconds, for extrapolating playheads (tests drive it). */
  readonly clock?: () => number;
}

/** Wires the stores and the command executor onto the bridges. Nothing starts until `studio.start()` and `commands.start()`. */
export function createServices({ bridges, documents, theme, profiles, clock }: ServiceParts): Services {
  const view = createViewStore();
  const studio = new Studio({ engine: bridges.engine, host: bridges.host, library: bridges.library, analysis: bridges.analysis, ...(clock ? { clock } : {}) });
  const commands = new Commands({
    studio, library: bridges.library, analysis: bridges.analysis, setup: bridges.setup, suggest: bridges.suggest, control: bridges.control, view,
    workspace: () => profiles.state.get().settings.workspace,
  });
  return { ...bridges, studio, commands, view, documents, theme, profiles };
}
