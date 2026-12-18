import { useId, useMemo, useState, type KeyboardEvent } from "react";
import { DECK_LETTER } from "../../components/format";
import { concretePath, groupOf, pathWords, placeholdersOf, placeholderValues, searchControls, type CatalogControl } from "./controlCatalog";

const PLACEHOLDER_LABEL: Readonly<Record<string, string>> = {
  deck: "Deck", stem: "Stem", band: "Band", slot: "Effect slot", param: "Parameter", index: "Number", saved: "Saved loop", row: "Row", column: "Column",
  master_slot: "Master slot",
};
const valueLabel = (name: string, value: string) => (name === "deck" ? `Deck ${DECK_LETTER[Number(value)] ?? value}` : value);

export interface ControlPickerProps {
  /** The concrete path chosen so far, or null. */
  readonly onChange: (path: string | null) => void;
}

/**
 * The catalog browser for learn targets (docs/controller-mapping.md, Learn): a search over the writable control paths (a combobox over
 * a listbox, arrows and Enter), then one choice per placeholder (deck, stem, …), and the concrete path in words.
 */
export function ControlPicker({ onChange }: ControlPickerProps) {
  const id = useId();
  const [text, setText] = useState("");
  const [active, setActive] = useState(0);
  const [template, setTemplate] = useState<CatalogControl | null>(null);
  const [values, setValues] = useState<Record<string, string>>({});
  const found = useMemo(() => searchControls(text).slice(0, 60), [text]);
  const shown = Math.min(active, Math.max(0, found.length - 1));

  const choose = (control: CatalogControl) => {
    setTemplate(control);
    setValues({});
    onChange(concretePath(control.path, {}));
  };
  const setValue = (name: string, value: string) => {
    const next = { ...values, [name]: value };
    setValues(next);
    if (template) onChange(concretePath(template.path, next));
  };
  const onKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive(Math.max(0, Math.min(found.length - 1, shown + step)));
    } else if (event.key === "Enter" && found[shown]) {
      event.preventDefault();
      choose(found[shown]!);
    }
  };

  const listId = `${id}-list`;
  const path = template ? concretePath(template.path, values) : null;
  return (
    <div className="control-picker">
      <label className="field">
        <span>Control to bind</span>
        <input
          className="studio-input" type="search" role="combobox" aria-expanded="true" aria-controls={listId} aria-autocomplete="list"
          aria-activedescendant={found[shown] ? `${id}-${shown}` : undefined} placeholder="Search: play, filter, hot cue…" value={text}
          onChange={(event) => { setText(event.target.value); setActive(0); }} onKeyDown={onKey}
        />
      </label>
      <ul className="control-picker-list" role="listbox" id={listId} aria-label="Controls">
        {found.length === 0 ? <li className="control-picker-none" role="presentation">No control matches “{text}”.</li> : null}
        {found.map((control, at) => (
          <li
            key={control.path} id={`${id}-${at}`} role="option" aria-selected={template?.path === control.path} data-active={at === shown || undefined}
            onMouseDown={(event) => event.preventDefault()} onClick={() => { setActive(at); choose(control); }}
          >
            <span className="control-picker-path">{control.path}</span>
            <span className="control-picker-group">{groupOf(control.path)}</span>
            <span className="control-picker-desc">{control.description}</span>
          </li>
        ))}
      </ul>
      {template ? (
        <div className="control-picker-chosen">
          {placeholdersOf(template.path).length > 0 ? (
            <div className="settings-form-row">
              {placeholdersOf(template.path).map((name) => (
                <label key={name} className="field">
                  <span>{PLACEHOLDER_LABEL[name] ?? name}</span>
                  <select className="studio-input" value={values[name] ?? placeholderValues(name)[0]} onChange={(event) => setValue(name, event.target.value)}>
                    {placeholderValues(name).map((value) => <option key={value} value={value}>{valueLabel(name, value)}</option>)}
                  </select>
                </label>
              ))}
            </div>
          ) : null}
          <p className="settings-line" aria-live="polite">Binds to <strong>{pathWords(path!)}</strong> <code className="settings-code">{path}</code></p>
        </div>
      ) : null}
    </div>
  );
}
