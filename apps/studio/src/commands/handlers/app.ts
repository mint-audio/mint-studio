import type { Workspace } from "../../bridge/control";
import type { DeckId } from "../../bridge/engine";
import type { Uid } from "../../bridge/library";
import { REGISTRY } from "../registry";
import type { CommandContext, Handler } from "../types";

/** View commands go to whatever is on screen (the workspace or a panel); registry queries answer from the shipped registry. */
export const APP_HANDLERS: Readonly<Record<string, Handler>> = {
  "view.workspace": (p: { readonly workspace: Workspace }, c: CommandContext) => c.app("workspace", { workspace: p.workspace }),
  "view.workspace.toggle": (_p: object, c: CommandContext) => c.app("workspace", {}),
  "view.search": (_p: object, c: CommandContext) => c.app("focus_search"),
  "view.browse.up": (_p: object, c: CommandContext) => c.app("browse", { move: "up" }),
  "view.browse.down": (_p: object, c: CommandContext) => c.app("browse", { move: "down" }),
  "view.browse.scroll": (p: { readonly rows: number }, c: CommandContext) => c.app("browse", { rows: p.rows }),
  "view.browse.enter": (_p: object, c: CommandContext) => c.app("browse", { move: "enter" }),
  "view.browse.back": (_p: object, c: CommandContext) => c.app("browse", { move: "back" }),
  "view.help": (_p: object, c: CommandContext) => c.app("help_sheet"),
  "view.palette": (_p: object, c: CommandContext) => c.app("palette"),
  "view.panel.next": (_p: object, c: CommandContext) => c.app("panel_focus", { backwards: false }),
  "view.panel.previous": (_p: object, c: CommandContext) => c.app("panel_focus", { backwards: true }),
  "view.panel.open": (p: { readonly panel: string }, c: CommandContext) => c.app("panel_open", p),
  "view.panel.close": (_p: object, c: CommandContext) => c.app("panel_close"),
  "view.decks": (p: { readonly count: 2 | 4 }, c: CommandContext) => c.app("deck_layout", p),
  "view.booth.lock": (p: { readonly locked?: boolean }, c: CommandContext) => c.app("booth_lock", p),
  "view.dim": (p: { readonly level: 100 | 70 | 45 }, c: CommandContext) => c.app("dim", p),
  "view.deck.focus": (p: { readonly deck: DeckId }, c: CommandContext) => {
    c.view.update((view) => ({ ...view, focusDeck: p.deck }));
    return c.app("deck_focus", p);
  },
  "view.waveform.zoom": (p: { readonly deck?: DeckId; readonly beats: number }, c: CommandContext) => {
    c.view.update((view) => ({
      ...view,
      zoomBeats: p.deck === undefined ? { 1: p.beats, 2: p.beats, 3: p.beats, 4: p.beats } : { ...view.zoomBeats, [p.deck]: p.beats },
    }));
  },
  "view.editor": (p: { readonly track: Uid; readonly edit?: Uid | null }, c: CommandContext) => c.app("editor_open", p),
  "view.library.reveal": (p: { readonly track: Uid }, c: CommandContext) => c.app("library_reveal", p),
  "view.settings": (_p: object, c: CommandContext) => c.app("settings"),
  "view.theme": (p: { readonly theme: string }, c: CommandContext) => c.app("theme", p),
  "view.fullscreen": (_p: object, c: CommandContext) => c.app("fullscreen"),
  "app.quit": (_p: object, c: CommandContext) => c.app("quit"),

  /** A registry document narrowed to a namespace or a text match. */
  "app.commands": (p: { readonly namespace?: string; readonly text?: string }) => {
    const text = p.text?.toLowerCase();
    return {
      schema_version: 1, revision: REGISTRY.revision,
      commands: REGISTRY.commands.filter((spec) =>
        (!p.namespace || spec.id.split(".")[0] === p.namespace) && (!text || spec.id.includes(text) || spec.label.toLowerCase().includes(text))),
    };
  },
  "app.describe": (p: { readonly id: string }) => REGISTRY.commands.find((spec) => spec.id === p.id) ?? null,
};
