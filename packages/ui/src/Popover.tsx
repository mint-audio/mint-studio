import { useCallback, useEffect, useRef, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { focusables, useDismiss, usePlacement, type Anchor, type Placement } from "./layer";
import "./popover.css";

export type DismissReason = "outside" | "escape" | "tab";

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
 * to the anchor. Tab moves through its controls; tabbing past either end closes it and returns to the anchor.
 */
export function Popover({ open, anchor, onClose, label, children, placement = "bottom-start", role = "dialog", initialFocus = "first", large, className, id, matchWidth }: PopoverProps) {
  const layer = useRef<HTMLDivElement>(null);
  const at = usePlacement(layer, anchor, placement, open);

  const close = useCallback((reason: DismissReason) => {
    onClose(reason);
    if (reason !== "outside" && anchor instanceof HTMLElement) anchor.focus();
  }, [anchor, onClose]);
  useDismiss({ open, layer, anchor, onDismiss: close });

  useEffect(() => {
    if (!open || initialFocus === "none") return;
    const element = layer.current;
    if (!element) return;
    const first = initialFocus === "first" ? focusables(element)[0] : undefined;
    (first ?? element).focus({ preventScroll: true });
  }, [open, initialFocus]);

  if (!open) return null;

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab" || !layer.current) return;
    const items = focusables(layer.current);
    const index = items.indexOf(document.activeElement as HTMLElement);
    const leaving = items.length === 0 || (event.shiftKey ? index <= 0 : index === items.length - 1);
    if (!leaving) return;
    event.preventDefault();
    close("tab");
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
      {children}
    </div>,
    document.body,
  );
}
