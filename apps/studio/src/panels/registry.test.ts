import { describe, expect, it } from "vitest";
import { collectPanels, PANELS, panelFits } from "./registry";
import type { PanelDescriptor } from "./types";

const stub = (id: string, extra: Partial<PanelDescriptor> = {}): PanelDescriptor =>
  ({ id, title: id, component: () => null, workspaces: ["studio", "booth"], ...extra });

describe("panel registry", () => {
  it("finds every panel folder's descriptor", () => {
    const ids = PANELS.map((panel) => panel.id);
    for (const id of ["waveforms", "deck-1", "deck-2", "deck-3", "deck-4", "mixer", "library", "stems", "timeline", "settings", "plugins", "theme"]) {
      expect(ids).toContain(id);
    }
  });

  it("orders by region then order, sheets last, and refuses a duplicate id", () => {
    const panels = collectPanels({
      "./b/index.ts": { panel: stub("sheet", { sheet: true }) },
      "./a/index.ts": { panels: [stub("side", { placement: { studio: { region: "side", order: 1 } } }), stub("deck", { placement: { studio: { region: "decks", order: 2 } } })] },
    });
    expect(panels.map((panel) => panel.id)).toEqual(["deck", "side", "sheet"]);
    expect(() => collectPanels({ "./a/index.ts": { panel: stub("x") }, "./b/index.ts": { panel: stub("x") } })).toThrow(/Two panels/);
  });

  it("shows decks C and D only with four decks, and the stem rack only in Studio", () => {
    const deck3 = PANELS.find((panel) => panel.id === "deck-3")!;
    expect(panelFits(deck3, "studio", 2)).toBe(false);
    expect(panelFits(deck3, "booth", 4)).toBe(true);
    const stems = PANELS.find((panel) => panel.id === "stems")!;
    expect(panelFits(stems, "booth", 2)).toBe(false);
  });
});
