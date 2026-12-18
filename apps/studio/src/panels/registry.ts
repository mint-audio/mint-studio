import type { Workspace } from "../bridge/control";
import type { DeckCount } from "../state/decks";
import type { PanelDescriptor, PanelModule, Region } from "./types";

const REGION_RANK: Readonly<Record<Region, number>> = { waveforms: 0, decks: 1, main: 2, side: 3, "side-bottom": 4 };

const rank = (panel: PanelDescriptor) => {
  const placement = panel.placement?.studio ?? panel.placement?.booth;
  return [panel.sheet ? 1 : 0, placement ? REGION_RANK[placement.region] : 5, placement?.order ?? 0] as const;
};

/** Panels by convention: every `src/panels/<name>/index.ts(x)` that exports `panel` or `panels`, in menu order. */
export function collectPanels(modules: Readonly<Record<string, PanelModule>>): readonly PanelDescriptor[] {
  const all = Object.values(modules).flatMap((module) => module.panels ?? (module.panel ? [module.panel] : []));
  const ids = new Set<string>();
  for (const panel of all) {
    if (ids.has(panel.id)) throw new Error(`Two panels use the id "${panel.id}".`);
    ids.add(panel.id);
  }
  return [...all].sort((a, b) => {
    const [x, y] = [rank(a), rank(b)];
    return x[0] - y[0] || x[1] - y[1] || x[2] - y[2] || a.title.localeCompare(b.title);
  });
}

export const PANELS: readonly PanelDescriptor[] = collectPanels(import.meta.glob<PanelModule>("./*/index.{ts,tsx}", { eager: true }));

export const panelById = (id: string): PanelDescriptor | undefined => PANELS.find((panel) => panel.id === id);

export const panelTitle = (id: string): string => panelById(id)?.title ?? id;

/** Whether a panel can be shown in a workspace at a deck count. */
export const panelFits = (panel: PanelDescriptor, workspace: Workspace, decks: DeckCount): boolean =>
  panel.workspaces.includes(workspace) && (!panel.decks || panel.decks.includes(decks));
