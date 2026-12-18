import { useEffect, useRef, useState } from "react";
import type { Workspace } from "../bridge/control";
import { isMac, KEY_BINDINGS, type KeyBinding } from "../commands/keymap";
import { allowedIn } from "../commands/registry";
import { Icon } from "../components/Icon";
import { helpRows, type HelpRow } from "./helpRows";

/** Help sheet groups, by the command id's namespace. */
const GROUPS: readonly { readonly title: string; readonly namespaces: readonly string[] }[] = [
  { title: "Decks", namespaces: ["deck"] },
  { title: "Mixer and clock", namespaces: ["mixer", "clock", "grid", "clip", "fx"] },
  { title: "Library", namespaces: ["library", "crate", "track", "set", "export"] },
  { title: "View", namespaces: ["view", "app"] },
];

const POINTER: readonly HelpRow[] = [
  { id: "esc", keys: "Esc", label: "Close a sheet or menu" },
  { id: "double", keys: "Double-click", label: "Reset a knob or fader" },
  { id: "shift-drag", keys: "Shift drag", label: "Fine adjust a knob or fader" },
  { id: "shift-click", keys: "Shift click", label: "Clear a hot cue; solo a stem" },
  { id: "hold", keys: "Hold", label: "Confirm eject, load or quit while a deck is audible" },
];

const namespace = (binding: KeyBinding) => binding.spec.id.split(".")[0] ?? "";

/** Marks the control that opens the sheet, so a press on it toggles the sheet rather than closing and reopening it. */
export const HELP_TRIGGER = "data-help-trigger";

/**
 * Every default key of the command registry for the workspace on screen, grouped by what it acts on, in balanced columns. A popover
 * under the top bar in both workspaces: never modal, nothing behind it is dimmed or blocked. Esc, Close or a click outside close it and
 * focus returns to where it was. The key list is one focusable region, so a keyboard scrolls it.
 */
export function HelpSheet({ onClose, workspace, bindings = KEY_BINDINGS }: { onClose: () => void; workspace: Workspace; bindings?: readonly KeyBinding[] }) {
  const root = useRef<HTMLElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // Read on the first render, before the list takes focus.
  const [trigger] = useState(() => document.activeElement as HTMLElement | null);
  const mac = isMac();
  const booth = workspace === "booth";
  useEffect(() => {
    list.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    const onPointer = (event: PointerEvent) => {
      const target = event.target as Element | null;
      if (!root.current?.contains(target) && !target?.closest?.(`[${HELP_TRIGGER}]`)) onClose();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onPointer);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onPointer);
    };
  }, [onClose]);
  useEffect(() => () => {
    const lost = document.activeElement === null || document.activeElement === document.body || !document.activeElement.isConnected;
    if (lost && trigger?.isConnected) trigger.focus();
  }, [trigger]);
  const here = bindings.filter((binding) => allowedIn(binding.spec, workspace));
  const groups = [
    ...GROUPS.map((group) => ({ title: group.title, rows: helpRows(here.filter((binding) => group.namespaces.includes(namespace(binding))), mac) })),
    { title: "Pointer", rows: POINTER },
  ].filter((group) => group.rows.length > 0);
  return (
    <section ref={root} className="sheet help-popover" aria-labelledby="help-title">
      <header className="sheet-head">
        <h2 id="help-title">Keyboard shortcuts{booth ? " · Booth" : ""}</h2>
        <button type="button" className="studio-button studio-button-ghost icon-button" aria-label="Close" onClick={onClose}><Icon name="x" size={18} /></button>
      </header>
      <p className="sheet-note">
        Keys are physical: the same hands on any keyboard layout. They work anywhere except in a text field. Hold Cue or a hot cue to preview;
        release to return. <kbd>{mac ? "Cmd" : "Ctrl"} K</kbd> finds every other command by name.
      </p>
      <div ref={list} className="keymap" tabIndex={0} role="region" aria-label="Shortcut list">
        {groups.map((group) => {
          const id = `keys-${group.title.replace(/\W+/g, "-").toLowerCase()}`;
          return (
            <section key={group.title} className="keymap-group" aria-labelledby={id}>
              <h3 id={id}>{group.title}</h3>
              <dl>
                {group.rows.map((row) => (
                  <div key={row.id} className="keymap-row">
                    <dt><kbd>{row.keys}</kbd></dt>
                    <dd>{row.label}</dd>
                  </div>
                ))}
              </dl>
            </section>
          );
        })}
      </div>
    </section>
  );
}
