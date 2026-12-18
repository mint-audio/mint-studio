import { useEffect, useRef } from "react";
import type { Workspace } from "../bridge/control";
import { bindingLabel, isMac, KEY_BINDINGS, type KeyBinding } from "../commands/keymap";
import { allowedIn, shortcutLabel } from "../commands/registry";
import { Icon } from "../components/Icon";

/** Help sheet groups, by the command id's namespace. */
const GROUPS: readonly { readonly title: string; readonly namespaces: readonly string[] }[] = [
  { title: "Decks", namespaces: ["deck"] },
  { title: "Mixer and clock", namespaces: ["mixer", "clock", "grid", "clip", "fx"] },
  { title: "Library", namespaces: ["library", "crate", "track", "set", "export"] },
  { title: "View", namespaces: ["view", "app"] },
];

const namespace = (binding: KeyBinding) => binding.spec.id.split(".")[0] ?? "";

/**
 * Every default key of the command registry for the workspace on screen, grouped by what it acts on. In Studio a sheet over the desk;
 * in Booth a popover that blocks nothing (no dialogs in Booth). Esc, the close button or (in Booth) a click outside close it and return
 * focus to where it was.
 */
export function HelpSheet({ onClose, workspace }: { onClose: () => void; workspace: Workspace }) {
  const close = useRef<HTMLButtonElement>(null);
  const root = useRef<HTMLElement>(null);
  const mac = isMac();
  const booth = workspace === "booth";
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    close.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    const onPointer = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) onClose(); };
    window.addEventListener("keydown", onKey);
    if (booth) window.addEventListener("pointerdown", onPointer);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onPointer);
      before?.focus();
    };
  }, [booth, onClose]);
  const bindings = KEY_BINDINGS.filter((binding) => allowedIn(binding.spec, workspace));
  const body = (
    <>
      <header className="sheet-head">
        <h2 id="help-title">Keyboard shortcuts{booth ? " · Booth" : ""}</h2>
        <button ref={close} type="button" className="studio-button studio-button-ghost icon-button" aria-label="Close" onClick={onClose}><Icon name="x" size={18} /></button>
      </header>
      <p className="sheet-note">
        Keys are physical: the same hands on any keyboard layout. They work anywhere except in a text field. Hold Cue or a hot cue to preview;
        release to return. <kbd>{mac ? "Cmd" : "Ctrl"} K</kbd> finds every other command by name.
      </p>
      <div className="keymap">
        {GROUPS.map((group) => {
          const rows = bindings.filter((binding) => group.namespaces.includes(namespace(binding)));
          if (rows.length === 0) return null;
          const id = `keys-${group.title.replace(/\W+/g, "-").toLowerCase()}`;
          return (
            <section key={group.title} className="keymap-group" aria-labelledby={id}>
              <h3 id={id}>{group.title}</h3>
              <dl>
                {rows.map((binding) => (
                  <div key={`${binding.spec.id}-${binding.shortcut.code}-${(binding.shortcut.mods ?? []).join("")}`}>
                    <dt><kbd>{shortcutLabel(binding.shortcut, mac)}</kbd></dt>
                    <dd>{bindingLabel(binding)}</dd>
                  </div>
                ))}
              </dl>
            </section>
          );
        })}
        <section className="keymap-group" aria-labelledby="keys-pointer">
          <h3 id="keys-pointer">Pointer</h3>
          <dl>
            <div><dt><kbd>Esc</kbd></dt><dd>Close a sheet or menu</dd></div>
            <div><dt><kbd>Double-click</kbd></dt><dd>Reset a knob or fader</dd></div>
            <div><dt><kbd>Shift drag</kbd></dt><dd>Fine adjust a knob or fader</dd></div>
            <div><dt><kbd>Shift click</kbd></dt><dd>Clear a hot cue; solo a stem</dd></div>
            <div><dt><kbd>Hold</kbd></dt><dd>Confirm eject, load or quit while a deck is audible</dd></div>
          </dl>
        </section>
      </div>
    </>
  );
  if (booth) {
    return <section ref={root} className="sheet help-popover" aria-labelledby="help-title">{body}</section>;
  }
  return (
    <div className="scrim" onPointerDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <section ref={root} className="sheet" role="dialog" aria-modal="true" aria-labelledby="help-title">{body}</section>
    </div>
  );
}
