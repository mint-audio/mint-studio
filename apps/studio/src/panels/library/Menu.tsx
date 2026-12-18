import { HoldRing, useHold } from "@mint-studio/ui";
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";

export interface MenuItem {
  readonly id: string;
  readonly label: string;
  /** Secondary text on the right: a shortcut, a count, why it is disabled. */
  readonly detail?: string | undefined;
  readonly disabled?: boolean;
  /** Runs only after a hold (DESIGN.md, Hold to confirm). */
  readonly hold?: boolean;
  readonly onSelect?: () => void;
  readonly items?: readonly MenuItem[];
  /** A decorative mark before the label (a swatch, a deck chip). */
  readonly mark?: ReactNode;
}

export interface MenuProps {
  readonly label: string;
  readonly items: readonly MenuItem[];
  /** Viewport position of the top-left corner. */
  readonly at: { readonly x: number; readonly y: number };
  readonly onClose: () => void;
  /** Where focus returns when the menu closes. */
  readonly returnFocus?: HTMLElement | null;
  /** Booth: every item at least 44 px high (DESIGN.md, Booth rules). */
  readonly large?: boolean;
}

/** A popover menu (role `menu`): arrows move, Enter or Space runs, → opens a submenu, ← or Esc goes back. Never modal. */
export function Menu({ label, items, at, onClose, returnFocus, large }: MenuProps) {
  const [path, setPath] = useState<readonly MenuItem[]>([]);
  const ref = useRef<HTMLDivElement>(null);
  const shown = path.length > 0 ? path[path.length - 1]!.items ?? [] : items;
  const [active, setActive] = useState(0);
  const [place, setPlace] = useState(at);

  const close = () => {
    onClose();
    returnFocus?.focus();
  };

  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const box = element.getBoundingClientRect();
    setPlace({ x: Math.max(4, Math.min(at.x, window.innerWidth - box.width - 8)), y: Math.max(4, Math.min(at.y, window.innerHeight - box.height - 8)) });
  }, [at, path]);

  useEffect(() => {
    ref.current?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.focus();
  }, [active, path]);

  useEffect(() => {
    const outside = (event: PointerEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", outside, true);
    return () => window.removeEventListener("pointerdown", outside, true);
  }, [onClose]);

  const open = (item: MenuItem) => {
    setPath((now) => [...now, item]);
    setActive(0);
  };
  const back = () => {
    setPath((now) => now.slice(0, -1));
    setActive(0);
  };
  const choose = (item: MenuItem) => {
    if (item.disabled) return;
    if (item.items) return open(item);
    close();
    item.onSelect?.();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const step = (by: number) => {
      event.preventDefault();
      setActive((now) => (now + by + shown.length) % shown.length);
    };
    switch (event.key) {
      case "ArrowDown": return step(1);
      case "ArrowUp": return step(-1);
      case "Home": event.preventDefault(); return setActive(0);
      case "End": event.preventDefault(); return setActive(shown.length - 1);
      case "ArrowRight": {
        const item = shown[active];
        if (item?.items && !item.disabled) {
          event.preventDefault();
          open(item);
        }
        return;
      }
      case "ArrowLeft":
        if (path.length > 0) {
          event.preventDefault();
          back();
        }
        return;
      case "Escape":
        event.preventDefault();
        event.stopPropagation();
        return path.length > 0 ? back() : close();
      case "Tab":
        event.preventDefault();
        return close();
      default:
        return undefined;
    }
  };

  return createPortal(
    <div ref={ref} className="lib-menu lib-layer" data-large={large || undefined} role="menu" aria-label={path.length > 0 ? path[path.length - 1]!.label : label} style={{ left: place.x, top: place.y }} onKeyDown={onKeyDown}>
      {path.length > 0 ? (
        <button type="button" role="menuitem" className="lib-menu-item lib-menu-back" tabIndex={-1} onClick={back}>
          <span aria-hidden="true">‹</span> {path[path.length - 1]!.label}
        </button>
      ) : null}
      {shown.map((item, index) => (
        <MenuRow key={item.id} item={item} index={index} onChoose={() => choose(item)} onClose={close} onFocus={() => setActive(index)} />
      ))}
    </div>,
    document.body,
  );
}

function MenuRow({ item, index, onChoose, onClose, onFocus }: { item: MenuItem; index: number; onChoose: () => void; onClose: () => void; onFocus: () => void }) {
  const hold = useHold({ required: Boolean(item.hold), disabled: item.disabled, onConfirm: () => { onClose(); item.onSelect?.(); } });
  const props = item.hold ? hold.props : { onClick: onChoose };
  return (
    <button
      type="button"
      role="menuitem"
      className={`lib-menu-item${item.hold ? " studio-hold" : ""}`}
      data-index={index}
      tabIndex={-1}
      aria-disabled={item.disabled || undefined}
      aria-haspopup={item.items ? "menu" : undefined}
      aria-description={item.hold ? "Hold to confirm" : undefined}
      data-hold={item.hold || undefined}
      data-holding={hold.holding || undefined}
      onFocus={onFocus}
      {...props}
    >
      {item.mark ? <span className="lib-menu-mark" aria-hidden="true">{item.mark}</span> : null}
      <span className="lib-menu-label">{item.label}</span>
      {item.detail ? <span className="lib-menu-detail">{item.detail}</span> : null}
      {item.items ? <span className="lib-menu-more" aria-hidden="true">›</span> : null}
      {item.hold ? <HoldRing /> : null}
    </button>
  );
}
