import { render } from "@testing-library/react";
import { DockviewReact, type DockviewApi } from "dockview-react";
import { describe, expect, it } from "vitest";
import { PANELS } from "../panels/registry";
import { applyDefaultLayout, BOOTH_DECK_HEIGHT, BOOTH_DECK_WIDTH, DOCK_MINIMUM, panelMinimum, restoreLayout } from "./layout";
import { LAYOUT_KEYS, type LayoutKey } from "./profiles";

const COMPONENTS = Object.fromEntries(PANELS.map((panel) => [panel.id, () => null]));

/** A dock of `width` × `height` CSS px (jsdom does no CSS layout; the dock's own splitview arithmetic is what is tested). */
function dock(width: number, height: number): DockviewApi {
  let api: DockviewApi | null = null;
  render(<DockviewReact components={COMPONENTS} onReady={(event) => { api = event.api; }} />);
  api!.layout(width, height);
  return api!;
}

const parse = (key: LayoutKey) => {
  const [workspace, decks] = key.split("-") as ["studio" | "booth", "2" | "4"];
  return { workspace, decks: Number(decks) as 2 | 4 };
};

const deckIds = (api: DockviewApi) => api.panels.filter((panel) => /^deck-\d$/.test(panel.id));

describe("default layouts", () => {
  it.each(LAYOUT_KEYS)("%s at its minimum dock keeps every panel at or above its minimum, nothing past the dock's edge", (key) => {
    const { workspace, decks } = parse(key);
    const { width, height } = DOCK_MINIMUM[key];
    const api = dock(width, height);
    applyDefaultLayout(api, workspace, decks);
    for (const panel of api.panels) {
      const minimum = panelMinimum(panel.id, workspace, decks);
      expect.soft(panel.group.width, `${panel.id} width`).toBeGreaterThanOrEqual(minimum.width);
      expect.soft(panel.group.height, `${panel.id} height`).toBeGreaterThanOrEqual(minimum.height);
    }
    const row = deckIds(api).map((panel) => panel.group.width).reduce((sum, one) => sum + one, 0) + (api.getPanel("mixer")?.group.width ?? 0);
    expect(row).toBeLessThanOrEqual(width - (workspace === "booth" ? (api.getPanel("pads")?.group.width ?? 0) : 0));
  });

  it.each(["booth-2", "booth-4"] as const)("%s gives every deck four 56 px pads across and the full performance height: decks never scroll", (key) => {
    const { workspace, decks } = parse(key);
    const api = dock(DOCK_MINIMUM[key].width, DOCK_MINIMUM[key].height);
    applyDefaultLayout(api, workspace, decks);
    expect(deckIds(api)).toHaveLength(decks);
    for (const panel of deckIds(api)) {
      expect(panel.group.width).toBeGreaterThanOrEqual(BOOTH_DECK_WIDTH);
      expect(panel.group.height).toBeGreaterThanOrEqual(BOOTH_DECK_HEIGHT);
    }
    expect(BOOTH_DECK_WIDTH).toBeGreaterThanOrEqual(4 * 56 + 3 * 4 + 16);
  });

  it("stops a sash at a panel's minimum instead of squeezing its controls", () => {
    const api = dock(1672, 970);
    applyDefaultLayout(api, "studio", 2);
    const deck = api.getPanel("deck-1")!;
    deck.group.api.setSize({ width: 120, height: 80 });
    expect(deck.group.width).toBeGreaterThanOrEqual(panelMinimum("deck-1", "studio", 2).width);
    expect(deck.group.height).toBeGreaterThanOrEqual(panelMinimum("deck-1", "studio", 2).height);
    const library = api.getPanel("library")!;
    library.group.api.setSize({ height: 40 });
    expect(library.group.height).toBeGreaterThanOrEqual(panelMinimum("library", "studio", 2).height);
  });

  it("brings today's minimums to a layout saved without them", () => {
    const api = dock(1672, 970);
    applyDefaultLayout(api, "studio", 2);
    const saved = api.toJSON() as unknown as { panels: Record<string, Record<string, unknown>> };
    for (const panel of Object.values(saved.panels)) {
      delete panel.minimumWidth;
      delete panel.minimumHeight;
    }
    const again = dock(1672, 970);
    expect(restoreLayout(again, saved, "studio", 2)).toBe(true);
    expect(again.getPanel("deck-1")!.minimumWidth).toBe(panelMinimum("deck-1", "studio", 2).width);
    again.getPanel("deck-1")!.group.api.setSize({ width: 100 });
    expect(again.getPanel("deck-1")!.group.width).toBeGreaterThanOrEqual(panelMinimum("deck-1", "studio", 2).width);
  });
});
