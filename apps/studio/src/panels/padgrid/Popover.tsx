import { useEffect, useRef, type ReactNode, type RefObject } from "react";

/**
 * A non-modal popover (DESIGN.md, Booth rules: no modal dialogs): no focus trap, closes on an outside press or `Esc`, and `Esc` hands
 * focus back to whatever opened it. Positioned by its parent's CSS.
 */
export function Popover({ label, onClose, returnFocus, className, children }: {
  readonly label: string;
  readonly onClose: () => void;
  /** The control focus returns to on `Esc` (the trigger). */
  readonly returnFocus: RefObject<HTMLElement | null> | (() => HTMLElement | null);
  readonly className?: string;
  readonly children: ReactNode;
}) {
  const box = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const onDown = (event: PointerEvent) => {
      if (box.current && !box.current.contains(event.target as Node)) close.current();
    };
    document.addEventListener("pointerdown", onDown, true);
    return () => document.removeEventListener("pointerdown", onDown, true);
  }, []);
  const back = () => (typeof returnFocus === "function" ? returnFocus() : returnFocus.current);
  return (
    <div
      ref={box}
      className={`pad-popover${className ? ` ${className}` : ""}`}
      role="group"
      aria-label={label}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        event.stopPropagation();
        const target = back();
        close.current();
        target?.focus();
      }}
    >
      {children}
    </div>
  );
}
