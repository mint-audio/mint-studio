import type { DockviewApi } from "dockview-react";

export type PanelId = "waveforms" | "deck-1" | "deck-2" | "mixer" | "stems" | "browser" | "arrangement" | "settings" | "plugins" | "theme";

export const PANELS: readonly { readonly id: PanelId; readonly title: string; readonly sheet?: true }[] = [
  { id: "waveforms", title: "Waveforms" },
  { id: "deck-1", title: "Deck A" },
  { id: "mixer", title: "Mixer" },
  { id: "deck-2", title: "Deck B" },
  { id: "browser", title: "Browser" },
  { id: "stems", title: "Stem rack" },
  { id: "arrangement", title: "Arrangement" },
  { id: "settings", title: "Settings", sheet: true },
  { id: "plugins", title: "Plugins", sheet: true },
  { id: "theme", title: "Theme", sheet: true },
];

export const panelTitle = (id: string): string => PANELS.find((panel) => panel.id === id)?.title ?? id;

/** Panel sizes of the default layout, in CSS pixels. */
const WAVEFORMS_HEIGHT = 216;
const DECKS_HEIGHT = 480;
const MIXER_WIDTH = 372;

/**
 * The performance layout: both decks' waveforms across the top, deck A | mixer | deck B under them, and the library with the stem rack
 * and arrangement as tabs along the bottom. Settings, plugins and theme open as floating sheets on demand.
 */
export function applyDefaultLayout(api: DockviewApi): void {
  api.clear();
  const add = (id: PanelId, position?: Parameters<DockviewApi["addPanel"]>[0]["position"]) =>
    api.addPanel({ id, component: id, title: panelTitle(id), ...(position ? { position } : {}) });
  add("waveforms");
  add("deck-1", { referencePanel: "waveforms", direction: "below" });
  add("mixer", { referencePanel: "deck-1", direction: "right" });
  add("deck-2", { referencePanel: "mixer", direction: "right" });
  add("browser", { direction: "below" });
  add("stems", { referencePanel: "browser", direction: "within" });
  add("arrangement", { referencePanel: "browser", direction: "within" });
  api.getPanel("browser")?.api.setActive();
  api.getPanel("waveforms")?.group.api.setSize({ height: WAVEFORMS_HEIGHT });
  api.getPanel("deck-1")?.group.api.setSize({ height: DECKS_HEIGHT });
  api.getPanel("mixer")?.group.api.setSize({ width: MIXER_WIDTH });
  const side = Math.max(320, (api.width - MIXER_WIDTH) / 2);
  api.getPanel("deck-1")?.group.api.setSize({ width: side });
}

/** Restores a saved layout; falls back to the default one when the saved one is unusable. Returns whether the saved layout was used. */
export function restoreLayout(api: DockviewApi, saved: unknown): boolean {
  if (saved !== null && typeof saved === "object") {
    try {
      api.fromJSON(saved as Parameters<DockviewApi["fromJSON"]>[0]);
      return true;
    } catch {
      /* fall through to the default layout */
    }
  }
  applyDefaultLayout(api);
  return false;
}

/** Brings a panel back if it was closed (sheets float over the desk), then focuses it. */
export function openPanel(api: DockviewApi, id: PanelId): void {
  const existing = api.getPanel(id);
  if (existing) {
    existing.api.setActive();
    return;
  }
  const sheet = PANELS.find((panel) => panel.id === id)?.sheet === true;
  const width = Math.min(620, Math.max(360, api.width - 80));
  const height = Math.min(720, Math.max(320, api.height - 60));
  if (sheet) {
    const open = PANELS.filter((panel) => panel.sheet && panel.id !== id).map((panel) => api.getPanel(panel.id)).find(Boolean);
    if (open) api.addPanel({ id, component: id, title: panelTitle(id), position: { referencePanel: open.id, direction: "within" } });
    else api.addPanel({ id, component: id, title: panelTitle(id), floating: { x: Math.max(20, api.width - width - 24), y: 16, width, height } });
    return;
  }
  api.addPanel({ id, component: id, title: panelTitle(id), ...(api.panels.length > 0 ? { position: { direction: "right" as const } } : {}) });
}
