import type { CommandShortcut, CommandSpec, ShortcutMod } from "../../bridge/control";
import type { KeyBinding } from "../../commands/keymap";
import { REGISTRY } from "../../commands/registry";

/** A key with its modifiers, as the registry's shortcuts name it: the physical `code`, the US label, and the modifiers. */
export interface KeyChord {
  readonly code: string;
  readonly key: string;
  readonly mods: readonly ShortcutMod[];
}

/** One row of the keyboard settings: a binding id, its command, the registry's key (if any) and the key in use (null: unbound). */
export interface BindingRow {
  readonly id: string;
  readonly spec: CommandSpec;
  /** The registry's shortcut (with its fixed params); absent for a key the user added. */
  readonly shortcut?: CommandShortcut;
  readonly chord: KeyChord | null;
  readonly changed: boolean;
}

export const ADDED = "#+";
export const defaultId = (spec: CommandSpec, index: number): string => `${spec.id}#${index}`;
export const addedId = (spec: CommandSpec): string => `${spec.id}${ADDED}`;

const MOD_ORDER: readonly ShortcutMod[] = ["primary", "shift", "alt"];
const sortMods = (mods: readonly ShortcutMod[]) => MOD_ORDER.filter((mod) => mods.includes(mod));
const chordOf = (shortcut: CommandShortcut): KeyChord => ({ code: shortcut.code, key: shortcut.key, mods: sortMods(shortcut.mods ?? []) });

/**
 * Commands a key can be added to: ones that do something (not queries), need no params (a key cannot name a deck or a track unless the
 * registry gives one) and are not long jobs.
 */
export const canAddKey = (spec: CommandSpec): boolean =>
  spec.effect === "write" && (spec.params.required ?? []).length === 0 && !spec.params.oneOf && !spec.params.anyOf && !spec.job;

/** Every binding row: the registry's default keys with the profile's overrides, then the keys the profile added. */
export function bindingRows(overrides: Readonly<Record<string, KeyChord | null>>): readonly BindingRow[] {
  const rows: BindingRow[] = [];
  for (const spec of REGISTRY.commands) {
    (spec.shortcuts ?? []).forEach((shortcut, index) => {
      const id = defaultId(spec, index);
      const override = overrides[id];
      rows.push({ id, spec, shortcut, chord: override === undefined ? chordOf(shortcut) : override, changed: override !== undefined });
    });
    const added = overrides[addedId(spec)];
    if (added) rows.push({ id: addedId(spec), spec, chord: added, changed: true });
  }
  return rows;
}

/** The bindings the keymap fires: what `bindKeymap` takes in place of the registry's defaults. */
export function effectiveBindings(overrides: Readonly<Record<string, KeyChord | null>>): readonly KeyBinding[] {
  return bindingRows(overrides).flatMap((row) => (row.chord
    ? [{ spec: row.spec, shortcut: { ...row.shortcut, code: row.chord.code, key: row.chord.key, ...(row.chord.mods.length > 0 ? { mods: row.chord.mods } : {}) } }]
    : []));
}

export const sameChord = (a: KeyChord, b: KeyChord): boolean =>
  a.code === b.code && a.mods.length === b.mods.length && a.mods.every((mod) => b.mods.includes(mod));

/** Rows already using `chord` in a workspace `spec` also runs in (two commands on one key in one workspace would both be ambiguous). */
export function conflictsWith(rows: readonly BindingRow[], id: string, spec: CommandSpec, chord: KeyChord): readonly BindingRow[] {
  return rows.filter((row) => row.id !== id && row.chord !== null && sameChord(row.chord, chord) && row.spec.workspaces.some((one) => spec.workspaces.includes(one)));
}

const MODIFIER_CODES = new Set(["ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight", "CapsLock", "Fn"]);

const NAMED: Readonly<Record<string, string>> = {
  ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓", Space: "Space", Enter: "Enter", NumpadEnter: "Enter", Backspace: "Backspace", Delete: "Delete",
  Home: "Home", End: "End", PageUp: "Page Up", PageDown: "Page Down", Insert: "Insert", Minus: "−", Equal: "+", Comma: ",", Period: ".", Slash: "/",
  Backslash: "\\", Semicolon: ";", Quote: "'", BracketLeft: "[", BracketRight: "]", Backquote: "`",
};

/** The US label of a physical key, as the registry prints it. */
export function codeLabel(code: string): string {
  if (NAMED[code]) return NAMED[code]!;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^Numpad\d$/.test(code)) return `Num ${code.slice(6)}`;
  return code;
}

export type CaptureResult =
  | { readonly kind: "chord"; readonly chord: KeyChord }
  | { readonly kind: "cancel" }
  | { readonly kind: "wait" }
  | { readonly kind: "refused"; readonly reason: string };

/**
 * What a key press means while a binding listens for its new key: Escape cancels, a lone modifier waits for the key, Tab is kept for
 * moving focus, anything else becomes the chord (the primary modifier is Cmd on macOS, Ctrl elsewhere).
 */
export function captureKey(event: Pick<KeyboardEvent, "code" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">, mac: boolean): CaptureResult {
  if (event.code === "Escape") return { kind: "cancel" };
  if (MODIFIER_CODES.has(event.code) || event.code === "") return { kind: "wait" };
  if (event.code === "Tab") return { kind: "refused", reason: "Tab moves focus between controls, so it cannot be a shortcut." };
  const mods: ShortcutMod[] = [];
  if (mac ? event.metaKey : event.ctrlKey) mods.push("primary");
  if (event.shiftKey) mods.push("shift");
  if (event.altKey) mods.push("alt");
  const prefix = mods.map((mod) => (mod === "primary" ? "Ctrl" : mod === "shift" ? "Shift" : "Alt"));
  return { kind: "chord", chord: { code: event.code, key: [...prefix, codeLabel(event.code)].join(" "), mods } };
}

/** A chord as shown: Cmd for the primary modifier on macOS. */
export const chordLabel = (chord: KeyChord, mac: boolean): string => (mac && chord.mods.includes("primary") ? chord.key.replace(/\bCtrl\b/, "Cmd") : chord.key);
