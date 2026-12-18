import { BOOTH_SIZES } from "@mint-studio/theme";
import type { AddPanelOptions, DockviewApi } from "dockview-react";
import type { Workspace } from "../bridge/control";
import type { DeckCount } from "../state/decks";
import { PANELS, panelById, panelFits } from "../panels/registry";
import type { PanelDescriptor, Region } from "../panels/types";

/**
 * Default layouts (DESIGN.md, Layouts): built for the dock's size when a layout is first shown or reset, so every panel in it gets the
 * room its controls need at that size. All sizes are CSS px of a dock group's outer box.
 */

/** A group's frame: its 1 px border and the dock's 2 px margin, on both sides. */
const FRAME = 6;
/** A tab bar: Studio's on every group; Booth's only on a group with more than one panel (DESIGN.md, Booth rules: targets). */
const TABS = { studio: 28, booth: BOOTH_SIZES.target } as const;

/**
 * Booth deck panels by width (panels/deck: `l` from 476 px of deck, `m` from 340, `s` at the least; the group is 10 px wider than the
 * deck in it) and the height each needs for every performance control.
 */
const BOOTH_DECKS = [{ width: 486, height: 358 }, { width: 350, height: 408 }, { width: BOOTH_SIZES.deck, height: 504 }] as const;
/** Studio deck panels: `l` (from 620 px of deck) puts the readouts beside the title; `s` stacks and keeps its eight pads at 28 px. */
const STUDIO_DECKS = [{ width: 630, height: 236 }, { width: 280, height: 312 }] as const;
/**
 * The mixer's width: the least that shows every strip's three EQ bands, filter and fader (Booth 2: and the full-height master meter
 * beside them, from 384 px of desk), and the most it is given by default.
 */
const MIXER = {
  studio: { 2: { least: 296, most: 360 }, 4: { least: 304, most: 440 } },
  booth: { 2: { least: 392, most: 440 }, 4: { least: 424, most: 560 } },
} as const;
/** Waveform lanes per deck: the least a lane is drawn at, and what the default gives one when there is room. */
const LANE = { studio: { least: 72, most: 104 }, booth: { least: 52, most: 96 } } as const;
/** Four Studio lanes keep their 22 px overview and 40 px of scrolling detail each. */
const LANE_FOUR = { studio: { least: 64, most: 80 }, booth: { least: 52, most: 96 } } as const;
/**
 * Panel bodies: the slim library (Studio: its tab bar, search, chips, column heads, five 32 px rows and the status line; Booth: search
 * and rows), the Booth effects rack (every slot) and the pad grid (all 64 pads).
 */
const BODY = { library: { studio: 336, booth: 226, comfortable: 360 }, effects: 338, pads: 580 } as const;
/** The window around the dock: the 48 px top bar, the 28 px hint bar and the dock's 4 px edges. */
const WINDOW_FRAME = { width: 8, height: 48 + 28 + 4 } as const;
/** The dock in the reference window, 1920 × 1080. */
const REFERENCE = { width: 1920 - WINDOW_FRAME.width, height: 1080 - WINDOW_FRAME.height } as const;
/** The smallest window Booth's default layouts keep every target in (DESIGN.md, Layouts); below it the dock scrolls. */
export const BOOTH_WINDOW: Readonly<Record<DeckCount, Size>> = { 2: { width: 1440, height: 810 }, 4: { width: 1440, height: 870 } };

/**
 * The size a default is planned for: the dock's, but never less than Booth's smallest window (below it the dock scrolls rather than
 * squeeze targets), and the reference window for a dock not laid out yet (it scales when it gets its size).
 */
function planned(api: DockviewApi, workspace: Workspace, decks: DeckCount): Size {
  if (api.width <= 0 || api.height <= 0) return REFERENCE;
  if (workspace === "studio") return { width: api.width, height: api.height };
  const least = BOOTH_WINDOW[decks];
  return { width: Math.max(api.width, least.width - WINDOW_FRAME.width), height: Math.max(api.height, least.height - WINDOW_FRAME.height) };
}
/** Booth's right column: the pad grid's eight 56 px pads and their row keys across. */
const COLUMN = 640;

interface Size {
  readonly width: number;
  readonly height: number;
}

/**
 * The smallest size each panel keeps its controls in (outer group size), enforced by the dock: a sash stops there instead of squeezing
 * controls over each other. A deck's height is its own (it tells its group what its layout needs), so a deck here holds only its width.
 */
export function panelMinimum(id: string, workspace: Workspace, decks: DeckCount): Size {
  const booth = workspace === "booth";
  if (/^deck-[1-4]$/.test(id)) return { width: booth ? BOOTH_SIZES.deck : STUDIO_DECKS[1].width, height: 0 };
  switch (id) {
    case "mixer": return { width: MIXER[workspace][decks].least, height: 220 };
    case "waveforms": return { width: 400, height: decks * (decks === 4 ? LANE_FOUR : LANE)[workspace].least + FRAME };
    case "library": return { width: 360, height: BODY.library[workspace] + FRAME };
    case "pads": return booth ? { width: COLUMN - 8, height: BODY.pads + FRAME } : { width: 360, height: 200 };
    case "effects": return booth ? { width: COLUMN - 8, height: BODY.effects + FRAME } : { width: 320, height: 200 };
    default: return { width: 320, height: 200 };
  }
}

/** One dock group: its panels as tabs (the first is shown unless another is marked active) and its size along the stack. */
interface Group {
  readonly panels: readonly PanelDescriptor[];
  readonly size?: number;
  /** The panel in front when it is not the first. */
  readonly front?: string;
}

/**
 * Where a default layout puts things. `top` (waveforms, or Booth's waveforms with the library as a tab where the library cannot fit
 * below the decks), the decks row, and `bottom` groups left to right; Booth's right column when the window is wide and tall enough.
 */
interface Plan {
  readonly top: Group;
  readonly row: Row;
  readonly bottom: readonly Group[];
  readonly column: { readonly width: number; readonly groups: readonly Group[] } | null;
}

const inRegion = (workspace: Workspace, decks: DeckCount, region: Region): readonly PanelDescriptor[] =>
  PANELS.filter((panel) => panel.placement?.[workspace]?.region === region && panelFits(panel, workspace, decks))
    .sort((a, b) => a.placement![workspace]!.order - b.placement![workspace]!.order);

interface Row {
  readonly height: number;
  readonly mixer: number;
  /** Studio with four decks too narrow for four deck panels: deck C is a tab behind A and D behind B. */
  readonly tabbed: boolean;
}

/**
 * The decks row across `width`: the largest deck layout that leaves the mixer all its bands, the mixer up to its default, decks the rest.
 * `columns` is how many deck panels sit side by side (two when Studio tabs C and D behind A and B).
 */
function fitRow(width: number, workspace: Workspace, decks: DeckCount, columns: number = decks): Row | null {
  const mixer = MIXER[workspace][decks];
  const shapes = workspace === "booth" ? BOOTH_DECKS : STUDIO_DECKS;
  const shape = shapes.find((one) => width - columns * one.width >= mixer.least);
  if (!shape) return null;
  return { height: shape.height + FRAME + (workspace === "studio" ? TABS.studio : 0), mixer: Math.min(mixer.most, width - columns * shape.width), tabbed: columns < decks };
}

/** Waveforms for `decks` lanes: between their least and the default's most, as `room` allows. */
function waveforms(workspace: Workspace, decks: DeckCount, room: number): number {
  const lane = (decks === 4 ? LANE_FOUR : LANE)[workspace];
  const chrome = FRAME + (workspace === "studio" ? TABS.studio : 0);
  return Math.max(decks * lane.least, Math.min(decks * lane.most, room - chrome)) + chrome;
}

/**
 * The default layout for a dock of `width` × `height` (DESIGN.md, Layouts). Decks and mixer come first: the decks row spans the dock and
 * gets the height its deck layout needs. Studio: waveforms over it, and below it one tab group with the library first. Booth: with room
 * for a right column of pad grid over effects beside two (or four) decks, that column; otherwise waveforms over the row and the library
 * beside the effects (and the pad grid, when it fits) below it, or, when not even the library fits below, the library as a tab of the
 * waveforms group.
 */
function plan(workspace: Workspace, decks: DeckCount, width: number, height: number): Plan {
  const library = inRegion(workspace, decks, "main");
  const tools = inRegion(workspace, decks, "side");
  const waves = inRegion(workspace, decks, "waveforms");
  if (workspace === "studio") {
    // Four decks that do not fit side by side go two by two: C behind A, D behind B, each a tab.
    const row = fitRow(width, workspace, decks) ?? fitRow(width, workspace, decks, 2)
      ?? { height: STUDIO_DECKS[1].height + FRAME + TABS.studio, mixer: MIXER.studio[decks].least, tabbed: decks === 4 };
    const rest = height - row.height;
    // Too short for the waveforms and five library rows under the decks: the library and tools are tabs beside the waveforms.
    if (rest < waveforms(workspace, decks, 0) + BODY.library.studio + FRAME) {
      // Studio prepares crates, so the library is in front (and the switch to Studio focuses its search).
      return { top: { panels: [...waves, ...library, ...tools], size: Math.max(rest, waveforms(workspace, decks, 0)), front: "library" }, row, bottom: [], column: null };
    }
    // Studio prepares crates: the library keeps a comfortable height before the waveforms grow past their least.
    const bottom = BODY.library.comfortable + FRAME + TABS.studio;
    return { top: { panels: waves, size: waveforms(workspace, decks, rest - bottom) }, row, bottom: [{ panels: [...library, ...tools] }], column: null };
  }
  const pads = tools;
  const effects = inRegion(workspace, decks, "side-bottom");
  const libraryHeight = BODY.library.booth + FRAME;
  const padsHeight = BODY.pads + FRAME;
  const effectsHeight = BODY.effects + FRAME;
  const lanes = (room: number) => waveforms(workspace, decks, room);

  const left = fitRow(width - COLUMN, workspace, decks);
  if (left && height >= padsHeight + effectsHeight && height >= lanes(0) + left.height + libraryHeight) {
    return {
      top: { panels: waves, size: lanes(height - left.height - libraryHeight) },
      row: left,
      bottom: [{ panels: library }],
      column: { width: COLUMN, groups: [{ panels: pads, size: padsHeight }, { panels: effects }] },
    };
  }
  const row = fitRow(width, workspace, decks) ?? { height: BOOTH_DECKS[2].height + FRAME, mixer: MIXER.booth[decks].least, tabbed: false };
  const rest = height - row.height;
  if (rest < lanes(0) + libraryHeight) {
    return { top: { panels: [...waves, ...library], size: rest }, row, bottom: [], column: null };
  }
  const below = rest - lanes(0);
  const withEffects = below >= effectsHeight && width >= 360 + COLUMN;
  const withPads = below >= padsHeight && width >= 360 + COLUMN * (withEffects ? 2 : 1);
  const bottomHeight = Math.max(libraryHeight, withEffects ? effectsHeight : 0, withPads ? padsHeight : 0);
  return {
    top: { panels: waves, size: lanes(rest - bottomHeight) },
    row,
    bottom: [{ panels: library }, ...(withPads ? [{ panels: pads, size: COLUMN }] : []), ...(withEffects ? [{ panels: effects, size: COLUMN }] : [])],
    column: null,
  };
}

/** The dock's options for a panel: its component, title and minimum size here. */
function panelOptions(id: string, title: string, workspace: Workspace, decks: DeckCount) {
  const minimum = panelMinimum(id, workspace, decks);
  return { id, component: id, title, minimumWidth: minimum.width, minimumHeight: minimum.height };
}

const add = (api: DockviewApi, workspace: Workspace, decks: DeckCount, panel: PanelDescriptor, position?: AddPanelOptions["position"]) =>
  api.addPanel({ ...panelOptions(panel.id, panel.title, workspace, decks), ...(position ? { position } : {}) });

/** Adds a group's panels as tabs placed at `position`; answers the first panel's id. */
function addGroup(api: DockviewApi, workspace: Workspace, decks: DeckCount, panels: readonly PanelDescriptor[], position?: AddPanelOptions["position"]): string | null {
  const [first, ...rest] = panels;
  if (!first) return null;
  add(api, workspace, decks, first, position);
  for (const panel of rest) add(api, workspace, decks, panel, { referencePanel: first.id, direction: "within" });
  api.getPanel((panels.find((panel) => panel.placement?.[workspace]?.active) ?? first).id)?.api.setActive();
  return first.id;
}

/** Builds a workspace's default layout for a deck count at the dock's present size (DESIGN.md, Layouts). */
export function applyDefaultLayout(api: DockviewApi, workspace: Workspace, decks: DeckCount): void {
  api.clear();
  const { width, height } = planned(api, workspace, decks);
  const layout = plan(workspace, decks, width, height);
  const top = addGroup(api, workspace, decks, layout.top.panels);
  const all = inRegion(workspace, decks, "decks");
  /** Deck C behind A and D behind B when the row is tabbed. */
  const behind: Readonly<Record<string, string>> = layout.row.tabbed ? { "deck-3": "deck-1", "deck-4": "deck-2" } : {};
  const row = all.filter((panel) => !behind[panel.id]);
  let previous: string | null = null;
  for (const panel of row) {
    add(api, workspace, decks, panel, previous ? { referencePanel: previous, direction: "right" } : top ? { referencePanel: top, direction: "below" } : undefined);
    previous = panel.id;
  }
  for (const panel of all) {
    const front = behind[panel.id];
    if (!front) continue;
    add(api, workspace, decks, panel, { referencePanel: front, direction: "within" });
    api.getPanel(front)?.api.setActive();
  }
  const bottom: { id: string; size?: number }[] = [];
  for (const group of layout.bottom) {
    const reference = bottom[bottom.length - 1];
    const id = addGroup(api, workspace, decks, group.panels, reference ? { referencePanel: reference.id, direction: "right" } : { direction: "below" });
    if (id) bottom.push({ id, ...(group.size ? { size: group.size } : {}) });
  }
  const column: { id: string; size?: number }[] = [];
  for (const group of layout.column?.groups ?? []) {
    const reference = column[column.length - 1];
    const id = addGroup(api, workspace, decks, group.panels, reference ? { referencePanel: reference.id, direction: "below" } : { direction: "right" });
    if (id) column.push({ id, ...(group.size ? { size: group.size } : {}) });
  }
  // The top panel opened first; the waveforms stay in front of a library tab beside them, except where the plan names another.
  if (top) api.getPanel(layout.top.front ?? top)?.api.setActive();

  const group = (id: string) => api.getPanel(id)?.group.api;
  if (layout.column && column[0]) group(column[0].id)?.setSize({ width: layout.column.width });
  for (const one of column) if (one.size) group(one.id)?.setSize({ height: one.size });
  if (top && layout.top.size) group(top)?.setSize({ height: layout.top.size });
  if (row[0]) group(row[0].id)?.setSize({ height: layout.row.height });
  for (const one of bottom) if (one.size) group(one.id)?.setSize({ width: one.size });
  const mixer = row.find((panel) => panel.id === "mixer");
  if (mixer) group(mixer.id)?.setSize({ width: layout.row.mixer });
  const decksOnly = row.filter((panel) => panel !== mixer);
  const share = (width - (layout.column?.width ?? 0) - layout.row.mixer) / Math.max(1, decksOnly.length);
  for (const panel of decksOnly) group(panel.id)?.setSize({ width: Math.max(panelMinimum(panel.id, workspace, decks).width, share) });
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

/**
 * A saved layout with today's panel minimums, so a layout saved before a minimum changed cannot squeeze a panel below it, and one saved
 * when decks had a fixed height no longer holds it (the deck states its own).
 */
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
