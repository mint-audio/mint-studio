import type { AddPanelOptions, DockviewApi } from "dockview-react";
import type { Workspace } from "../bridge/control";
import type { DeckCount } from "../state/decks";
import { PANELS, panelById, panelFits } from "../panels/registry";
import type { PanelDescriptor, Region } from "../panels/types";

/** Default layout sizes in CSS px (DESIGN.md, Layouts, at 1920 × 1080). */
interface Sizes {
  readonly waveforms: number;
  readonly decks: number;
  readonly mixer: number;
  /** Booth's right column. */
  readonly column?: number;
  /** Booth's pad grid height in the right column. */
  readonly side?: number;
}

const SIZES: Readonly<Record<`${Workspace}-${DeckCount}`, Sizes>> = {
  "studio-2": { waveforms: 180, decks: 260, mixer: 360 },
  "studio-4": { waveforms: 240, decks: 240, mixer: 440 },
  "booth-2": { waveforms: 200, decks: 260, mixer: 296, column: 640, side: 600 },
  "booth-4": { waveforms: 256, decks: 280, mixer: 272, column: 640, side: 600 },
};

/** Studio's library share of the row under the decks. */
const MAIN_SHARE = 0.62;

const inRegion = (workspace: Workspace, decks: DeckCount, region: Region): readonly PanelDescriptor[] =>
  PANELS.filter((panel) => panel.placement?.[workspace]?.region === region && panelFits(panel, workspace, decks))
    .sort((a, b) => a.placement![workspace]!.order - b.placement![workspace]!.order);

const add = (api: DockviewApi, panel: PanelDescriptor, position?: AddPanelOptions["position"]) =>
  api.addPanel({ id: panel.id, component: panel.id, title: panel.title, ...(position ? { position } : {}) });

/** Adds a region's panels as tabs of one group placed at `position`; answers the first panel's id. */
function addGroup(api: DockviewApi, workspace: Workspace, panels: readonly PanelDescriptor[], position?: AddPanelOptions["position"]): string | null {
  const [first, ...rest] = panels;
  if (!first) return null;
  add(api, first, position);
  for (const panel of rest) add(api, panel, { referencePanel: first.id, direction: "within" });
  api.getPanel((panels.find((panel) => panel.placement?.[workspace]?.active) ?? first).id)?.api.setActive();
  return first.id;
}

/**
 * Builds a workspace's default layout for a deck count from the panels' placements (DESIGN.md, Layouts). Studio: waveforms, the decks
 * row, then the library with its tabs beside a side tab group. Booth: the same left column beside a right column of pad grid and effects.
 */
export function applyDefaultLayout(api: DockviewApi, workspace: Workspace, decks: DeckCount): void {
  api.clear();
  const sizes = SIZES[`${workspace}-${decks}`];
  const waveforms = addGroup(api, workspace, inRegion(workspace, decks, "waveforms"));
  const row = inRegion(workspace, decks, "decks");
  let previous: string | null = null;
  for (const panel of row) {
    add(api, panel, previous ? { referencePanel: previous, direction: "right" } : waveforms ? { referencePanel: waveforms, direction: "below" } : undefined);
    previous = panel.id;
  }
  const main = addGroup(api, workspace, inRegion(workspace, decks, "main"), api.panels.length > 0 ? { direction: "below" } : undefined);
  const sidePanels = inRegion(workspace, decks, "side");
  const side = workspace === "studio"
    ? addGroup(api, workspace, sidePanels, main ? { referencePanel: main, direction: "right" } : { direction: "below" })
    : addGroup(api, workspace, sidePanels, { direction: "right" });
  const sideBottom = addGroup(api, workspace, inRegion(workspace, decks, "side-bottom"), side ? { referencePanel: side, direction: "below" } : { direction: "right" });

  const width = api.width;
  const left = workspace === "booth" && (side || sideBottom) ? Math.max(0, width - (sizes.column ?? 0)) : width;
  if (side || sideBottom) api.getPanel((side ?? sideBottom)!)?.group.api.setSize(workspace === "booth" ? { width: sizes.column ?? 0 } : { width: Math.round(width * (1 - MAIN_SHARE)) });
  if (side && sideBottom && sizes.side) api.getPanel(side)?.group.api.setSize({ height: sizes.side });
  if (waveforms) api.getPanel(waveforms)?.group.api.setSize({ height: sizes.waveforms });
  if (row[0]) api.getPanel(row[0].id)?.group.api.setSize({ height: sizes.decks });
  const mixer = row.find((panel) => panel.id === "mixer");
  if (mixer) api.getPanel(mixer.id)?.group.api.setSize({ width: sizes.mixer });
  const decksOnly = row.filter((panel) => panel !== mixer);
  const share = Math.max(240, (left - (mixer ? sizes.mixer : 0)) / Math.max(1, decksOnly.length));
  for (const panel of decksOnly) api.getPanel(panel.id)?.group.api.setSize({ width: share });
}

/**
 * Restores a saved layout; falls back to the default when it is missing or unusable (a panel that no longer exists, or one that does not
 * belong in this workspace). Answers whether the saved layout was used.
 */
export function restoreLayout(api: DockviewApi, saved: unknown, workspace: Workspace, decks: DeckCount): boolean {
  if (saved !== null && typeof saved === "object" && savedPanelsFit(saved, workspace, decks)) {
    try {
      api.fromJSON(saved as Parameters<DockviewApi["fromJSON"]>[0]);
      return true;
    } catch {
      // An unreadable layout is the same as none: the default applies and the caller says so.
    }
  }
  applyDefaultLayout(api, workspace, decks);
  return false;
}

function savedPanelsFit(saved: object, workspace: Workspace, decks: DeckCount): boolean {
  const panels = (saved as { panels?: unknown }).panels;
  if (typeof panels !== "object" || panels === null) return false;
  return Object.keys(panels).every((id) => {
    const panel = panelById(id);
    return panel !== undefined && panelFits(panel, workspace, decks);
  });
}

/** Brings a panel back if it was closed (sheets float over the desk), then focuses it. Answers false when it cannot open here. */
export function openPanel(api: DockviewApi, id: string, workspace: Workspace, decks: DeckCount): boolean {
  const panel = panelById(id);
  if (!panel || !panelFits(panel, workspace, decks)) return false;
  const existing = api.getPanel(id);
  if (existing) {
    existing.api.setActive();
    return true;
  }
  const width = Math.min(620, Math.max(360, api.width - 80));
  const height = Math.min(720, Math.max(320, api.height - 60));
  if (panel.sheet) {
    const open = PANELS.filter((one) => one.sheet && one.id !== id).map((one) => api.getPanel(one.id)).find(Boolean);
    if (open) api.addPanel({ id, component: id, title: panel.title, position: { referencePanel: open.id, direction: "within" } });
    else api.addPanel({ id, component: id, title: panel.title, floating: { x: Math.max(20, api.width - width - 24), y: 16, width, height } });
    return true;
  }
  api.addPanel({ id, component: id, title: panel.title, ...(api.panels.length > 0 ? { position: { direction: "right" as const } } : {}) });
  return true;
}

/** Closes every open sheet (Setup, Export, Settings, Plugins, Theme): they belong to Studio and close when Booth is shown. */
export function closeSheets(api: DockviewApi): void {
  for (const panel of PANELS) if (panel.sheet) api.getPanel(panel.id)?.api.close();
}
