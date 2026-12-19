import { BOOTH_SIZES } from "@mint-studio/theme";
import { render } from "@testing-library/react";
import { DockviewReact, type DockviewApi } from "dockview-react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { PANELS } from "../panels/registry";
import { applyDefaultLayout, MINIMUM_WINDOW, openPanel, panelMinimum, restoreLayout } from "./layout";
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

/** The waveforms and the library's tab group side by side over the decks, both shown and at their minimums, across the dock. */
function expectSideBySide(api: DockviewApi, workspace: "studio", decks: 2 | 4) {
  const waves = api.getPanel("waveforms")!.group;
  const library = api.getPanel("library")!.group;
  expect(library).not.toBe(waves);
  expect(waves.activePanel?.id).toBe("waveforms");
  expect(library.activePanel?.id).toBe("library");
  expect(waves.height).toBe(library.height);
  expect(waves.width + library.width).toBe(api.width);
  for (const [id, group] of [["waveforms", waves], ["library", library]] as const) {
    expect(group.width).toBeGreaterThanOrEqual(panelMinimum(id, workspace, decks).width);
    expect(group.height).toBeGreaterThanOrEqual(panelMinimum(id, workspace, decks).height);
  }
  expect(waves.height + api.getPanel("deck-1")!.group.height).toBe(api.height);
}

/** Each group's panels, active one, and outer size, to compare a layout before and after. */
const shape = (api: DockviewApi) => api.groups.map((group) => `${group.panels.map((panel) => panel.id).join("+")} ${group.activePanel?.id} ${group.width}×${group.height}`).sort();

describe("default layouts", () => {
  const cases = LAYOUT_KEYS.flatMap((key) => WINDOWS.map(([width, height]) => [key, width, height] as const));

  // The stated minimum window (DESIGN.md, Layouts): every Studio default fits it; Booth's own minimums are larger and its dock scrolls below them.
  const minimum = LAYOUT_KEYS.filter((key) => key.startsWith("studio")).map((key) => [key, MINIMUM_WINDOW.width, MINIMUM_WINDOW.height] as const);

  it.each([...cases, ...minimum])("%s in a %i × %i window keeps every panel at its minimum and every deck at its layout's height, inside the dock", (key, width, height) => {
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
    const shown = (panels: readonly { readonly group: { readonly activePanel?: { readonly id: string } | undefined } ; readonly id: string }[]) => panels.filter((panel) => panel.group.activePanel?.id === panel.id);
    const row = [...shown(deckIds(api)), api.getPanel("mixer")!].reduce((sum, panel) => sum + (panel as unknown as { group: { width: number } }).group.width, 0);
    expect(row).toBeLessThanOrEqual(api.width);
    // Down the decks' column: the waveforms group (or the tabs beside it) and the decks row, at the height the deck needs, fit the dock.
    const deck = api.getPanel("deck-1")!;
    const top = api.getPanel("waveforms")!.group;
    const deckNeeds = (workspace === "booth" ? boothDeckHeight(deck.group.width) : studioDeckHeight(deck.group.width)) + 6 + tabBar;
    expect.soft(top.height + Math.max(deck.group.height, deckNeeds), "waveforms and decks").toBeLessThanOrEqual(api.height);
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

  it("gives Booth's waveforms the room before the pad grid when a right column would squeeze two decks to their tallest layout", () => {
    const api = inWindow(1680, 1050);
    applyDefaultLayout(api, "booth", 2);
    expect(api.getPanel("pads")).toBeUndefined();
    expect(api.getPanel("deck-1")!.group.width).toBeGreaterThanOrEqual(486);
    expect(api.getPanel("waveforms")!.group.height).toBeGreaterThanOrEqual(2 * 120);
    expect(api.getPanel("library")!.group.height).toBeGreaterThanOrEqual(panelMinimum("library", "booth", 2).height);
    expect(api.getPanel("effects")).toBeDefined();
  });

  it.each([[2, 1440, 900, 100], [2, 1680, 1050, 120], [4, 1920, 1080, 80]] as const)("gives Booth's %i lanes about their beat-matching height at %i × %i before the library grows", (decks, width, height, lane) => {
    const api = inWindow(width, height);
    applyDefaultLayout(api, "booth", decks);
    const waves = api.getPanel("waveforms")!.group;
    expect(waves.activePanel?.id).toBe("waveforms");
    expect(api.getPanel("library")!.group).not.toBe(waves);
    expect(waves.height - 6).toBeGreaterThanOrEqual(decks * lane);
    expect(api.getPanel("library")!.group.height).toBeGreaterThanOrEqual(panelMinimum("library", "booth", decks).height);
  });

  it("puts Booth's library as a tab beside the waveforms where four lanes of 80 px and its three rows do not fit one over the other", () => {
    const api = inWindow(1680, 1050);
    applyDefaultLayout(api, "booth", 4);
    const waves = api.getPanel("waveforms")!.group;
    expect(api.getPanel("library")!.group).toBe(waves);
    expect(waves.activePanel?.id).toBe("waveforms");
    expect(waves.height - 6 - 44).toBeGreaterThanOrEqual(4 * 80);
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

  it("tabs deck C behind A and D behind B in a Studio window too narrow for four decks, and puts the library beside the waveforms when it is too short for one over the other", () => {
    const api = inWindow(MINIMUM_WINDOW.width, MINIMUM_WINDOW.height);
    applyDefaultLayout(api, "studio", 4);
    expect(api.getPanel("deck-3")!.group).toBe(api.getPanel("deck-1")!.group);
    expect(api.getPanel("deck-4")!.group).toBe(api.getPanel("deck-2")!.group);
    expect(api.getPanel("deck-1")!.group.activePanel?.id).toBe("deck-1");
    expect(api.getPanel("deck-2")!.group.activePanel?.id).toBe("deck-2");
    const row = ["deck-1", "mixer", "deck-2"].reduce((sum, id) => sum + api.getPanel(id)!.group.width, 0);
    expect(row).toBeLessThanOrEqual(api.width);
    expectSideBySide(api, "studio", 4);
    expect(panelMinimum("waveforms", "studio", 4).height).toBeGreaterThanOrEqual(4 * (22 + 40));
  });

  it.each([[1440, 900, 4], [MINIMUM_WINDOW.width, MINIMUM_WINDOW.height, 2]] as const)("keeps every Studio lane on screen in a %i × %i window with %i decks: the library sits beside the waveforms, not in front of them", (width, height, decks) => {
    const api = inWindow(width, height);
    applyDefaultLayout(api, "studio", decks);
    expectSideBySide(api, "studio", decks);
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

describe("reopening a closed panel", () => {
  it.each([["studio", 2, 1680, 1050], ["studio", 2, 1440, 900], ["studio", 4, 1440, 900], ["booth", 2, 1440, 900], ["booth", 2, 1920, 1080], ["booth", 4, 1920, 1080]] as const)(
    "puts the waveforms back in their default slot in %s with %i decks at %i × %i",
    (workspace, decks, width, height) => {
      const api = inWindow(width, height);
      applyDefaultLayout(api, workspace, decks);
      const before = shape(api);
      api.getPanel("waveforms")!.api.close();
      expect(openPanel(api, "waveforms", workspace, decks)).toBe(true);
      expect(shape(api)).toEqual(before);
    },
  );

  it.each([["studio", 2, 1680, 1050], ["booth", 2, 1680, 1050]] as const)("puts the library back in its default slot in %s with %i decks at %i × %i", (workspace, decks, width, height) => {
    const api = inWindow(width, height);
    applyDefaultLayout(api, workspace, decks);
    const before = shape(api);
    api.getPanel("library")!.api.close();
    openPanel(api, "library", workspace, decks);
    // Studio's library comes back as a tab of its tools (at the end of their tabs); Booth's beside the effects, at its default width.
    const sorted = (all: readonly string[]) => all.map((line) => line.replace(/^(\S+)/, (panels) => panels.split("+").sort().join("+"))).sort();
    expect(sorted(shape(api))).toEqual(sorted(before));
  });

  it("puts Booth's library back as a tab of the effects where a right column leaves no place under the decks the dock can reach", () => {
    const api = inWindow(1920, 1080);
    applyDefaultLayout(api, "booth", 2);
    const column = api.getPanel("effects")!.group.width;
    api.getPanel("library")!.api.close();
    openPanel(api, "library", "booth", 2);
    const library = api.getPanel("library")!.group;
    expect(library).toBe(api.getPanel("effects")!.group);
    expect(library.width).toBe(column);
    expect(library.height).toBeGreaterThanOrEqual(panelMinimum("library", "booth", 2).height);
    expect(api.getPanel("deck-1")!.group.height).toBe(414);
  });

  it("puts Booth's pad grid back over the effects in the right column", () => {
    const api = inWindow(1920, 1080);
    applyDefaultLayout(api, "booth", 2);
    const before = shape(api);
    api.getPanel("pads")!.api.close();
    openPanel(api, "pads", "booth", 2);
    expect(shape(api)).toEqual(before);
  });

  it("adds Booth's pad grid as a tab beside the effects where the default leaves it out, never as a column that squeezes lanes and library", () => {
    const api = inWindow(1680, 1050);
    applyDefaultLayout(api, "booth", 2);
    expect(api.getPanel("pads")).toBeUndefined();
    const width = api.minimumWidth;
    openPanel(api, "pads", "booth", 2);
    const pads = api.getPanel("pads")!;
    expect(pads.group).toBe(api.getPanel("effects")!.group);
    expect(pads.group.activePanel?.id).toBe("pads");
    expect(api.minimumWidth).toBe(width);
    for (const id of ["waveforms", "library", "pads"]) {
      expect(api.getPanel(id)!.group.width, id).toBeGreaterThanOrEqual(panelMinimum(id, "booth", 2).width);
      expect(api.getPanel(id)!.group.height, id).toBeGreaterThanOrEqual(panelMinimum(id, "booth", 2).height);
    }
  });

  it("brings a deck back beside its neighbours in the row", () => {
    const api = inWindow(1680, 1050);
    applyDefaultLayout(api, "studio", 2);
    const before = shape(api);
    api.getPanel("deck-2")!.api.close();
    openPanel(api, "deck-2", "studio", 2);
    expect(api.getPanel("deck-2")!.group.height).toBe(api.getPanel("mixer")!.group.height);
    expect(shape(api).length).toBe(before.length);
  });
});

describe("the window", () => {
  it("cannot be made smaller than the minimum window every Studio default layout fits", () => {
    const config = JSON.parse(readFileSync(resolve(__dirname, "../../src-tauri/tauri.conf.json"), "utf8")) as { app: { windows: { minWidth: number; minHeight: number }[] } };
    expect(config.app.windows[0]).toMatchObject({ minWidth: MINIMUM_WINDOW.width, minHeight: MINIMUM_WINDOW.height });
  });
});
