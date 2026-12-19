import type { CommandShortcut, CommandSpec, ControlResponse, ShortcutMod, Workspace } from "../bridge/control";
import type { Studio } from "../state/studio";
import type { Commands } from "./executor";
import { allowedIn, commandSpec, REGISTRY } from "./registry";

export interface KeyBinding {
  readonly spec: CommandSpec;
  readonly shortcut: CommandShortcut;
}

/** Every default key in the registry, in registry order. */
export const KEY_BINDINGS: readonly KeyBinding[] = REGISTRY.commands.flatMap((spec) => (spec.shortcuts ?? []).map((shortcut) => ({ spec, shortcut })));

/** Keys that keep firing while held (auto-repeat); every other key fires once per press. */
const REPEATS = new Set(["deck.beat_jump", "mixer.crossfader.nudge", "clock.nudge", "view.browse.up", "view.browse.down", "view.waveform.zoom"]);

/**
 * How often a held bend sends one tick (`deck.bend` `delta` ±1: 1 ms of track time per tick), so a hold bends the deck by 5 %. The key
 * and the on-screen bend button share it.
 */
export const BEND_EVERY_MS = 20;

/**
 * Keys that run their command at a steady rate from keydown to keyup, as the on-screen hold buttons do, instead of at the system's key
 * repeat (a delay, then a rate the person set): a held bend key nudges the deck like the held button.
 */
const TICKS: Readonly<Record<string, number>> = { "deck.bend": BEND_EVERY_MS };

/** Keys a focused control uses itself (a button's Enter and Space, a slider's arrows): never taken from it. */
const CONTROL_KEYS = new Set(["Enter", "NumpadEnter", "Space", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]);

export const isMac = (): boolean => typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

const pressed = (event: KeyboardEvent, mac: boolean): ReadonlySet<ShortcutMod> => {
  const mods = new Set<ShortcutMod>();
  if (mac ? event.metaKey : event.ctrlKey) mods.add("primary");
  if (event.shiftKey) mods.add("shift");
  if (event.altKey) mods.add("alt");
  return mods;
};

const sameMods = (a: ReadonlySet<ShortcutMod>, b: readonly ShortcutMod[] | undefined) =>
  a.size === (b?.length ?? 0) && (b ?? []).every((mod) => a.has(mod));

function typingIn(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT";
}

function onControl(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement) || target === document.body) return false;
  return target.matches("button, a[href], summary, [role=button], [role=slider], [role=option], [role=tab], [role=menuitem], [role=radio], [role=checkbox], [role=switch], [role=gridcell], [role=row], [role=treeitem], [tabindex]:not([data-panel-body])");
}

/**
 * The binding a key event fires in a workspace, if any, among `bindings` (the profile's keys; the registry's defaults when absent). Text
 * fields keep their keys (only primary-modifier and F keys reach the app).
 */
export function bindingFor(event: KeyboardEvent, workspace: Workspace, mac = isMac(), bindings: readonly KeyBinding[] = KEY_BINDINGS): KeyBinding | null {
  if (event.defaultPrevented) return null;
  const mods = pressed(event, mac);
  if (typingIn(event.target) && !mods.has("primary") && !/^F\d+$/.test(event.code)) return null;
  if (CONTROL_KEYS.has(event.code) && onControl(event.target)) return null;
  return bindings.find(({ spec, shortcut }) => shortcut.code === event.code && sameMods(mods, shortcut.mods) && allowedIn(spec, workspace)) ?? null;
}

export interface KeymapOptions {
  readonly commands: Commands;
  readonly studio: Studio;
  readonly workspace: () => Workspace;
  /** The keys in use (the profile's, from Settings: Keyboard); the registry's defaults when absent. */
  readonly bindings?: readonly KeyBinding[];
  readonly target?: Window;
  /** The hint bar's voice, for what undo and redo did. */
  readonly say?: (text: string) => void;
  /** The decks on screen: keys for decks C and D are idle while two are shown. All four when absent. */
  readonly decks?: () => 2 | 4;
}

/** What an answered `app.undo` or `app.redo` did, for the hint bar: "Undone: Shift grid. Ctrl+Shift+Z redoes it", "Redone: Shift grid". */
export function historyHint(command: "app.undo" | "app.redo", response: ControlResponse): string | null {
  if (!response.ok) return null;
  const result = response.result as { readonly undone?: readonly string[]; readonly redone?: readonly string[] } | null;
  const ids = (command === "app.undo" ? result?.undone : result?.redone) ?? [];
  const what = ids.map((id) => commandSpec(id)?.label ?? id).join(", ");
  if (command === "app.redo") return what ? `Redone: ${what}` : "Redone";
  return what ? `Undone: ${what}. Ctrl+Shift+Z redoes it` : "Undone";
}

/**
 * Wires the registry's default keys to `window` (DESIGN.md, Keyboard): physical keys, momentary commands pressed and released with the
 * key, engine keys idle while the engine is away. A refusal shows in the notice line naming who refused. Returns the cleanup.
 */
export function bindKeymap({ commands, studio, workspace, bindings = KEY_BINDINGS, target = window, say, decks = () => 4 }: KeymapOptions): () => void {
  const held = new Map<string, { binding: KeyBinding; params: Readonly<Record<string, unknown>> }>();
  const ticking = new Map<string, ReturnType<typeof setInterval>>();
  const stopTicking = (code: string) => {
    const timer = ticking.get(code);
    if (timer === undefined) return;
    clearInterval(timer);
    ticking.delete(code);
  };
  const report = (spec: CommandSpec, response: ControlResponse) => {
    if (spec.id === "app.undo" || spec.id === "app.redo") {
      const words = historyHint(spec.id, response);
      if (words) say?.(words);
    }
    // A UI command that did nothing says why in its answer's `hint` (a zoom already at its end).
    const hint = response.ok ? (response.result as { readonly hint?: unknown } | null)?.hint : undefined;
    if (typeof hint === "string") say?.(hint);
    if (response.ok || response.error.domain === "engine") return;
    studio.fail(spec.label, response.error.message);
  };
  const onDown = (event: KeyboardEvent) => {
    const binding = bindingFor(event, workspace(), isMac(), bindings);
    if (!binding) return;
    const { spec, shortcut } = binding;
    if (!commands.available(spec) || (spec.scope === "engine" && studio.state.get().connection !== "connected")) return;
    const params = commands.bind(shortcut.params ?? {});
    if (!params) return;
    if (typeof params.deck === "number" && params.deck > decks()) return;
    event.preventDefault();
    const every = TICKS[spec.id];
    if (every !== undefined) {
      // The key's own repeats are ignored: the timer runs from the first keydown until the keyup.
      if (event.repeat || ticking.has(event.code)) return;
      const tick = () => void commands.run(spec.id, params).then((response) => {
        if (response.ok) return;
        stopTicking(event.code);
        report(spec, response);
      });
      tick();
      ticking.set(event.code, setInterval(tick, every));
      return;
    }
    if (event.repeat && !REPEATS.has(spec.id)) return;
    if (spec.momentary) {
      held.set(event.code, { binding, params });
      void commands.run(spec.id, { ...params, action: "press" }).then((response) => report(spec, response));
    } else {
      void commands.run(spec.id, params).then((response) => report(spec, response));
    }
  };
  const onUp = (event: KeyboardEvent) => {
    stopTicking(event.code);
    const down = held.get(event.code);
    if (!down) return;
    held.delete(event.code);
    void commands.run(down.binding.spec.id, { ...down.params, action: "release" });
  };
  // A key released while the window is in the background never sends its keyup: let go of every held key.
  const onBlur = () => {
    for (const code of [...ticking.keys()]) stopTicking(code);
    for (const [code, down] of held) {
      held.delete(code);
      void commands.run(down.binding.spec.id, { ...down.params, action: "release" });
    }
  };
  target.addEventListener("keydown", onDown);
  target.addEventListener("keyup", onUp);
  target.addEventListener("blur", onBlur);
  return () => {
    for (const code of [...ticking.keys()]) stopTicking(code);
    target.removeEventListener("keydown", onDown);
    target.removeEventListener("keyup", onUp);
    target.removeEventListener("blur", onBlur);
  };
}

const DECK_LETTERS = ["A", "B", "C", "D"] as const;

/** What one binding does, for the help sheet and tooltips: the label with its fixed params (`Beat jump · Deck A · −4 beats`). */
export function bindingLabel({ spec, shortcut }: KeyBinding): string {
  const parts: string[] = [spec.label];
  const params = shortcut.params ?? {};
  if (typeof params.deck === "number") parts.push(`Deck ${DECK_LETTERS[params.deck - 1] ?? params.deck}`);
  if (typeof params.index === "number") parts.push(`${params.index}`);
  if (typeof params.beats === "number") parts.push(`${params.beats > 0 && (spec.id === "deck.beat_jump" || spec.id === "clock.nudge") ? "+" : ""}${String(params.beats).replace("-", "−")} beats`);
  if (typeof params.delta === "number") parts.push(params.delta < 0 ? "slower" : "faster");
  if (typeof params.by === "number") parts.push(params.by < 0 ? "toward A" : "toward B");
  if (typeof params.rating === "number") parts.push(params.rating === 0 ? "clear" : `${params.rating} ★`);
  return parts.join(" · ");
}
