import type { ComponentType } from "react";
import type { Workspace } from "../bridge/control";
import type { DeckCount } from "../state/decks";

/**
 * Regions of the default layouts (DESIGN.md, Layouts): waveforms across the top, the decks row (deck panels and mixer by `order`), the
 * main area (library and its tabs), the side tab group (Studio: right of the main area; Booth: the right column) and its lower half (Booth).
 */
export type Region = "waveforms" | "decks" | "main" | "side" | "side-bottom";

export interface Placement {
  readonly region: Region;
  /** Left-to-right in the decks row, tab order elsewhere. Decks row: C 10, A 20, mixer 30, B 40, D 50. */
  readonly order: number;
  /** The tab shown first in its group. */
  readonly active?: true;
}

/** What `src/panels/<name>/index.ts(x)` exports as `panel` (or `panels`, for one module with several, like the decks). */
export interface PanelDescriptor {
  /** The dock id, also the `view.panel.open` name. */
  readonly id: string;
  readonly title: string;
  readonly component: ComponentType;
  /** Workspaces the panel can open in. */
  readonly workspaces: readonly Workspace[];
  /** Opens as a floating sheet on demand (Studio only); never part of a default layout. */
  readonly sheet?: true;
  /** Deck counts it exists in (decks C and D: 4 only); both when absent. */
  readonly decks?: readonly DeckCount[];
  /** Where each workspace's default layout puts it; absent there, it opens from the Panels menu. */
  readonly placement?: Partial<Record<Workspace, Placement>>;
}

export interface PanelModule {
  readonly panel?: PanelDescriptor;
  readonly panels?: readonly PanelDescriptor[];
}
