import { bindingLabel, type KeyBinding } from "../commands/keymap";
import { shortcutLabel } from "../commands/registry";

/** One line of the shortcuts sheet: a key, or a run of keys ("1–4"), and what it does. */
export interface HelpRow {
  readonly id: string;
  readonly keys: string;
  readonly label: string;
}

/** Params that count up along a row of keys (hot cue 1, 2, 3, 4; rating 0 to 5). */
const STEPS = ["index", "rating"] as const;
type Step = (typeof STEPS)[number];

const numberAt = (binding: KeyBinding, name: string): number | null => {
  const value = binding.shortcut.params?.[name];
  return typeof value === "number" ? value : null;
};

/** The param by which `next` continues `last` (same command, modifiers and other params; that one param one higher), or null. */
function continues(last: KeyBinding, next: KeyBinding): Step | null {
  if (last.spec.id !== next.spec.id || (last.shortcut.mods ?? []).join() !== (next.shortcut.mods ?? []).join()) return null;
  const a = last.shortcut.params ?? {};
  const b = next.shortcut.params ?? {};
  const names = new Set([...Object.keys(a), ...Object.keys(b)]);
  const step = STEPS.find((name) => numberAt(last, name) !== null && numberAt(next, name) === numberAt(last, name)! + 1);
  if (!step) return null;
  for (const name of names) if (name !== step && JSON.stringify(a[name]) !== JSON.stringify(b[name])) return null;
  return step;
}

/** "1" and "4" → "1–4"; "Ctrl 0" and "Ctrl 5" → "Ctrl 0–5". */
function keyRange(first: string, last: string): string {
  const cut = first.lastIndexOf(" ") + 1;
  return cut > 0 && last.startsWith(first.slice(0, cut)) ? `${first}–${last.slice(cut)}` : `${first}–${last}`;
}

function rangeLabel(first: KeyBinding, last: KeyBinding, step: Step): string {
  const { [step]: _counted, ...rest } = first.shortcut.params ?? {};
  const base = bindingLabel({ spec: first.spec, shortcut: { ...first.shortcut, params: rest } });
  const from = numberAt(first, step)!;
  const to = numberAt(last, step)!;
  if (step === "rating") return `${base} · ${from === 0 ? "clear, 1" : from}–${to} ★`;
  return `${base} · ${from}–${to}`;
}

/**
 * The sheet's lines for bindings in registry order: a run of keys that count one param up (deck A's hot cues on 1–4) is one line, so
 * the sheet reads like the keyboard rather than repeating a command per key.
 */
export function helpRows(bindings: readonly KeyBinding[], mac: boolean): readonly HelpRow[] {
  const runs: { readonly bindings: KeyBinding[]; step: Step | null }[] = [];
  for (const binding of bindings) {
    const run = runs[runs.length - 1];
    const last = run?.bindings[run.bindings.length - 1];
    const step = last ? continues(last, binding) : null;
    if (run && step && (run.step === null || run.step === step)) {
      run.bindings.push(binding);
      run.step = step;
    } else {
      runs.push({ bindings: [binding], step: null });
    }
  }
  return runs.map(({ bindings: run, step }) => {
    const first = run[0]!;
    const last = run[run.length - 1]!;
    const id = `${first.spec.id}-${first.shortcut.code}-${(first.shortcut.mods ?? []).join("")}`;
    if (!step || run.length === 1) return { id, keys: shortcutLabel(first.shortcut, mac), label: bindingLabel(first) };
    return { id, keys: keyRange(shortcutLabel(first.shortcut, mac), shortcutLabel(last.shortcut, mac)), label: rangeLabel(first, last, step) };
  });
}
