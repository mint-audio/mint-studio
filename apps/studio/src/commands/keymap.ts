import type { CommandShortcut, CommandSpec, ControlResponse, ShortcutMod, Workspace } from "../bridge/control";
import type { Studio } from "../state/studio";
import type { Commands } from "./executor";
import { allowedIn, REGISTRY } from "./registry";

export interface KeyBinding {
  readonly spec: CommandSpec;
  readonly shortcut: CommandShortcut;
}

/** Every default key in the registry, in registry order. */
export const KEY_BINDINGS: readonly KeyBinding[] = REGISTRY.commands.flatMap((spec) => (spec.shortcuts ?? []).map((shortcut) => ({ spec, shortcut })));

/** Keys that keep firing while held (auto-repeat); every other key fires once per press. */
const REPEATS = new Set(["deck.beat_jump", "deck.bend", "mixer.crossfader.nudge", "clock.nudge", "view.browse.up", "view.browse.down", "view.waveform.zoom"]);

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
}

/**
 * Wires the registry's default keys to `window` (DESIGN.md, Keyboard): physical keys, momentary commands pressed and released with the
 * key, engine keys idle while the engine is away. A refusal shows in the notice line naming who refused. Returns the cleanup.
 */
export function bindKeymap({ commands, studio, workspace, bindings = KEY_BINDINGS, target = window }: KeymapOptions): () => void {
  const held = new Map<string, { binding: KeyBinding; params: Readonly<Record<string, unknown>> }>();
  const report = (spec: CommandSpec, response: ControlResponse) => {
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
    event.preventDefault();
    if (event.repeat && !REPEATS.has(spec.id)) return;
    if (spec.momentary) {
      held.set(event.code, { binding, params });
      void commands.run(spec.id, { ...params, action: "press" }).then((response) => report(spec, response));
    } else {
      void commands.run(spec.id, params).then((response) => report(spec, response));
    }
  };
  const onUp = (event: KeyboardEvent) => {
    const down = held.get(event.code);
    if (!down) return;
    held.delete(event.code);
    void commands.run(down.binding.spec.id, { ...down.params, action: "release" });
  };
  // A key released while the window is in the background never sends its keyup: let go of every held key.
  const onBlur = () => {
    for (const [code, down] of held) {
      held.delete(code);
      void commands.run(down.binding.spec.id, { ...down.params, action: "release" });
    }
  };
  target.addEventListener("keydown", onDown);
  target.addEventListener("keyup", onUp);
  target.addEventListener("blur", onBlur);
  return () => {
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
