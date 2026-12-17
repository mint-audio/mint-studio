import type { DeckId } from "../bridge/engine";
import type { Studio } from "../state/studio";

/**
 * The default keymap. Keys are physical (`KeyboardEvent.code`) so the same hands work on any layout; deck A sits under the left hand,
 * deck B under the right. None fires while a text field has focus or when a focused control already handled the key (DESIGN.md).
 */
export interface Shortcut {
  readonly code: string;
  /** What the key shows on a US keyboard, for the help sheet. */
  readonly key: string;
  readonly group: "Deck A" | "Deck B" | "Mixer" | "App";
  readonly label: string;
  readonly down: (studio: Studio, repeat: boolean) => void;
  readonly up?: (studio: Studio) => void;
}

const playing = (studio: Studio, deck: DeckId) => studio.state.get().decks[deck].transport.playing;
const control = (studio: Studio, path: string, fallback: number) => Number(studio.state.get().controls[path] ?? fallback);

function deckKeys(deck: DeckId, keys: { cue: [string, string]; play: [string, string]; sync: [string, string]; loop: [string, string]; back: [string, string]; forward: [string, string]; cues: readonly [string, string][] }): Shortcut[] {
  const group = deck === 1 ? "Deck A" : "Deck B";
  const list: Shortcut[] = [
    { code: keys.cue[0], key: keys.cue[1], group, label: "Cue (hold to preview)", down: (studio, repeat) => { if (!repeat) void studio.command({ cmd: "deck.cue", deck, action: "press" }); }, up: (studio) => void studio.command({ cmd: "deck.cue", deck, action: "release" }) },
    { code: keys.play[0], key: keys.play[1], group, label: "Play / pause", down: (studio, repeat) => { if (!repeat) void studio.command({ cmd: playing(studio, deck) ? "deck.pause" : "deck.play", deck }); } },
    { code: keys.sync[0], key: keys.sync[1], group, label: "Sync on / off", down: (studio, repeat) => { if (!repeat) void studio.command({ cmd: "deck.sync", deck, mode: studio.state.get().decks[deck].transport.sync === "off" ? "phase" : "off" }); } },
    {
      code: keys.loop[0], key: keys.loop[1], group, label: "4-beat loop on / off",
      down: (studio, repeat) => {
        if (repeat) return;
        const loop = studio.state.get().decks[deck].transport.loop;
        void studio.command(loop?.active ? { cmd: "deck.loop.clear", deck } : { cmd: "deck.loop.set", deck, beats: 4, enable: true });
      },
    },
    { code: keys.back[0], key: keys.back[1], group, label: "Jump back 4 beats", down: (studio) => void studio.command({ cmd: "deck.seek", deck, to: { beat: -4 }, relative: true }) },
    { code: keys.forward[0], key: keys.forward[1], group, label: "Jump forward 4 beats", down: (studio) => void studio.command({ cmd: "deck.seek", deck, to: { beat: 4 }, relative: true }) },
  ];
  keys.cues.forEach(([code, key], at) => {
    const index = at + 1;
    const lit = (studio: Studio) => studio.state.get().controls[`deck.${deck}.hotcue.${index}.active`] === true;
    list.push({
      code, key, group, label: `Hot cue ${index} (sets it when empty)`,
      down: (studio, repeat) => {
        if (repeat) return;
        if (lit(studio)) void studio.command({ cmd: "deck.hotcue.trigger", deck, index, action: "press" });
        else void studio.setHotcue(deck, index);
      },
      up: (studio) => { if (lit(studio)) void studio.command({ cmd: "deck.hotcue.trigger", deck, index, action: "release" }); },
    });
  });
  return list;
}

const nudge = (studio: Studio, by: number) => void studio.command({ cmd: "mixer.crossfader", value: Math.max(-1, Math.min(1, Math.round((control(studio, "mixer.crossfader", 0) + by) * 100) / 100)) });

export const SHORTCUTS: readonly Shortcut[] = [
  ...deckKeys(1, {
    cue: ["KeyZ", "Z"], play: ["KeyX", "X"], sync: ["KeyC", "C"], loop: ["KeyV", "V"], back: ["KeyA", "A"], forward: ["KeyS", "S"],
    cues: [["Digit1", "1"], ["Digit2", "2"], ["Digit3", "3"], ["Digit4", "4"]],
  }),
  ...deckKeys(2, {
    cue: ["KeyM", "M"], play: ["Comma", ","], sync: ["Period", "."], loop: ["Slash", "/"], back: ["KeyK", "K"], forward: ["KeyL", "L"],
    cues: [["Digit7", "7"], ["Digit8", "8"], ["Digit9", "9"], ["Digit0", "0"]],
  }),
  { code: "KeyQ", key: "Q", group: "Mixer", label: "Crossfader toward A", down: (studio) => nudge(studio, -0.1) },
  { code: "KeyW", key: "W", group: "Mixer", label: "Crossfader to center", down: (studio) => void studio.command({ cmd: "mixer.crossfader", value: 0 }) },
  { code: "KeyE", key: "E", group: "Mixer", label: "Crossfader toward B", down: (studio) => nudge(studio, 0.1) },
];

/** Keys that are not deck actions; listed in the help sheet only. Handled where they live. */
export const APP_KEYS: readonly { readonly key: string; readonly label: string }[] = [
  { key: "?", label: "This sheet" },
  { key: "Ctrl F", label: "Search the browser" },
  { key: "Enter", label: "Load the selected song onto a free deck" },
  { key: "Shift ← / →", label: "Load the selected song onto deck A / B" },
  { key: "F6 / Shift F6", label: "Next / previous panel" },
  { key: "Ctrl Shift W", label: "Close the focused panel" },
  { key: "Esc", label: "Close a sheet or menu" },
];

/** Whether a key event belongs to the page (not to a text field or a control that used it). */
export function isFree(event: KeyboardEvent): boolean {
  if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return false;
  const target = event.target as HTMLElement | null;
  if (!target) return true;
  if (target.isContentEditable) return false;
  const tag = target.tagName;
  return !(tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT");
}

/** Wires the keymap to `window`; returns the cleanup. */
export function bindShortcuts(studio: Studio, target: Window = window): () => void {
  const byCode = new Map(SHORTCUTS.map((one) => [one.code, one]));
  const held = new Set<string>();
  const onDown = (event: KeyboardEvent) => {
    if (!isFree(event) || event.shiftKey) return;
    const shortcut = byCode.get(event.code);
    if (!shortcut || studio.state.get().connection !== "connected") return;
    event.preventDefault();
    held.add(event.code);
    shortcut.down(studio, event.repeat);
  };
  const onUp = (event: KeyboardEvent) => {
    if (!held.delete(event.code)) return;
    byCode.get(event.code)?.up?.(studio);
  };
  target.addEventListener("keydown", onDown);
  target.addEventListener("keyup", onUp);
  return () => {
    target.removeEventListener("keydown", onDown);
    target.removeEventListener("keyup", onUp);
  };
}
