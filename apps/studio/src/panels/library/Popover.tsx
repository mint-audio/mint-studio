import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";

/** A non-modal popover beside an anchor: closes on an outside press or Escape and gives focus back (DESIGN.md, Booth rules: no modal dialogs). */
export function Popover({ anchor, label, onClose, children, className }: { anchor: HTMLElement; label: string; onClose: () => void; children: ReactNode; className?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState({ x: 0, y: 0 });
  useLayoutEffect(() => {
    const box = anchor.getBoundingClientRect();
    const own = ref.current?.getBoundingClientRect();
    const width = own?.width ?? 0;
    const height = own?.height ?? 0;
    const below = box.bottom + 4 + height <= window.innerHeight - 8;
    setPlace({ x: Math.max(4, Math.min(box.left, window.innerWidth - width - 8)), y: below ? box.bottom + 4 : Math.max(4, box.top - height - 4) });
  }, [anchor]);
  useEffect(() => {
    const outside = (event: PointerEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node) && !anchor.contains(event.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", outside, true);
    ref.current?.querySelector<HTMLElement>("input, button, [tabindex]")?.focus();
    return () => window.removeEventListener("pointerdown", outside, true);
  }, [anchor, onClose]);
  return createPortal(
    <div
      ref={ref}
      className={`lib-popover lib-layer${className ? ` ${className}` : ""}`}
      role="group"
      aria-label={label}
      style={{ left: place.x, top: place.y }}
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
