import { createContext, useCallback, useContext, useEffect, useRef, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { focusAfter, focusables, useDismiss, usePlacement, withinLayer, type Anchor, type Placement } from "./layer";
import "./popover.css";

export type DismissReason = "outside" | "escape" | "tab";

/** Whether the enclosing popover is placed and visible: a browser ignores focus() on a layer still hidden while it is measured. */
const Shown = createContext(true);

/** True once the enclosing popover is visible, so content that moves focus on open (a menu) can wait for it. */
export function usePopoverShown(): boolean {
  return useContext(Shown);
}

export interface PopoverProps {
  readonly open: boolean;
  readonly anchor: Anchor | null;
  readonly onClose: (reason: DismissReason) => void;
  /** Accessible name of the layer. */
  readonly label: string;
  readonly children: ReactNode;
  readonly placement?: Placement;
  readonly role?: "dialog" | "listbox" | "menu" | "group";
  /** On open: focus the first control (default), the layer itself, or nothing (a combobox keeps focus in its field). */
  readonly initialFocus?: "first" | "layer" | "none";
  /** Booth: rows and controls inside are at least 44 px (DESIGN.md, Booth rules). */
  readonly large?: boolean;
  readonly className?: string;
  readonly id?: string;
  /** Match the anchor's width (a picker under a field). */
  readonly matchWidth?: boolean;
}

/**
 * A floating layer beside an anchor. Never modal: a press outside or Escape closes it, other panels stay live, and Escape returns focus
 * to the anchor. Tab moves through its controls; Tab past the end closes it and moves on to whatever follows the anchor, Shift+Tab past
 * the start closes it back to the anchor, and focus leaving it any other way (to another panel, or lost to the page) closes it too.
 */
export function Popover({ open, anchor, onClose, label, children, placement = "bottom-start", role = "dialog", initialFocus = "first", large, className, id, matchWidth }: PopoverProps) {
  const layer = useRef<HTMLDivElement>(null);
  const at = usePlacement(layer, anchor, placement, open);

  const shown = at !== null;
  const latest = useRef({ anchor, onClose });
  latest.current = { anchor, onClose };
  // Set once this opening has been answered, so the focus move that follows a close does not close it twice.
  const closed = useRef(false);

  const close = useCallback((reason: DismissReason, forward = false) => {
    if (closed.current) return;
    closed.current = true;
    onClose(reason);
    if (reason === "outside" || !(anchor instanceof HTMLElement)) return;
    if (forward) focusAfter(anchor);
    else anchor.focus();
  }, [anchor, onClose]);
  useDismiss({ open, layer, anchor, onDismiss: close });

  useEffect(() => {
    if (!open || !shown || initialFocus === "none") return;
    const element = layer.current;
    if (!element) return;
    const first = initialFocus === "first" ? focusables(element)[0] : undefined;
    (first ?? element).focus({ preventScroll: true });
  }, [open, shown, initialFocus]);

  // Focus leaving by any route other than Tab at an end (a click into a panel is handled by the press outside): F6, a script, or the
  // focused control disappearing, which drops focus to the page.
  useEffect(() => {
    const element = layer.current;
    if (!open || !element) return;
    closed.current = false;
    const onFocusOut = (event: FocusEvent) => {
      const to = event.relatedTarget;
      if (to instanceof Node) {
        const { anchor: current } = latest.current;
        if (closed.current || withinLayer(element, to) || (current instanceof HTMLElement && current.contains(to))) return;
        closed.current = true;
        latest.current.onClose("tab");
        return;
      }
      // Lost to the page: wait for the focus to settle, then close back to the anchor unless it came back inside.
      window.setTimeout(() => {
        if (closed.current || !element.isConnected || !document.hasFocus()) return;
        const now = document.activeElement;
        if (now && now !== document.body) return;
        closed.current = true;
        const { anchor: current } = latest.current;
        latest.current.onClose("tab");
        if (current instanceof HTMLElement) current.focus();
      }, 0);
    };
    element.addEventListener("focusout", onFocusOut);
    return () => element.removeEventListener("focusout", onFocusOut);
  }, [open]);

  if (!open) return null;

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const element = layer.current;
    if (event.key !== "Tab" || !element || event.defaultPrevented) return;
    const current = document.activeElement;
    // Tab inside a nested layer bubbles here through React's tree; that layer already answered it.
    if (!(current instanceof HTMLElement) || !element.contains(current)) return;
    const items = focusables(element);
    // The focused element may be a roving item (tabindex -1) or the layer itself: what decides is whether a stop lies past it.
    const past = items.filter((item) => item !== current && !current.contains(item) && Boolean(current.compareDocumentPosition(item) & (event.shiftKey ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING)));
    if (current !== element && past.length > 0) return;
    if (current === element && !event.shiftKey && items.length > 0) return;
    event.preventDefault();
    close("tab", !event.shiftKey);
  };

  const width = matchWidth && anchor instanceof HTMLElement ? anchor.getBoundingClientRect().width : undefined;
  const style: CSSProperties = { left: at?.x ?? 0, top: at?.y ?? 0, visibility: at ? "visible" : "hidden", ...(width ? { minWidth: width } : {}) };
  return createPortal(
    <div
      ref={layer}
      id={id}
      className={`studio-popover${className ? ` ${className}` : ""}`}
      role={role}
      aria-label={label}
      tabIndex={-1}
      data-size={large ? "booth" : undefined}
      style={style}
      onKeyDown={onKeyDown}
    >
      <Shown.Provider value={shown}>{children}</Shown.Provider>
    </div>,
    document.body,
  );
}
