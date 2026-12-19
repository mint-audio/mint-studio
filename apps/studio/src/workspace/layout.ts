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
/**
 * Waveform lanes per deck: the least a lane is drawn at, and what the default gives one when there is room. Booth's lanes are the
 * performance view's main element: after the decks row and the library's least they take the spare height, up to `most`, before the
 * library grows.
 */
const LANE = { studio: { least: 72, most: 104 }, booth: { least: 52, most: 160 } } as const;
/** Four Studio lanes keep their 22 px overview and 40 px of scrolling detail each. */
const LANE_FOUR = { studio: { least: 64, most: 80 }, booth: { least: 52, most: 120 } } as const;
/**
 * What a Booth default gives each lane before the library, effects or pad grid get more than their least (DESIGN.md, Layouts: lanes of
 * about 100 px with two decks, 80 with four, so the kicks are big enough to beat-match by eye). Where even that does not fit over the
 * library's least, the library is a tab beside the waveforms, waveforms in front.
 */
const BOOTH_LANE_WANT: Readonly<Record<DeckCount, number>> = { 2: 100, 4: 80 };
/**
 * Panel bodies: the library (Studio: its tab bar, search, chips, column heads, three 32 px rows and the status line, so Studio fits the
 * 1280 × 720 minimum window; a default gives it `comfortable` when there is room), the slim Booth library (search and three 48 px rows
 * beside the rail: 44 + 3 × 48 + the rail's header and gaps), the Booth effects rack (every slot) and the pad grid (all 64 pads).
 */
const BODY = { library: { studio: 272, booth: 240, comfortable: 360 }, effects: 338, pads: 580 } as const;
const libraryBody = (workspace: Workspace): number => (workspace === "studio" ? BODY.library.studio : BODY.library.booth);
/** The window around the dock: the 48 px top bar, the 28 px hint bar and the dock's 4 px edges. */
const WINDOW_FRAME = { width: 8, height: 48 + 28 + 4 } as const;
/** The dock in the reference window, 1920 × 1080. */
const REFERENCE = { width: 1920 - WINDOW_FRAME.width, height: 1080 - WINDOW_FRAME.height } as const;
/**
 * The smallest window Mint Studio opens at (DESIGN.md, Layouts; the Tauri window's `minWidth` and `minHeight`): every Studio default keeps
 * its controls in it. Booth needs more (below).
 */
export const MINIMUM_WINDOW: Size = { width: 1280, height: 720 };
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
    case "library": return { width: 360, height: libraryBody(workspace) + FRAME };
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
 * Where a default layout puts things. `top` (waveforms, or the waveforms with the library as a tab where neither fits beside the other),
 * `beside` it (Studio's library tab group where the waveforms and library fit side by side but not one over the other), the decks row,
 * and `bottom` groups left to right, `bottomHeight` high; Booth's right column when the window is wide and tall enough.
 */
interface Plan {
  readonly top: Group;
  readonly beside: (Group & { readonly width: number }) | null;
  readonly row: Row;
  readonly bottom: readonly Group[];
  readonly bottomHeight: number;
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
 * gets the height its deck layout needs. Studio: waveforms over it, and below it one tab group with the library first; where the
 * waveforms and three library rows do not fit one over the other, the library's group beside the waveforms over the row, and only where
 * not even that fits, the library as a tab of the waveforms group. Booth: with room for a right column of pad grid over effects beside
 * two (or four) decks, that column; otherwise waveforms over the row and the library beside the effects (and the pad grid, when it fits)
 * below it, or, when not even the library fits below, the library as a tab of the waveforms group.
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
    const libraryLeast = BODY.library.studio + FRAME;
    if (rest < waveforms(workspace, decks, 0) + libraryLeast) {
      // Too short for the waveforms over three library rows: side by side over the decks where both get their least, so every lane
      // stays on screen (four decks at 1440 × 900, the 1280 × 720 minimum window).
      const wavesWidth = Math.round(width / 2);
      const least = { waves: panelMinimum("waveforms", workspace, decks), library: panelMinimum("library", workspace, decks) };
      if (rest >= Math.max(least.waves.height, least.library.height) && wavesWidth >= least.waves.width && width - wavesWidth >= least.library.width) {
        return { top: { panels: waves, size: rest }, beside: { panels: [...library, ...tools], width: width - wavesWidth }, row, bottom: [], bottomHeight: 0, column: null };
      }
      // Not even that: the library and tools are tabs beside the waveforms. Studio prepares crates, so the library is in front (and the
      // switch to Studio focuses its search).
      return { top: { panels: [...waves, ...library, ...tools], size: Math.max(rest, waveforms(workspace, decks, 0)), front: "library" }, beside: null, row, bottom: [], bottomHeight: 0, column: null };
    }
    // Studio prepares crates: the library keeps a comfortable height before the waveforms grow past their least.
    const bottom = BODY.library.comfortable + FRAME + TABS.studio;
    const top = waveforms(workspace, decks, rest - bottom);
    return { top: { panels: waves, size: top }, beside: null, row, bottom: [{ panels: [...library, ...tools] }], bottomHeight: rest - top, column: null };
  }
  const pads = tools;
  const effects = inRegion(workspace, decks, "side-bottom");
  const libraryHeight = BODY.library.booth + FRAME;
  const padsHeight = BODY.pads + FRAME;
  const effectsHeight = BODY.effects + FRAME;
  const lanes = (room: number) => waveforms(workspace, decks, room);
  const wanted = lanes(decks * BOOTH_LANE_WANT[decks] + FRAME);

  // The right column only where the decks beside it keep a wide layout (`l` or `m`): squeezing them to `s` (504 tall) to make room for
  // the pad grid would leave the waveforms the smallest thing on screen, so then the pad grid opens from the Panels menu instead.
  const left = fitRow(width - COLUMN, workspace, decks);
  const wideDecks = left !== null && left.height <= BOOTH_DECKS[1].height + FRAME;
  if (left && wideDecks && height >= padsHeight + effectsHeight && height >= wanted + left.height + libraryHeight) {
    const top = lanes(height - left.height - libraryHeight);
    return {
      top: { panels: waves, size: top },
      beside: null,
      row: left,
      bottom: [{ panels: library }],
      bottomHeight: height - left.height - top,
      column: { width: COLUMN, groups: [{ panels: pads, size: padsHeight }, { panels: effects }] },
    };
  }
  const row = fitRow(width, workspace, decks) ?? { height: BOOTH_DECKS[2].height + FRAME, mixer: MIXER.booth[decks].least, tabbed: false };
  const rest = height - row.height;
  if (rest < wanted + libraryHeight) {
    return { top: { panels: [...waves, ...library], size: rest }, beside: null, row, bottom: [], bottomHeight: 0, column: null };
  }
  const below = rest - wanted;
  const withEffects = below >= effectsHeight && width >= 360 + COLUMN;
  const withPads = below >= padsHeight && width >= 360 + COLUMN * (withEffects ? 2 : 1);
  const bottomHeight = Math.max(libraryHeight, withEffects ? effectsHeight : 0, withPads ? padsHeight : 0);
  const top = lanes(rest - bottomHeight);
  return {
    top: { panels: waves, size: top },
    beside: null,
    row,
    bottom: [{ panels: library }, ...(withPads ? [{ panels: pads, size: COLUMN }] : []), ...(withEffects ? [{ panels: effects, size: COLUMN }] : [])],
    bottomHeight: rest - top,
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
  const beside = top && layout.beside ? addGroup(api, workspace, decks, layout.beside.panels, { referencePanel: top, direction: "right" }) : null;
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
  if (beside && layout.beside) group(beside)?.setSize({ width: layout.beside.width });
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

type Position = NonNullable<AddPanelOptions["position"]>;

/** A group to size once the panel is in: the group holding panel `id` (`null`: the reopened panel's own), to the default's size. */
interface Resize {
  readonly id: string | null;
  readonly width?: number;
  readonly height?: number;
}

/** Where a reopened panel goes, and the groups to give their default sizes there, in order. */
interface Placement {
  readonly position?: Position;
  readonly sizes: readonly Resize[];
}

/** The first of `ids` open in the dock. */
const firstOpen = (api: DockviewApi, ids: readonly string[]): string | undefined => ids.find((id) => api.getPanel(id) !== undefined);
const ids = (group: Group): readonly string[] => group.panels.map((panel) => panel.id);

/**
 * Where panel `id` goes back to when it was closed: its slot in this workspace's default layout at the dock's present size (DESIGN.md,
 * Layouts), placed against what is open now, so the rest of the DJ's layout stays as it is.
 * - A panel whose default group still has a panel open joins it as a tab.
 * - Otherwise it goes beside its open neighbours in its slot: a deck or the mixer in the row, a bottom group beside the others, a Booth
 *   column group over or under the other; the waveforms over the decks row (or left of Studio's library beside them). It and its
 *   neighbours take the default's sizes, and the decks row its layout's height (decks come first).
 * - A panel the default leaves out at this size (Booth's pad grid where the decks and lanes need the room), and one whose slot the dock
 *   cannot reach, joins a tool group as a tab (effects first, then the library), never a new full-height column that squeezes the lanes
 *   and library under their minimums.
 */
function reopenPlacement(api: DockviewApi, id: string, workspace: Workspace, decks: DeckCount): Placement {
  const { width, height } = planned(api, workspace, decks);
  const layout = plan(workspace, decks, width, height);
  // A Booth right column makes the dock's root a row: "above" and "below" the whole dock would then run across the column too.
  const vertical = api.panels.length === 0 || (api.toJSON().grid.orientation as string) === "VERTICAL";
  const rowPanels = inRegion(workspace, decks, "decks").map((panel) => panel.id);
  const deck = firstOpen(api, rowPanels);
  const rowHeight: readonly Resize[] = deck ? [{ id: deck, height: layout.row.height }] : [];
  const within = (reference: string): Placement => ({ position: { referencePanel: reference, direction: "within" }, sizes: [] });
  // A tool group's tab: the right-most open tool first (Booth's effects), then the library, then the waveforms' group.
  const asTab = (): Placement => {
    const tools = [...[...(layout.column?.groups ?? [])].reverse(), ...[...layout.bottom].reverse(), ...(layout.beside ? [layout.beside] : []), layout.top];
    const reference = firstOpen(api, tools.flatMap(ids).filter((one) => one !== id)) ?? api.panels[0]?.id;
    return reference ? { ...within(reference), sizes: rowHeight } : { sizes: [] };
  };
  /** The default's sizes for the open groups of a slot's sequence, along it. */
  const sizesOf = (groups: readonly Group[], along: "width" | "height"): readonly Resize[] => groups.flatMap((group) => {
    const open = group.panels.some((panel) => panel.id === id) ? id : firstOpen(api, ids(group));
    return open && group.size ? [{ id: open === id ? null : open, [along]: group.size }] : [];
  });

  const slots: { readonly slot: "top" | "beside" | "row" | "bottom" | "column"; readonly groups: readonly (readonly string[])[] }[] = [
    { slot: "top", groups: [ids(layout.top)] },
    { slot: "beside", groups: layout.beside ? [ids(layout.beside)] : [] },
    // Tabbed decks: C shares A's group and D B's.
    { slot: "row", groups: layout.row.tabbed ? rowPanels.filter((one) => one !== "deck-3" && one !== "deck-4").map((one) => (one === "deck-1" ? [one, "deck-3"] : one === "deck-2" ? [one, "deck-4"] : [one])) : rowPanels.map((one) => [one]) },
    { slot: "bottom", groups: layout.bottom.map(ids) },
    { slot: "column", groups: (layout.column?.groups ?? []).map(ids) },
  ];
  const home = slots.flatMap(({ slot, groups }) => groups.map((group, index) => ({ slot, groups, group, index }))).find(({ group }) => group.includes(id));
  if (!home) return asTab();
  const partner = firstOpen(api, home.group.filter((one) => one !== id));
  if (partner) return within(partner);

  const { slot, groups, index } = home;
  // The nearest open group before it in its slot, else after it.
  const before = groups.slice(0, index).reverse().map((group) => firstOpen(api, group)).find((one) => one !== undefined);
  const after = groups.slice(index + 1).map((group) => firstOpen(api, group)).find((one) => one !== undefined);
  switch (slot) {
    case "row":
      if (before) return { position: { referencePanel: before, direction: "right" }, sizes: [] };
      if (after) return { position: { referencePanel: after, direction: "left" }, sizes: [] };
      return asTab();
    case "bottom": {
      const sizes = [...sizesOf(layout.bottom, "width"), ...rowHeight];
      if (before) return { position: { referencePanel: before, direction: "right" }, sizes };
      if (after) return { position: { referencePanel: after, direction: "left" }, sizes };
      // Under everything, unless a Booth column stands beside the decks and would be squeezed: then a tab.
      return vertical ? { position: { direction: "below" }, sizes: [{ id: null, height: layout.bottomHeight }, ...sizes] } : asTab();
    }
    case "column": {
      const sizes = sizesOf(layout.column?.groups ?? [], "height");
      if (before) return { position: { referencePanel: before, direction: "below" }, sizes };
      if (after) return { position: { referencePanel: after, direction: "above" }, sizes };
      return { position: { direction: "right" }, sizes: [{ id: null, width: layout.column?.width ?? COLUMN }, ...sizes] };
    }
    case "top":
    case "beside": {
      const top: readonly Resize[] = [{ id: slot === "top" ? null : firstOpen(api, ids(layout.top)) ?? null, height: layout.top.size ?? 0 }, ...rowHeight];
      const beside: readonly Resize[] = layout.beside ? [{ id: slot === "beside" ? null : firstOpen(api, ids(layout.beside)) ?? null, width: layout.beside.width }] : [];
      const other = firstOpen(api, slot === "top" ? (layout.beside ? ids(layout.beside) : []) : ids(layout.top));
      if (other) return { position: { referencePanel: other, direction: slot === "top" ? "left" : "right" }, sizes: [...beside, ...top] };
      if (vertical) return { position: { direction: "above" }, sizes: top };
      // A Booth column beside the decks: over the library, still across the decks' width, rather than over the column too.
      const library = firstOpen(api, layout.bottom.flatMap(ids));
      return library ? { position: { referencePanel: library, direction: "above" }, sizes: top } : asTab();
    }
  }
}

/**
 * Brings a dock panel back if it was closed, then focuses it: in its default slot (`reopenPlacement`). Answers false when it cannot open
 * here; sheets are never dock panels (the workspace shows them in its side sheet).
 */
export function openPanel(api: DockviewApi, id: string, workspace: Workspace, decks: DeckCount): boolean {
  const panel = panelById(id);
  if (!panel || panel.sheet || !panelFits(panel, workspace, decks)) return false;
  const existing = api.getPanel(id);
  if (existing) {
    existing.api.setActive();
    return true;
  }
  const { position, sizes } = reopenPlacement(api, id, workspace, decks);
  const added = api.addPanel({ ...panelOptions(id, panel.title, workspace, decks), ...(position ? { position } : {}) });
  for (const { id: of, width, height } of sizes) {
    const group = of === null ? added.group : api.getPanel(of)?.group;
    group?.api.setSize({ ...(width ? { width } : {}), ...(height ? { height } : {}) });
  }
  added.api.setActive();
  return true;
}
