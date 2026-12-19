import type { Workspace } from "../../bridge/control";
import { ALL_DECKS, type DeckId } from "../../bridge/engine";
import type { Uid } from "../../bridge/library";
import { boothStep, zoomBy } from "../../components/laneModel";
import { DECK_LETTER } from "../../components/format";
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
  /**
   * `beats` sets the zoom; `step` moves each deck (or `deck`) one step from its own zoom: Studio by √2, Booth to the next of its bar
   * steps. A deck already at the end stays, and the answer's `hint` says so for the hint bar.
   */
  "view.waveform.zoom": (p: { readonly deck?: DeckId; readonly beats?: number; readonly step?: "in" | "out" }, c: CommandContext) => {
    const decks = p.deck === undefined ? ALL_DECKS : [p.deck];
    const booth = c.workspace() === "booth";
    const next = (beats: number): number | null => {
      if (p.step === undefined) return p.beats!;
      const moved = booth ? boothStep(beats, p.step === "in" ? -1 : 1) : zoomBy(beats, p.step === "in" ? Math.SQRT1_2 : Math.SQRT2);
      return moved === null || moved === beats ? null : moved;
    };
    const stuck: DeckId[] = [];
    c.view.update((view) => {
      const zoomBeats = { ...view.zoomBeats };
      for (const deck of decks) {
        const beats = next(zoomBeats[deck]);
        if (beats === null) stuck.push(deck);
        else zoomBeats[deck] = beats;
      }
      return { ...view, zoomBeats };
    });
    if (stuck.length === 0) return null;
    const which = p.deck === undefined && stuck.length === decks.length ? "The waveforms are" : `Deck ${stuck.map((deck) => DECK_LETTER[deck]).join(", ")} is`;
    return { hint: `${which} zoomed ${p.step} as far as ${stuck.length > 1 || p.deck === undefined ? "they go" : "it goes"}` };
  },
  "view.editor": (p: { readonly track: Uid; readonly edit?: Uid | null }, c: CommandContext) => c.app("editor_open", p),
  "view.library.reveal": (p: { readonly track: Uid }, c: CommandContext) => c.app("library_reveal", p),
  "view.settings": (_p: object, c: CommandContext) => c.app("settings"),
  "view.theme": (p: { readonly theme: string }, c: CommandContext) => c.app("theme", p),
  "view.fullscreen": (_p: object, c: CommandContext) => c.app("fullscreen"),
  // The window goes once the answer is out, so a remote client hears that its quit was taken.
  "app.quit": (_p: object, c: CommandContext) => c.afterAnswer("quit"),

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
