import { createContext, useContext, useEffect, useMemo, useRef } from "react";
import { Icon } from "../components/Icon";
import { panelById } from "../panels/registry";
import "./sheetHost.css";

/** What a sheet's content may ask of the surface it sits in. */
export interface SheetControl {
  close(): void;
}

const SheetContext = createContext<SheetControl | null>(null);

/** Gives a sheet's content its surface: the host below, or a test standing in for it. */
export const SheetProvider = SheetContext.Provider;

/** The sheet a panel is shown in, or null when it is rendered on its own (tests, a dock group). */
export function useSheet(): SheetControl | null {
  return useContext(SheetContext);
}

/**
 * A Studio sheet (Setup, Export, Settings, Plugins, Theme): a side sheet docked to the right edge, full height under the top bar, over a
 * scrim that keeps the desk visible but out of reach. One at a time; Esc, the close button or a click on the scrim close it, and focus
 * goes back to `returnTo` (the control that opened the first sheet). The decks keep playing. It is not modal (DESIGN.md, No modal
 * dialogs): the top bar stays live (its gear closes the sheet), so Tab from the sheet's last control goes on to the top bar.
 */
export function SheetHost({ id, onClose, returnTo }: { readonly id: string; readonly onClose: () => void; readonly returnTo: HTMLElement | null }) {
  const panel = panelById(id);
  const root = useRef<HTMLElement>(null);
  const control = useMemo<SheetControl>(() => ({ close: onClose }), [onClose]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      const target = event.target as Node | null;
      // Esc belongs to the sheet when focus is in it or nowhere; a popover elsewhere (the palette) closes itself first.
      if (target !== null && target !== document.body && !root.current?.contains(target)) return;
      event.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    const body = root.current?.querySelector<HTMLElement>("[data-panel-body]") ?? root.current;
    body?.focus();
  }, [id]);

  useEffect(() => () => {
    if (returnTo?.isConnected) returnTo.focus();
  }, [returnTo]);

  if (!panel) return null;
  const Content = panel.component;
  const titleId = `sheet-title-${panel.id}`;
  return (
    <div className="side-sheet-scrim" onPointerDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <aside ref={root} className="side-sheet" role="dialog" aria-labelledby={titleId} tabIndex={-1} data-sheet={panel.id}>
        <header className="side-sheet-head">
          <h2 id={titleId} className="side-sheet-title">{panel.title}</h2>
          <button type="button" className="studio-button studio-button-ghost icon-button" aria-label={`Close ${panel.title}`} data-hint="Close (Esc)" onClick={onClose}>
            <Icon name="x" size={18} />
          </button>
        </header>
        <div className="side-sheet-body">
          <SheetProvider value={control}>
            <Content />
          </SheetProvider>
        </div>
      </aside>
    </div>
  );
}
