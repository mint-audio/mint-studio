import { useCallback, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import "./VirtualList.css";

export interface VirtualListProps<T> {
  readonly items: readonly T[];
  readonly label: string;
  readonly rowId: (item: T, index: number) => string;
  readonly renderRow: (item: T, index: number, selected: boolean) => ReactNode;
  readonly active: number;
  readonly onActiveChange: (index: number) => void;
  readonly onActivate: (index: number) => void;
  /** Extra keys for the active row; return true when handled. */
  readonly onRowKey?: (event: KeyboardEvent, index: number) => boolean;
}

const OVERSCAN = 4;

/** A listbox that renders only the rows in view. Arrows, Home, End, PageUp/Down move; Enter activates. */
export function VirtualList<T>({ items, label, rowId, renderRow, active, onActiveChange, onActivate, onRowKey }: VirtualListProps<T>) {
  const scroller = useRef<HTMLDivElement>(null);
  const [rowHeight, setRowHeight] = useState(36);
  const [view, setView] = useState({ top: 0, height: 400 });

  const measure = useCallback(() => {
    const element = scroller.current;
    if (!element) return;
    const row = element.querySelector<HTMLElement>("[role=option]");
    if (row && row.offsetHeight > 0) setRowHeight(row.offsetHeight);
    setView({ top: element.scrollTop, height: element.clientHeight });
  }, []);

  useLayoutEffect(() => {
    measure();
    const element = scroller.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [measure, items.length]);

  const reveal = (index: number) => {
    const element = scroller.current;
    if (!element) return;
    const top = index * rowHeight;
    if (top < element.scrollTop) element.scrollTop = top;
    else if (top + rowHeight > element.scrollTop + element.clientHeight) element.scrollTop = top + rowHeight - element.clientHeight;
  };

  const move = (index: number) => {
    const next = Math.max(0, Math.min(items.length - 1, index));
    onActiveChange(next);
    reveal(next);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (items.length > 0 && onRowKey?.(event, active)) {
      event.preventDefault();
      return;
    }
    const page = Math.max(1, Math.floor(view.height / rowHeight) - 1);
    const handled: Record<string, () => void> = {
      ArrowDown: () => move(active + 1), ArrowUp: () => move(active - 1), Home: () => move(0), End: () => move(items.length - 1),
      PageDown: () => move(active + page), PageUp: () => move(active - page), Enter: () => onActivate(active),
    };
    const run = handled[event.key];
    if (!run || items.length === 0) return;
    event.preventDefault();
    run();
  };

  const first = Math.max(0, Math.floor(view.top / rowHeight) - OVERSCAN);
  const last = Math.min(items.length, Math.ceil((view.top + view.height) / rowHeight) + OVERSCAN);
  const activeItem = items[active];

  return (
    <div
      ref={scroller}
      className="virtual-list"
      role="listbox"
      aria-label={label}
      aria-activedescendant={activeItem === undefined ? undefined : rowId(activeItem, active)}
      tabIndex={0}
      onKeyDown={onKeyDown}
      onScroll={measure}
    >
      <div style={{ height: items.length * rowHeight, position: "relative" }}>
        {items.slice(first, last).map((item, offset) => {
          const index = first + offset;
          return (
            <div
              key={rowId(item, index)}
              id={rowId(item, index)}
              role="option"
              aria-selected={index === active}
              aria-posinset={index + 1}
              aria-setsize={items.length}
              className="studio-row virtual-row"
              style={{ position: "absolute", top: index * rowHeight, left: 0, right: 0 }}
              onClick={() => onActiveChange(index)}
              onDoubleClick={() => onActivate(index)}
            >
              {renderRow(item, index, index === active)}
            </div>
          );
        })}
      </div>
    </div>
  );
}
