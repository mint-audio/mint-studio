import type { AddPanelOptions, DockviewApi } from "dockview-react";
import type { Workspace } from "../bridge/control";
import type { DeckCount } from "../state/decks";
import { layoutKey, type LayoutKey } from "./profiles";
import { PANELS, panelById, panelFits } from "../panels/registry";
import type { PanelDescriptor, Region } from "../panels/types";

/** Booth deck panels: four 56 px pads in a row (DESIGN.md, Layouts), and the height every performance control fits in. */
export const BOOTH_DECK_WIDTH = 252;
export const BOOTH_DECK_HEIGHT = 360;
/** Studio's decks row: the compact deck's transport, readouts, hot cues, loops and tempo under its tab, without scrolling. */
const STUDIO_DECK_HEIGHT = 344;
/** Booth's right column at its narrowest: what is left of the 1440 px window beside two decks and the mixer. */
const BOOTH_COLUMN = 632;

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

const SIZES: Readonly<Record<LayoutKey, Sizes>> = {
  "studio-2": { waveforms: 180, decks: STUDIO_DECK_HEIGHT, mixer: 360 },
  "studio-4": { waveforms: 200, decks: STUDIO_DECK_HEIGHT, mixer: 440 },
  "booth-2": { waveforms: 200, decks: BOOTH_DECK_HEIGHT, mixer: 296, column: 640, side: 600 },
  "booth-4": { waveforms: 256, decks: BOOTH_DECK_HEIGHT, mixer: 272, column: 640, side: 600 },
};

/** The window frame around the dock: the 48 px top bar, the 28 px hint bar and the dock's 4 px edges. */
const FRAME = { width: 8, height: 48 + 28 + 4 };

interface Size {
  readonly width: number;
  readonly height: number;
}

/**
 * The smallest size each panel keeps its controls in (CSS px, outer group size), enforced by the dock: a sash stops there instead of
 * squeezing controls over each other. Booth decks hold four 56 px pads in a row and every performance control without scrolling
 * (DESIGN.md, Booth rules: fixed positions); mixer strips are at least 68 px; the slim library keeps its search, chips and a few rows.
 */
export function panelMinimum(id: string, workspace: Workspace, decks: DeckCount): Size {
  const booth = workspace === "booth";
  if (/^deck-[1-4]$/.test(id)) return booth ? { width: BOOTH_DECK_WIDTH, height: BOOTH_DECK_HEIGHT } : { width: 320, height: 220 };
  switch (id) {
    case "mixer": return { width: booth ? SIZES[`booth-${decks}`].mixer : decks === 2 ? 296 : 360, height: booth ? BOOTH_DECK_HEIGHT : 220 };
    case "waveforms": return { width: 400, height: (booth ? 80 : 60) * decks };
    case "library": return { width: 360, height: 200 };
    case "pads": return booth ? { width: BOOTH_COLUMN, height: 560 } : { width: 360, height: 200 };
    case "effects": return booth ? { width: BOOTH_COLUMN, height: 134 } : { width: 320, height: 200 };
    default: return { width: 320, height: 200 };
  }
}

/**
 * The smallest dock each layout keeps its panels at their minimums in; below it the dock scrolls instead of squeezing panels over each
 * other. Booth: the window minimums of DESIGN.md (Layouts: 1440 × 810 for two decks, 1920 × 1080 for four) less the frame. Studio: the
 * decks row at its minimums, and waveforms, decks and library stacked at theirs.
 */
export const DOCK_MINIMUM: Readonly<Record<LayoutKey, Size>> = {
  "studio-2": { width: 1180, height: 600 },
  "studio-4": { width: 4 * 320 + 360 + FRAME.width, height: 640 },
  "booth-2": { width: 1440 - FRAME.width, height: 810 - FRAME.height },
  "booth-4": { width: 1920 - FRAME.width, height: 1080 - FRAME.height },
};

const inRegion = (workspace: Workspace, decks: DeckCount, region: Region): readonly PanelDescriptor[] =>
  PANELS.filter((panel) => panel.placement?.[workspace]?.region === region && panelFits(panel, workspace, decks))
    .sort((a, b) => a.placement![workspace]!.order - b.placement![workspace]!.order);

/** The dock's options for a panel: its component, title and minimum size here. */
function panelOptions(id: string, title: string, workspace: Workspace, decks: DeckCount) {
  const minimum = panelMinimum(id, workspace, decks);
  return { id, component: id, title, minimumWidth: minimum.width, minimumHeight: minimum.height };
}

const add = (api: DockviewApi, workspace: Workspace, decks: DeckCount, panel: PanelDescriptor, position?: AddPanelOptions["position"]) =>
  api.addPanel({ ...panelOptions(panel.id, panel.title, workspace, decks), ...(position ? { position } : {}) });

/** Adds a region's panels as tabs of one group placed at `position`; answers the first panel's id. */
function addGroup(api: DockviewApi, workspace: Workspace, decks: DeckCount, panels: readonly PanelDescriptor[], position?: AddPanelOptions["position"]): string | null {
  const [first, ...rest] = panels;
  if (!first) return null;
  add(api, workspace, decks, first, position);
  for (const panel of rest) add(api, workspace, decks, panel, { referencePanel: first.id, direction: "within" });
  api.getPanel((panels.find((panel) => panel.placement?.[workspace]?.active) ?? first).id)?.api.setActive();
  return first.id;
}

/**
 * Builds a workspace's default layout for a deck count from the panels' placements (DESIGN.md, Layouts). Studio: waveforms, the decks
 * row, then the library across the full width, with the editor, set timeline, pad grid, effects, stem rack and history as tabs beside
 * it, so preparing a crate shows every column without scrolling sideways. Booth: the same left column beside a right column of pad grid
 * and effects.
 */
export function applyDefaultLayout(api: DockviewApi, workspace: Workspace, decks: DeckCount): void {
  api.clear();
  const sizes = SIZES[layoutKey(workspace, decks)];
  const waveforms = addGroup(api, workspace, decks, inRegion(workspace, decks, "waveforms"));
  const row = inRegion(workspace, decks, "decks");
  let previous: string | null = null;
  for (const panel of row) {
    add(api, workspace, decks, panel, previous ? { referencePanel: previous, direction: "right" } : waveforms ? { referencePanel: waveforms, direction: "below" } : undefined);
    previous = panel.id;
  }
  const tabs = workspace === "studio" ? [...inRegion(workspace, decks, "main"), ...inRegion(workspace, decks, "side")] : inRegion(workspace, decks, "main");
  addGroup(api, workspace, decks, tabs, api.panels.length > 0 ? { direction: "below" } : undefined);
  const side = workspace === "booth" ? addGroup(api, workspace, decks, inRegion(workspace, decks, "side"), { direction: "right" }) : null;
  const sideBottom = workspace === "booth"
    ? addGroup(api, workspace, decks, inRegion(workspace, decks, "side-bottom"), side ? { referencePanel: side, direction: "below" } : { direction: "right" })
    : null;

  const width = api.width;
  const left = side || sideBottom ? Math.max(0, width - (sizes.column ?? 0)) : width;
  if (side || sideBottom) api.getPanel((side ?? sideBottom)!)?.group.api.setSize({ width: sizes.column ?? 0 });
  if (side && sideBottom && sizes.side) api.getPanel(side)?.group.api.setSize({ height: sizes.side });
  if (waveforms) api.getPanel(waveforms)?.group.api.setSize({ height: sizes.waveforms });
  if (row[0]) api.getPanel(row[0].id)?.group.api.setSize({ height: sizes.decks });
  const mixer = row.find((panel) => panel.id === "mixer");
  if (mixer) api.getPanel(mixer.id)?.group.api.setSize({ width: sizes.mixer });
  const decksOnly = row.filter((panel) => panel !== mixer);
  const share = (left - (mixer ? sizes.mixer : 0)) / Math.max(1, decksOnly.length);
  for (const panel of decksOnly) api.getPanel(panel.id)?.group.api.setSize({ width: Math.max(panelMinimum(panel.id, workspace, decks).width, share) });
}

/**
 * Restores a saved layout; falls back to the default when it is missing or unusable (a panel that no longer exists, or one that does not
 * belong in this workspace). Answers whether the saved layout was used.
 */
export function restoreLayout(api: DockviewApi, saved: unknown, workspace: Workspace, decks: DeckCount): boolean {
  if (saved !== null && typeof saved === "object" && savedPanelsFit(saved, workspace, decks)) {
    try {
      api.fromJSON(withMinimums(saved, workspace, decks) as Parameters<DockviewApi["fromJSON"]>[0]);
      return true;
    } catch {
      // An unreadable layout is the same as none: the default applies and the caller says so.
    }
  }
  applyDefaultLayout(api, workspace, decks);
  return false;
}

/** A saved layout with today's panel minimums, so a layout saved before a minimum changed cannot squeeze a panel below it. */
function withMinimums(saved: object, workspace: Workspace, decks: DeckCount): object {
  const panels = (saved as { panels: Record<string, object> }).panels;
  return {
    ...saved,
    panels: Object.fromEntries(Object.entries(panels).map(([id, panel]) => {
      const minimum = panelMinimum(id, workspace, decks);
      return [id, { ...panel, minimumWidth: minimum.width, minimumHeight: minimum.height }];
    })),
  };
}

function savedPanelsFit(saved: object, workspace: Workspace, decks: DeckCount): boolean {
  const panels = (saved as { panels?: unknown }).panels;
  if (typeof panels !== "object" || panels === null) return false;
  return Object.keys(panels).every((id) => {
    const panel = panelById(id);
    return panel !== undefined && !panel.sheet && panelFits(panel, workspace, decks);
  });
}

/**
 * Brings a dock panel back if it was closed, then focuses it. Answers false when it cannot open here; sheets are never dock panels
 * (the workspace shows them in its side sheet).
 */
export function openPanel(api: DockviewApi, id: string, workspace: Workspace, decks: DeckCount): boolean {
  const panel = panelById(id);
  if (!panel || panel.sheet || !panelFits(panel, workspace, decks)) return false;
  const existing = api.getPanel(id);
  if (existing) {
    existing.api.setActive();
    return true;
  }
  api.addPanel({ ...panelOptions(id, panel.title, workspace, decks), ...(api.panels.length > 0 ? { position: { direction: "right" as const } } : {}) });
  return true;
}
