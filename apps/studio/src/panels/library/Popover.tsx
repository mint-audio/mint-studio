import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";

/** A non-modal popover beside an anchor: closes on an outside press or Escape and gives focus back (DESIGN.md, Booth rules: no modal dialogs). */
export function Popover({ anchor, label, onClose, children, className }: { anchor: HTMLElement; label: string; onClose: () => void; children: ReactNode; className?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<{ x: number; y: number; maxHeight?: number }>({ x: 0, y: 0 });
  // Below the anchor when it fits or a usable 320 px does, else above; never taller than its room (it scrolls inside instead).
  useLayoutEffect(() => {
    const box = anchor.getBoundingClientRect();
    const element = ref.current;
    const width = element?.offsetWidth ?? 0;
    const height = element?.scrollHeight ?? 0;
    const roomBelow = window.innerHeight - box.bottom - 12;
    const roomAbove = box.top - 12;
    const below = height <= roomBelow || roomBelow >= Math.min(320, roomAbove);
    const maxHeight = Math.max(120, below ? roomBelow : roomAbove);
    const shown = Math.min(height, maxHeight);
    setPlace({ x: Math.max(4, Math.min(box.left, window.innerWidth - width - 8)), y: below ? box.bottom + 4 : Math.max(4, box.top - shown - 4), maxHeight });
  }, [anchor]);
  useEffect(() => {
    const outside = (event: PointerEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node) && !anchor.contains(event.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", outside, true);
    // The first usable control, or the roving item that holds the Tab stop (tabindex 0), never a disabled one or a -1 item.
    ref.current?.querySelector<HTMLElement>('[data-autofocus], input:not(:disabled):not([tabindex="-1"]), button:not(:disabled):not([tabindex="-1"]), [tabindex="0"]')?.focus();
    return () => window.removeEventListener("pointerdown", outside, true);
  }, [anchor, onClose]);
  return createPortal(
    <div
      ref={ref}
      className={`lib-popover lib-layer${className ? ` ${className}` : ""}`}
      role="group"
      aria-label={label}
      style={{ left: place.x, top: place.y, maxHeight: place.maxHeight }}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        event.stopPropagation();
        onClose();
        anchor.focus();
      }}
    >
      {children}
    </div>,
    document.body,
  );
}
