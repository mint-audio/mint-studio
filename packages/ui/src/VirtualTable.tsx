import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type HTMLAttributes, type KeyboardEvent, type MouseEvent, type PointerEvent, type ReactNode } from "react";
import { Glyph } from "./Glyph";
import { applySelection, type Selection, type SelectionGesture } from "./selection";
import "./table.css";

export interface TableColumn<Row> {
  readonly id: string;
  /** Header text; also the column's accessible name. */
  readonly title: string;
  /** Header content when it is not the title (an icon); the title stays the name. */
  readonly header?: ReactNode;
  /** Width in CSS px. */
  readonly width: number;
  readonly minWidth?: number;
  readonly maxWidth?: number;
  readonly align?: "start" | "end" | "center";
  readonly sortable?: boolean;
  /** Default true. */
  readonly resizable?: boolean;
  readonly cell: (row: Row, index: number) => ReactNode;
}

export type SortDirection = "ascending" | "descending";
export interface SortKey {
  readonly column: string;
  readonly direction: SortDirection;
}

export interface VirtualTableProps<Row> {
  /** Accessible name of the grid ("Tracks in Warm-up"). */
  readonly label: string;
  readonly columns: readonly TableColumn<Row>[];
  /** Rows in the current order, loaded or not. */
  readonly rowCount: number;
  /** A row, or undefined while its page is not loaded (drawn as a skeleton row). */
  readonly rowAt: (index: number) => Row | undefined;
  readonly rowKey: (row: Row) => string;
  /** Row height in CSS px: 32 in Studio, 44 in Booth by default. */
  readonly rowHeight?: number;
  readonly size?: "studio" | "booth";
  /** Sort keys, first is primary. A header click sorts by it alone; Shift+click adds or flips it as a further key. */
  readonly sort?: readonly SortKey[];
  readonly onSortChange?: (sort: readonly SortKey[]) => void;
  /** A column was resized (on release of a drag, or per Alt+←/→ on its header). */
  readonly onColumnResize?: (column: string, width: number) => void;
  readonly selection: Selection;
  readonly onSelectionChange: (selection: Selection) => void;
  /** Enter or double click on a row (load it, open it). */
  readonly onRowActivate?: (row: Row, index: number) => void;
  /** Rows first to last that are on screen (plus overscan) and not loaded: fetch their page. */
  readonly onRangeNeeded?: (first: number, last: number) => void;
  /** Keys the grid does not handle (Ctrl+0…5 rating, Ctrl+Enter "Send to…", F2). Called first; `preventDefault` stops the grid's own. */
  readonly onGridKeyDown?: (event: KeyboardEvent<HTMLDivElement>, focus: number | null) => void;
  /** Extra props per row: `draggable`, `onDragStart`, `onContextMenu`, data attributes. */
  readonly rowProps?: (row: Row, index: number) => HTMLAttributes<HTMLDivElement> & Record<`data-${string}`, string | undefined>;
  /** Rows drawn beyond the viewport on each side. */
  readonly overscan?: number;
}

/** Size assumed before layout (and in tests, where nothing has layout). */
const FALLBACK = { width: 1280, height: 640 };
const HEADER = -1;
const MIN_WIDTH = 40;
const MAX_WIDTH = 800;

interface Viewport { readonly top: number; readonly left: number; readonly width: number; readonly height: number }

/** Columns that intersect [left, right], with their x offsets. */
function visibleColumns(widths: readonly number[], left: number, right: number): { first: number; last: number; offsets: number[] } {
  const offsets: number[] = [];
  let x = 0;
  for (const width of widths) {
    offsets.push(x);
    x += width;
  }
  let first = 0;
  while (first < widths.length - 1 && offsets[first]! + widths[first]! < left) first += 1;
  let last = first;
  while (last < widths.length - 1 && offsets[last + 1]! < right) last += 1;
  return { first, last, offsets };
}

const nextSort = (sort: readonly SortKey[], column: string, add: boolean): SortKey[] => {
  const current = sort.find((key) => key.column === column);
  const flipped: SortKey = { column, direction: current?.direction === "ascending" ? "descending" : "ascending" };
  if (!add) return [flipped];
  return current ? sort.map((key) => (key.column === column ? flipped : key)) : [...sort, flipped];
};

/**
 * A windowed data grid (`role="grid"`): only the rows and columns on screen are in the DOM, so 20 000 tracks scroll like 20. Keyboard:
 * the grid is one tab stop and moves an active cell (`aria-activedescendant`): arrows, Page Up/Down, Home/End (row ends), Ctrl+Home/End
 * (first and last row); ↑ from the first row reaches the headers, where Enter sorts and Alt+←/→ resizes (Shift: by 32 px). Space selects, Ctrl+Space toggles, Shift extends,
 * Ctrl+A selects all, Enter activates. Headers sort on click (Shift adds a key) and resize by dragging their edge.
 */
export function VirtualTable<Row>({
  label, columns, rowCount, rowAt, rowKey, size = "studio", rowHeight = size === "booth" ? 44 : 32, sort = [], onSortChange, onColumnResize,
  selection, onSelectionChange, onRowActivate, onRangeNeeded, onGridKeyDown, rowProps, overscan = 6,
}: VirtualTableProps<Row>) {
  const id = useId();
  const scroller = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<Viewport>({ top: 0, left: 0, ...FALLBACK });
  const [widthOverride, setWidthOverride] = useState<Readonly<Record<string, number>>>({});
  const [activeColumn, setActiveColumn] = useState(0);
  const [onHeader, setOnHeader] = useState(false);
  const frame = useRef(0);

  const widths = useMemo(() => columns.map((column) => widthOverride[column.id] ?? column.width), [columns, widthOverride]);
  const totalWidth = widths.reduce((sum, width) => sum + width, 0);
  const headerHeight = rowHeight;

  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const measure = () => setView((now) => {
      const width = element.clientWidth || FALLBACK.width;
      const height = element.clientHeight || FALLBACK.height;
      return now.width === width && now.height === height ? now : { ...now, width, height };
    });
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);

  const onScroll = () => {
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => {
      const element = scroller.current;
      if (!element) return;
      setView((now) => (now.top === element.scrollTop && now.left === element.scrollLeft ? now : { ...now, top: element.scrollTop, left: element.scrollLeft }));
    });
  };

  const firstRow = Math.max(0, Math.floor(view.top / rowHeight) - overscan);
  const lastRow = Math.min(rowCount - 1, Math.ceil((view.top + view.height - headerHeight) / rowHeight) + overscan);
  const { first: firstColumn, last: lastColumn, offsets } = visibleColumns(widths, view.left, view.left + view.width);
  const shownColumns = columns.length === 0 ? [] : columns.slice(firstColumn, lastColumn + 1).map((column, at) => ({ column, index: firstColumn + at }));

  useEffect(() => {
    if (!onRangeNeeded || rowCount === 0) return;
    let missingFirst = -1;
    let missingLast = -1;
    for (let index = firstRow; index <= lastRow; index += 1) {
      if (rowAt(index) !== undefined) continue;
      if (missingFirst < 0) missingFirst = index;
      missingLast = index;
    }
    if (missingFirst >= 0) onRangeNeeded(missingFirst, missingLast);
  }, [firstRow, lastRow, rowAt, rowCount, onRangeNeeded]);

  const keyAt = useCallback((index: number) => {
    const row = rowAt(index);
    return row === undefined ? undefined : rowKey(row);
  }, [rowAt, rowKey]);
  const select = (gesture: SelectionGesture) => onSelectionChange(applySelection(selection, gesture, keyAt));

  /** Scrolls so a row and column are fully visible. */
  const reveal = (rowIndex: number, columnIndex: number) => {
    const element = scroller.current;
    if (!element) return;
    const height = element.clientHeight || FALLBACK.height;
    const width = element.clientWidth || FALLBACK.width;
    if (rowIndex >= 0) {
      const top = rowIndex * rowHeight;
      if (top < element.scrollTop) element.scrollTop = top;
      else if (top + rowHeight > element.scrollTop + height - headerHeight) element.scrollTop = top + rowHeight - (height - headerHeight);
    }
    const left = offsets[columnIndex] ?? 0;
    const right = left + (widths[columnIndex] ?? 0);
    if (left < element.scrollLeft) element.scrollLeft = left;
    else if (right > element.scrollLeft + width) element.scrollLeft = right - width;
    onScroll();
  };

  const resize = (column: TableColumn<Row>, width: number, done: boolean) => {
    const clamped = Math.round(Math.max(column.minWidth ?? MIN_WIDTH, Math.min(column.maxWidth ?? MAX_WIDTH, width)));
    setWidthOverride((now) => (now[column.id] === clamped ? now : { ...now, [column.id]: clamped }));
    if (done) onColumnResize?.(column.id, clamped);
  };

  const focus = selection.focus === null ? null : Math.min(selection.focus, rowCount - 1);
  const pageRows = Math.max(1, Math.floor((view.height - headerHeight) / rowHeight) - 1);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    onGridKeyDown?.(event, focus);
    if (event.defaultPrevented) return;
    const primary = event.ctrlKey || event.metaKey;
    const lastColumnIndex = columns.length - 1;
    const goRow = (to: number) => {
      const index = Math.max(0, Math.min(rowCount - 1, to));
      if (rowCount === 0) return;
      setOnHeader(false);
      select(event.shiftKey ? { kind: "range", index, keep: primary } : primary ? { kind: "focus", index } : { kind: "only", index });
      reveal(index, activeColumn);
    };
    const goColumn = (to: number) => {
      const index = Math.max(0, Math.min(lastColumnIndex, to));
      setActiveColumn(index);
      reveal(onHeader ? HEADER : focus ?? 0, index);
    };
    if (onHeader && event.altKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      const column = columns[activeColumn];
      if (!column || column.resizable === false) return;
      event.preventDefault();
      resize(column, widths[activeColumn]! + (event.key === "ArrowRight" ? 1 : -1) * (event.shiftKey ? 32 : 8), true);
      return;
    }
    const keys: Record<string, () => void> = {
      ArrowDown: () => (onHeader ? goRow(focus ?? 0) : goRow((focus ?? -1) + 1)),
      ArrowUp: () => { if (onHeader) return; if ((focus ?? 0) <= 0 && !event.shiftKey) { setOnHeader(true); reveal(0, activeColumn); } else goRow((focus ?? 0) - 1); },
      PageDown: () => goRow((focus ?? 0) + pageRows),
      PageUp: () => goRow((focus ?? 0) - pageRows),
      ArrowRight: () => goColumn(activeColumn + 1),
      ArrowLeft: () => goColumn(activeColumn - 1),
      Home: () => (primary ? goRow(0) : goColumn(0)),
      End: () => (primary ? goRow(rowCount - 1) : goColumn(lastColumnIndex)),
      " ": () => { if (focus !== null && !onHeader) select(primary ? { kind: "toggle", index: focus } : event.shiftKey ? { kind: "range", index: focus } : { kind: "only", index: focus }); },
      Enter: () => {
        if (onHeader) {
          const column = columns[activeColumn];
          if (column?.sortable && onSortChange) onSortChange(nextSort(sort, column.id, event.shiftKey));
          return;
        }
        const row = focus === null ? undefined : rowAt(focus);
        if (row !== undefined && focus !== null) onRowActivate?.(row, focus);
      },
      a: () => { if (primary) select({ kind: "all", count: rowCount }); },
      Escape: () => { if (selection.keys.size > 0) select({ kind: "none" }); },
    };
    const handler = keys[event.key.length === 1 ? event.key.toLowerCase() : event.key];
    if (!handler) return;
    if (event.key.toLowerCase() === "a" && !primary) return;
    if (event.key === "Escape" && selection.keys.size === 0) return;
    event.preventDefault();
    handler();
  };

  const onRowClick = (event: MouseEvent<HTMLDivElement>, index: number, column: number) => {
    setOnHeader(false);
    setActiveColumn(column);
    const primary = event.ctrlKey || event.metaKey;
    select(event.shiftKey ? { kind: "range", index, keep: primary } : primary ? { kind: "toggle", index } : { kind: "only", index });
  };

  const cellId = (row: number, column: number) => `${id}-r${row}-c${column}`;
  const active = columns.length === 0 ? undefined : onHeader ? cellId(HEADER, activeColumn) : focus === null ? undefined : cellId(focus, activeColumn);

  const leftPad = offsets[firstColumn] ?? 0;
  const rightPad = Math.max(0, totalWidth - (offsets[lastColumn] ?? 0) - (widths[lastColumn] ?? 0));
  const rows: ReactNode[] = [];
  for (let index = firstRow; index <= lastRow; index += 1) {
    const row = rowAt(index);
    const key = row === undefined ? undefined : rowKey(row);
    const selected = key !== undefined && selection.keys.has(key);
    const extra = row === undefined ? {} : rowProps?.(row, index) ?? {};
    rows.push(
      <div
        key={key ?? `pending-${index}`}
        {...extra}
        role="row"
        aria-rowindex={index + 2}
        aria-selected={row === undefined ? undefined : selected}
        aria-busy={row === undefined || undefined}
        className={`studio-table-row${extra.className ? ` ${extra.className}` : ""}`}
        data-focus={focus === index || undefined}
        data-odd={index % 2 === 1 || undefined}
        style={{ ...extra.style, transform: `translateY(${index * rowHeight}px)`, height: rowHeight, width: totalWidth }}
        onDoubleClick={(event) => { extra.onDoubleClick?.(event); if (row !== undefined) onRowActivate?.(row, index); }}
      >
        <div className="studio-table-spacer" style={{ width: leftPad }} aria-hidden="true" />
        {shownColumns.map(({ column, index: columnIndex }) => (
          <div
            key={column.id}
            id={cellId(index, columnIndex)}
            role="gridcell"
            aria-colindex={columnIndex + 1}
            className="studio-table-cell"
            data-align={column.align}
            data-active={(active === cellId(index, columnIndex)) || undefined}
            style={{ width: widths[columnIndex] }}
            onClick={(event) => onRowClick(event, index, columnIndex)}
          >
            {row === undefined ? <span className="studio-skeleton studio-table-skeleton" aria-hidden="true" /> : column.cell(row, index)}
          </div>
        ))}
        <div className="studio-table-spacer" style={{ width: rightPad }} aria-hidden="true" />
      </div>,
    );
  }

  return (
    <div
      ref={scroller}
      role="grid"
      aria-label={label}
      aria-rowcount={rowCount + 1}
      aria-colcount={columns.length}
      aria-multiselectable="true"
      aria-activedescendant={active}
      tabIndex={0}
      className="studio-table"
      data-size={size}
      onScroll={onScroll}
      onKeyDown={onKeyDown}
      onFocus={() => { if (focus === null && rowCount > 0 && !onHeader) select({ kind: "focus", index: 0 }); }}
    >
      <div role="rowgroup" className="studio-table-head" style={{ width: totalWidth, height: headerHeight }}>
        <div role="row" aria-rowindex={1} className="studio-table-row studio-table-header-row" style={{ height: headerHeight, width: totalWidth }}>
          <div className="studio-table-spacer" style={{ width: leftPad }} aria-hidden="true" />
          {shownColumns.map(({ column, index: columnIndex }) => (
            <HeaderCell
              key={column.id}
              id={cellId(HEADER, columnIndex)}
              column={column}
              index={columnIndex}
              width={widths[columnIndex]!}
              sort={sort}
              active={active === cellId(HEADER, columnIndex)}
              onSort={onSortChange ? (add) => { setOnHeader(true); setActiveColumn(columnIndex); onSortChange(nextSort(sort, column.id, add)); } : undefined}
              onResize={(width, done) => resize(column, width, done)}
            />
          ))}
          <div className="studio-table-spacer" style={{ width: rightPad }} aria-hidden="true" />
        </div>
      </div>
      <div role="rowgroup" className="studio-table-body" style={{ height: rowCount * rowHeight, width: totalWidth }}>
        {rows}
      </div>
    </div>
  );
}

interface HeaderCellProps<Row> {
  readonly id: string;
  readonly column: TableColumn<Row>;
  readonly index: number;
  readonly width: number;
  readonly sort: readonly SortKey[];
  readonly active: boolean;
  readonly onSort: ((add: boolean) => void) | undefined;
  readonly onResize: (width: number, done: boolean) => void;
}

function HeaderCell<Row>({ id, column, index, width, sort, active, onSort, onResize }: HeaderCellProps<Row>) {
  const rank = sort.findIndex((key) => key.column === column.id);
  const direction = rank >= 0 ? sort[rank]!.direction : undefined;
  const drag = useRef<{ x: number; width: number } | null>(null);
  const sortable = Boolean(column.sortable && onSort);
  const onPointerDown = (event: PointerEvent<HTMLSpanElement>) => {
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture?.(event.pointerId);
    drag.current = { x: event.clientX, width };
  };
  const onPointerMove = (event: PointerEvent<HTMLSpanElement>) => {
    if (drag.current) onResize(drag.current.width + event.clientX - drag.current.x, false);
  };
  const onPointerUp = (event: PointerEvent<HTMLSpanElement>) => {
    if (!drag.current) return;
    onResize(drag.current.width + event.clientX - drag.current.x, true);
    drag.current = null;
  };
  return (
    <div
      id={id}
      role="columnheader"
      aria-colindex={index + 1}
      aria-sort={rank === 0 ? direction : undefined}
      className="studio-table-header"
      data-align={column.align}
      data-sortable={sortable || undefined}
      data-active={active || undefined}
      data-hint={sortable ? `Sort by ${column.title.toLowerCase()} · Shift+click adds a sort key` : column.title}
      style={{ width }}
      onClick={sortable ? (event) => onSort?.(event.shiftKey) : undefined}
    >
      <span className="studio-table-header-title" aria-label={column.header ? column.title : undefined}>{column.header ?? column.title}</span>
      {direction ? (
        <span className="studio-table-sort" aria-hidden="true">
          <Glyph name={direction === "ascending" ? "sort-up" : "sort-down"} size={12} />
          {rank > 0 || sort.length > 1 ? <span className="studio-table-sort-rank">{rank + 1}</span> : null}
        </span>
      ) : null}
      {rank > 0 ? <span className="studio-sr-only">{`, sorted ${direction}, key ${rank + 1}`}</span> : null}
      {column.resizable === false ? null : (
        <span
          role="separator"
          aria-orientation="vertical"
          aria-label={`Resize ${column.title}`}
          aria-valuenow={width}
          aria-valuemin={column.minWidth ?? MIN_WIDTH}
          aria-valuemax={column.maxWidth ?? MAX_WIDTH}
          className="studio-table-resize"
          data-hint={`Drag to resize ${column.title.toLowerCase()}`}
          onClick={(event) => event.stopPropagation()}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={onPointerUp}
          onPointerCancel={() => { drag.current = null; }}
        />
      )}
    </div>
  );
}
