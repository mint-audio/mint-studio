import { BOOTH_SIZES } from "@mint-studio/theme";
import { render } from "@testing-library/react";
import { DockviewReact, type DockviewApi } from "dockview-react";
import { describe, expect, it } from "vitest";
import { PANELS } from "../panels/registry";
import { applyDefaultLayout, panelMinimum, restoreLayout } from "./layout";
import { LAYOUT_KEYS, type LayoutKey } from "./profiles";

const COMPONENTS = Object.fromEntries(PANELS.map((panel) => [panel.id, () => null]));

/** A dock of `width` × `height` CSS px (jsdom does no CSS layout; the dock's own splitview arithmetic is what is tested). */
function dock(width: number, height: number): DockviewApi {
  let api: DockviewApi | null = null;
  render(<DockviewReact components={COMPONENTS} onReady={(event) => { api = event.api; }} />);
  api!.layout(width, height);
  return api!;
}

/** The dock in a window: less the 48 px top bar, the 28 px hint bar and the dock's 4 px edges. */
const inWindow = (width: number, height: number) => dock(width - 8, height - 80);
const WINDOWS = [[1440, 900], [1680, 1050], [1920, 1080], [2560, 1440]] as const;

const parse = (key: LayoutKey) => {
  const [workspace, decks] = key.split("-") as ["studio" | "booth", "2" | "4"];
  return { workspace, decks: Number(decks) as 2 | 4 };
};

const deckIds = (api: DockviewApi) => api.panels.filter((panel) => /^deck-\d$/.test(panel.id));
/** The height a Booth deck's layout needs at a group width (panels/deck: l from 486 px of group, m from 350). */
const boothDeckHeight = (width: number) => (width >= 486 ? 358 : width >= 350 ? 408 : 504);
const studioDeckHeight = (width: number) => (width >= 630 ? 236 : 312);

describe("default layouts", () => {
  const cases = LAYOUT_KEYS.flatMap((key) => WINDOWS.map(([width, height]) => [key, width, height] as const));

  it.each(cases)("%s in a %i × %i window keeps every panel at its minimum and every deck at its layout's height, inside the dock", (key, width, height) => {
    const { workspace, decks } = parse(key);
    const api = inWindow(width, height);
    applyDefaultLayout(api, workspace, decks);
    expect(deckIds(api)).toHaveLength(decks);
    for (const panel of api.panels) {
      const minimum = panelMinimum(panel.id, workspace, decks);
      expect.soft(panel.group.width, `${panel.id} width`).toBeGreaterThanOrEqual(minimum.width);
      expect.soft(panel.group.height, `${panel.id} height`).toBeGreaterThanOrEqual(minimum.height);
    }
    const tabBar = workspace === "studio" ? 28 : 0;
    for (const panel of deckIds(api)) {
      const needs = (workspace === "booth" ? boothDeckHeight(panel.group.width) : studioDeckHeight(panel.group.width)) + 6 + tabBar;
      expect.soft(panel.group.height, `${panel.id} height at ${panel.group.width} px`).toBeGreaterThanOrEqual(needs);
    }
    const row = [...deckIds(api), api.getPanel("mixer")!].reduce((sum, panel) => sum + panel.group.width, 0);
    expect(row).toBeLessThanOrEqual(api.width);
    expect(api.minimumWidth).toBeLessThanOrEqual(api.width);
    expect(api.minimumHeight).toBeLessThanOrEqual(api.height);
  });

  it("gives Booth decks four 56 px pads across", () => {
    expect(panelMinimum("deck-1", "booth", 4).width).toBe(BOOTH_SIZES.deck);
    expect(BOOTH_SIZES.deck).toBeGreaterThanOrEqual(4 * BOOTH_SIZES.pad + 3 * BOOTH_SIZES.gap + 16);
  });

  it("puts Booth's pad grid over the effects in a right column when the window has room for them beside the decks", () => {
    const api = inWindow(1920, 1080);
    applyDefaultLayout(api, "booth", 2);
    const pads = api.getPanel("pads")!.group;
    const effects = api.getPanel("effects")!.group;
    expect(pads.width).toBe(effects.width);
    expect(pads.height + effects.height).toBe(api.height);
    expect(api.getPanel("mixer")!.group.width).toBeGreaterThanOrEqual(panelMinimum("mixer", "booth", 2).width);
  });

  it("keeps Booth's decks and mixer whole in a 1440 × 900 window with four decks: the library is a tab beside the waveforms", () => {
    const api = inWindow(1440, 900);
    applyDefaultLayout(api, "booth", 4);
    const waveforms = api.getPanel("waveforms")!;
    expect(api.getPanel("library")!.group).toBe(waveforms.group);
    expect(waveforms.group.activePanel?.id).toBe("waveforms");
    expect(api.getPanel("pads")).toBeUndefined();
    expect(api.getPanel("mixer")!.group.width).toBeGreaterThanOrEqual(panelMinimum("mixer", "booth", 4).width);
  });

  it("puts every Studio tool in one tab group under the decks, the library in front", () => {
    const api = inWindow(1680, 1050);
    applyDefaultLayout(api, "studio", 2);
    const library = api.getPanel("library")!.group;
    expect(library.panels.map((panel) => panel.id)).toEqual(["library", "editor", "timeline", "pads", "effects", "stems", "history"]);
    expect(library.activePanel?.id).toBe("library");
    expect(library.width).toBe(api.width);
  });

  it("tabs deck C behind A and D behind B in a Studio window too narrow for four decks, and puts the library in front beside the waveforms when it is too short", () => {
    const api = inWindow(1024, 640);
    applyDefaultLayout(api, "studio", 4);
    expect(api.getPanel("deck-3")!.group).toBe(api.getPanel("deck-1")!.group);
    expect(api.getPanel("deck-4")!.group).toBe(api.getPanel("deck-2")!.group);
    expect(api.getPanel("deck-1")!.group.activePanel?.id).toBe("deck-1");
    expect(api.getPanel("deck-2")!.group.activePanel?.id).toBe("deck-2");
    const row = ["deck-1", "mixer", "deck-2"].reduce((sum, id) => sum + api.getPanel(id)!.group.width, 0);
    expect(row).toBeLessThanOrEqual(api.width);
    const top = api.getPanel("waveforms")!.group;
    expect(api.getPanel("library")!.group).toBe(top);
    expect(top.activePanel?.id).toBe("library");
    // Four lanes of 40 px detail over their overviews, and five library rows, in whichever tab is in front.
    expect(top.height).toBeGreaterThanOrEqual(Math.max(panelMinimum("waveforms", "studio", 4).height, panelMinimum("library", "studio", 4).height));
    expect(panelMinimum("waveforms", "studio", 4).height).toBeGreaterThanOrEqual(4 * (22 + 40));
  });

  it("stops a sash at a panel's minimum instead of squeezing its controls", () => {
    const api = dock(1672, 970);
    applyDefaultLayout(api, "studio", 2);
    const deck = api.getPanel("deck-1")!;
    deck.group.api.setSize({ width: 120 });
    expect(deck.group.width).toBeGreaterThanOrEqual(panelMinimum("deck-1", "studio", 2).width);
    const library = api.getPanel("library")!;
    library.group.api.setSize({ height: 40 });
    expect(library.group.height).toBeGreaterThanOrEqual(panelMinimum("library", "studio", 2).height);
  });

  it("brings today's minimums to a saved layout: none where it had none, and no fixed deck height where it had one", () => {
    const api = dock(1672, 970);
    applyDefaultLayout(api, "studio", 2);
    const saved = api.toJSON() as unknown as { panels: Record<string, Record<string, unknown>> };
    for (const [id, panel] of Object.entries(saved.panels)) {
      delete panel.minimumWidth;
      panel.minimumHeight = id.startsWith("deck-") ? 344 : undefined;
    }
    const again = dock(1672, 970);
    expect(restoreLayout(again, saved, "studio", 2)).toBe(true);
    expect(again.getPanel("deck-1")!.minimumWidth).toBe(panelMinimum("deck-1", "studio", 2).width);
    expect(again.getPanel("deck-1")!.minimumHeight).toBe(0);
    again.getPanel("deck-1")!.group.api.setSize({ width: 100 });
    expect(again.getPanel("deck-1")!.group.width).toBeGreaterThanOrEqual(panelMinimum("deck-1", "studio", 2).width);
  });
});
