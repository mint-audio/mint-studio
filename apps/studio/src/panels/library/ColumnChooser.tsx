import { SegmentedControl } from "@mint-studio/ui";
import type { KeyboardEvent } from "react";
import { COLUMNS, DEFAULT_COLUMNS, columnSpec, type ColumnState } from "./columns";
import type { KeyNotation } from "./keys";

/**
 * Studio's column chooser: which columns show, their order, and the key notation (DESIGN.md, Library: rows). Focus starts on the first
 * column it can change; ↑/↓ move between the columns, Space shows or hides one, Alt+↑/↓ moves a shown column earlier or later.
 */
export function ColumnChooser({ columns, notation, onColumns, onNotation }: {
  columns: readonly ColumnState[]; notation: KeyNotation; onColumns: (columns: readonly ColumnState[]) => void; onNotation: (notation: KeyNotation) => void;
}) {
  const shown = new Set(columns.map((column) => column.id));
  const move = (at: number, by: number) => {
    const to = at + by;
    if (to < 0 || to >= columns.length) return;
    const next = [...columns];
    [next[at], next[to]] = [next[to]!, next[at]!];
    onColumns(next);
  };
  const hidden = COLUMNS.filter((spec) => !shown.has(spec.id));

  const onListKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const boxes = [...event.currentTarget.querySelectorAll<HTMLInputElement>("input[type=checkbox]:not(:disabled)")];
    const at = boxes.indexOf(document.activeElement as HTMLInputElement);
    if (at < 0) return;
    event.preventDefault();
    const by = event.key === "ArrowDown" ? 1 : -1;
    if (event.altKey) {
      const id = boxes[at]!.dataset.column;
      const index = columns.findIndex((column) => column.id === id);
      if (index >= 0) move(index, by);
      return;
    }
    boxes[Math.max(0, Math.min(boxes.length - 1, at + by))]?.focus();
  };

  return (
    <div className="lib-columns">
      <div className="lib-columns-lists" onKeyDown={onListKey}>
        <fieldset className="lib-columns-group">
          <legend className="section-label">Shown, in order</legend>
          <ol className="lib-columns-list">
            {columns.map((column, at) => {
              const spec = columnSpec(column.id);
              return (
                <li key={column.id} className="lib-columns-item">
                  <label className="lib-check">
                    <input type="checkbox" checked disabled={spec.fixed} data-column={column.id} aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
                      aria-description={spec.fixed ? undefined : "Alt+Up or Alt+Down moves it"} onChange={() => onColumns(columns.filter((one) => one.id !== column.id))} />
                    <span>{spec.label}</span>
                  </label>
                  <button type="button" tabIndex={-1} className="studio-button studio-button-ghost" aria-label={`Move ${spec.label} earlier`} disabled={at === 0} onClick={() => move(at, -1)}>↑</button>
                  <button type="button" tabIndex={-1} className="studio-button studio-button-ghost" aria-label={`Move ${spec.label} later`} disabled={at === columns.length - 1} onClick={() => move(at, 1)}>↓</button>
                </li>
              );
            })}
          </ol>
        </fieldset>
        {hidden.length > 0 ? (
          <fieldset className="lib-columns-group">
            <legend className="section-label">Hidden</legend>
            <ul className="lib-columns-list">
              {hidden.map((spec) => (
                <li key={spec.id} className="lib-columns-item">
                  <label className="lib-check">
                    <input type="checkbox" checked={false} data-column={spec.id} onChange={() => onColumns([...columns, { id: spec.id, width: spec.width }])} />
                    <span>{spec.label}</span>
                  </label>
                </li>
              ))}
            </ul>
          </fieldset>
        ) : null}
      </div>
      <fieldset className="lib-columns-group">
        <legend className="section-label">Key notation</legend>
        <SegmentedControl label="Key notation" block value={notation} onChange={onNotation}
          options={[{ value: "camelot", label: "Camelot (8A)" }, { value: "musical", label: "Musical (Am)" }]} />
      </fieldset>
      <button type="button" className="studio-button" onClick={() => onColumns(DEFAULT_COLUMNS)}>Reset columns</button>
    </div>
  );
}
