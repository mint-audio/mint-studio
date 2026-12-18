import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";

/** Where a floating layer sits against its anchor. */
export type Placement = "bottom-start" | "bottom-end" | "bottom" | "top-start" | "top" | "right-start" | "left-start";

/** An element to anchor to, or a viewport point (a context menu opened at the pointer). */
export type Anchor = HTMLElement | { readonly x: number; readonly y: number };

const MARGIN = 8;
const GAP = 4;

interface Rect { readonly left: number; readonly top: number; readonly right: number; readonly bottom: number; readonly width: number; readonly height: number }

function anchorRect(anchor: Anchor): Rect {
  if (anchor instanceof HTMLElement) return anchor.getBoundingClientRect();
  return { left: anchor.x, top: anchor.y, right: anchor.x, bottom: anchor.y, width: 0, height: 0 };
}

/**
 * The top-left corner for a layer of `size` beside `anchor`: the asked side first, the opposite side when it does not fit, then clamped
 * inside the viewport so a layer is never cut off.
 */
export function place(anchor: Anchor, size: { readonly width: number; readonly height: number }, placement: Placement, viewport = { width: window.innerWidth, height: window.innerHeight }): { x: number; y: number } {
  const a = anchorRect(anchor);
  const [side, align = "center"] = placement.split("-") as [string, string | undefined];
  let x: number;
  let y: number;
  if (side === "right" || side === "left") {
    x = side === "right" ? a.right + GAP : a.left - size.width - GAP;
    if (side === "right" && x + size.width > viewport.width - MARGIN) x = a.left - size.width - GAP;
    if (side === "left" && x < MARGIN) x = a.right + GAP;
    y = a.top;
  } else {
    y = side === "bottom" ? a.bottom + GAP : a.top - size.height - GAP;
    if (side === "bottom" && y + size.height > viewport.height - MARGIN && a.top - size.height - GAP >= MARGIN) y = a.top - size.height - GAP;
    if (side === "top" && y < MARGIN) y = a.bottom + GAP;
    x = align === "start" ? a.left : align === "end" ? a.right - size.width : a.left + a.width / 2 - size.width / 2;
  }
  x = Math.max(MARGIN, Math.min(x, viewport.width - size.width - MARGIN));
  y = Math.max(MARGIN, Math.min(y, viewport.height - size.height - MARGIN));
  return { x: Math.round(x), y: Math.round(y) };
}

/** Keeps a fixed-position layer beside its anchor through resizes and scrolls. */
export function usePlacement(layer: RefObject<HTMLElement | null>, anchor: Anchor | null, placement: Placement, open: boolean): { x: number; y: number } | null {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  useLayoutEffect(() => {
    if (!open || !anchor) {
      setAt(null);
      return;
    }
    const update = () => {
      const element = layer.current;
      if (!element) return;
      const next = place(anchor, { width: element.offsetWidth, height: element.offsetHeight }, placement);
      setAt((now) => (now && now.x === next.x && now.y === next.y ? now : next));
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    const observer = typeof ResizeObserver === "undefined" || !layer.current ? null : new ResizeObserver(update);
    if (observer && layer.current) observer.observe(layer.current);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
      observer?.disconnect();
    };
  }, [anchor, placement, open, layer]);
  return at;
}

/**
 * Open floating layers, oldest first. A press outside closes a layer only when it also misses every layer opened after it (a submenu
 * or a picker inside a popover), and Escape closes only the newest.
 */
const stack: HTMLElement[] = [];

/** Whether `target` is inside `layer` or a layer opened after it (a submenu, a picker inside a popover). */
export function withinLayer(layer: HTMLElement, target: Node): boolean {
  const from = stack.indexOf(layer);
  return (from < 0 ? [layer] : stack.slice(from)).some((one) => one.contains(target));
}

/** The first focusable after `anchor` in document order that is not inside an open layer and takes focus; the anchor itself when none does. */
export function focusAfter(anchor: HTMLElement): void {
  if (!stack.some((one) => one.contains(anchor))) {
    const candidates = focusables(document.body).filter((element) => !stack.some((one) => one.contains(element)) && !anchor.contains(element) && Boolean(anchor.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_FOLLOWING));
    for (const element of candidates) {
      element.focus();
      if (document.activeElement === element) return;
    }
  }
  anchor.focus();
}

export interface DismissOptions {
  readonly open: boolean;
  readonly layer: RefObject<HTMLElement | null>;
  /** Presses on the anchor do not count as outside: its own click toggles. */
  readonly anchor?: Anchor | null | undefined;
  readonly onDismiss: (reason: "outside" | "escape") => void;
}

/** Closes a non-modal layer on a press outside it or on Escape (DESIGN.md: popovers close on outside click and never block). */
export function useDismiss({ open, layer, anchor, onDismiss }: DismissOptions): void {
  const latest = useRef({ anchor, onDismiss });
  latest.current = { anchor, onDismiss };
  useEffect(() => {
    const element = layer.current;
    if (!open || !element) return;
    stack.push(element);
    const isInside = (target: Node) => {
      if (withinLayer(element, target)) return true;
      const { anchor: current } = latest.current;
      return current instanceof HTMLElement && current.contains(target);
    };
    const onPointer = (event: PointerEvent) => {
      if (!isInside(event.target as Node)) latest.current.onDismiss("outside");
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || stack[stack.length - 1] !== element) return;
      event.preventDefault();
      event.stopPropagation();
      latest.current.onDismiss("escape");
    };
    document.addEventListener("pointerdown", onPointer, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onPointer, true);
      document.removeEventListener("keydown", onKey, true);
      const at = stack.indexOf(element);
      if (at >= 0) stack.splice(at, 1);
    };
  }, [open, layer]);
}

/** Focusable descendants in tab order. */
export function focusables(root: HTMLElement): HTMLElement[] {
  const selector = "button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex='-1'])";
  return Array.from(root.querySelectorAll<HTMLElement>(selector)).filter((element) => !element.closest("[inert]") && element.getAttribute("aria-hidden") !== "true");
}
