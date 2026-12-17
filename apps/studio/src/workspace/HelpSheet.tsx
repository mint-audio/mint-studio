import { useEffect, useRef } from "react";
import { Icon } from "../components/Icon";
import { APP_KEYS, SHORTCUTS, type Shortcut } from "./shortcuts";

const GROUPS: readonly Shortcut["group"][] = ["Deck A", "Deck B", "Mixer"];

/** Every shortcut, grouped by hand. A modal sheet: Esc or the close button returns focus to where it was. */
export function HelpSheet({ onClose }: { onClose: () => void }) {
  const close = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    close.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      before?.focus();
    };
  }, [onClose]);
  return (
    <div className="scrim" onPointerDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <section className="sheet" role="dialog" aria-modal="true" aria-labelledby="help-title">
        <header className="sheet-head">
          <h2 id="help-title">Keyboard shortcuts</h2>
          <button ref={close} type="button" className="studio-button studio-button-ghost icon-button" aria-label="Close" onClick={onClose}><Icon name="x" size={18} /></button>
        </header>
        <p className="sheet-note">Deck keys work anywhere except in a text field. Hold Cue or a hot cue to preview; release to return.</p>
        <div className="keymap">
          {GROUPS.map((group) => (
            <section key={group} className="keymap-group" aria-labelledby={`keys-${group}`}>
              <h3 id={`keys-${group}`}>{group}</h3>
              <dl>
                {SHORTCUTS.filter((one) => one.group === group).map((one) => (
                  <div key={one.code}><dt><kbd>{one.key}</kbd></dt><dd>{one.label}</dd></div>
                ))}
              </dl>
            </section>
          ))}
          <section className="keymap-group" aria-labelledby="keys-app">
            <h3 id="keys-app">Everywhere</h3>
            <dl>
              {APP_KEYS.map((one) => <div key={one.key}><dt><kbd>{one.key}</kbd></dt><dd>{one.label}</dd></div>)}
              <div><dt><kbd>Double-click</kbd></dt><dd>Reset a knob or fader</dd></div>
              <div><dt><kbd>Shift drag</kbd></dt><dd>Fine adjust a knob or fader</dd></div>
              <div><dt><kbd>Shift click</kbd></dt><dd>Clear a hot cue; solo a stem</dd></div>
            </dl>
          </section>
        </div>
      </section>
    </div>
  );
}
