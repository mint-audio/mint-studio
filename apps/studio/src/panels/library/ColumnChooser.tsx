import { COLUMNS, DEFAULT_COLUMNS, columnSpec, type ColumnState } from "./columns";
import type { KeyNotation } from "./keys";

/** Studio's column chooser: which columns show, their order (up and down), and the key notation (DESIGN.md, Library: rows). */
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
  return (
    <div className="lib-columns">
      <fieldset className="lib-columns-group">
        <legend className="section-label">Key notation</legend>
        <div className="lib-seg" role="radiogroup" aria-label="Key notation">
          {(["camelot", "musical"] as const).map((one) => (
            <button key={one} type="button" role="radio" aria-checked={notation === one} className="lib-seg-item" onClick={() => onNotation(one)}>
              {one === "camelot" ? "Camelot (8A)" : "Musical (Am)"}
            </button>
          ))}
        </div>
      </fieldset>
      <fieldset className="lib-columns-group">
        <legend className="section-label">Shown, in order</legend>
        <ol className="lib-columns-list">
          {columns.map((column, at) => {
            const spec = columnSpec(column.id);
            return (
              <li key={column.id} className="lib-columns-item">
                <label className="lib-check">
                  <input type="checkbox" checked disabled={spec.fixed} onChange={() => onColumns(columns.filter((one) => one.id !== column.id))} />
                  <span>{spec.label}</span>
                </label>
                <button type="button" className="studio-button studio-button-ghost" aria-label={`Move ${spec.label} left`} disabled={at === 0} onClick={() => move(at, -1)}>↑</button>
                <button type="button" className="studio-button studio-button-ghost" aria-label={`Move ${spec.label} right`} disabled={at === columns.length - 1} onClick={() => move(at, 1)}>↓</button>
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
                  <input type="checkbox" checked={false} onChange={() => onColumns([...columns, { id: spec.id, width: spec.width }])} />
                  <span>{spec.label}</span>
                </label>
              </li>
            ))}
          </ul>
        </fieldset>
      ) : null}
      <button type="button" className="studio-button" onClick={() => onColumns(DEFAULT_COLUMNS)}>Reset columns</button>
    </div>
  );
}
