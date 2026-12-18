import { Fragment, useMemo, useState, type KeyboardEvent } from "react";
import { bindingLabel, isMac } from "../../commands/keymap";
import { REGISTRY } from "../../commands/registry";
import { useServices, useStore } from "../../services";
import { addedId, bindingRows, canAddKey, captureKey, chordLabel, conflictsWith, type BindingRow, type KeyChord } from "./keys";
import { preferencesFor } from "./preferences";

const GROUP: Readonly<Record<string, string>> = {
  deck: "Decks", mixer: "Mixer", clock: "Master clock", clip: "Pad grid", row: "Pad grid", column: "Pad grid", grid: "Pad grid", fx: "Effects", view: "Workspace",
  app: "App", library: "Library", crate: "Library", track: "Library", analysis: "Library", stems: "Stems", export: "Export", set: "Set", automix: "Set",
};
const groupOf = (id: string) => GROUP[id.split(".")[0]!] ?? "Other";

/** What a row does, with its fixed params (`Play / pause · Deck A`). */
const labelOf = (row: BindingRow): string => (row.shortcut ? bindingLabel({ spec: row.spec, shortcut: row.shortcut }) : row.spec.label);

/** A row listening for its new key, or a captured key waiting for "Use it here" because another command has it. */
type Editing =
  | { readonly id: string; readonly spec: BindingRow["spec"]; readonly phase: "listen"; readonly note: string | null }
  | { readonly id: string; readonly spec: BindingRow["spec"]; readonly phase: "conflict"; readonly chord: KeyChord; readonly others: readonly BindingRow[] };

/**
 * Keyboard settings (DESIGN.md, Accessibility and keyboard): every registry key, changed by pressing the new one, with conflict detection
 * per workspace; kept in the profile's preferences. The help sheet and palette read the same bindings.
 */
export function Keyboard() {
  const services = useServices();
  const preferences = preferencesFor(services);
  const keys = useStore(preferences.state, (state) => state.preferences.keys);
  const problem = useStore(preferences.state, (state) => state.problem);
  const [text, setText] = useState("");
  const [editing, setEditing] = useState<Editing | null>(null);
  const [adding, setAdding] = useState("");
  const mac = isMac();
  const rows = useMemo(() => bindingRows(keys), [keys]);
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = rows.filter((row) => {
    const hay = `${labelOf(row)} ${row.spec.id} ${row.chord ? chordLabel(row.chord, mac) : "none"} ${groupOf(row.spec.id)}`.toLowerCase();
    return words.every((word) => hay.includes(word));
  });
  const changed = rows.filter((row) => row.changed).length;
  // A command getting its first key shows as a row at the top while it listens.
  const fresh: BindingRow | null = editing && !rows.some((row) => row.id === editing.id) ? { id: editing.id, spec: editing.spec, chord: null, changed: false } : null;
  const listed = fresh ? [fresh, ...shown] : shown;
  const addable = useMemo(() => REGISTRY.commands.filter((spec) => canAddKey(spec) && keys[addedId(spec)] === undefined), [keys]);

  const save = (change: Record<string, KeyChord | null | undefined>) => void preferences.update((current) => {
    const next: Record<string, KeyChord | null> = { ...current.keys };
    for (const [id, chord] of Object.entries(change)) {
      if (chord === undefined) delete next[id];
      else next[id] = chord;
    }
    return { ...current, keys: next };
  });

  const onCapture = (event: KeyboardEvent<HTMLButtonElement>, row: Editing) => {
    event.preventDefault();
    event.stopPropagation();
    const result = captureKey(event.nativeEvent, mac);
    if (result.kind === "wait") return;
    if (result.kind === "cancel") return setEditing(null);
    if (result.kind === "refused") return setEditing({ ...row, phase: "listen", note: result.reason });
    const others = conflictsWith(rows, row.id, row.spec, result.chord);
    if (others.length > 0) return setEditing({ id: row.id, spec: row.spec, phase: "conflict", chord: result.chord, others });
    save({ [row.id]: result.chord });
    setEditing(null);
  };

  const resetOne = (row: BindingRow) => save({ [row.id]: undefined });

  return (
    <div className="settings-stack">
      {problem ? <p className="settings-line" role="alert"><span className="settings-error">{problem}</span></p> : null}
      <div className="settings-toolbar">
        <label className="field field-grow">
          <span className="visually-hidden">Find a shortcut</span>
          <input className="studio-input" type="search" placeholder="Find a command or key" value={text} onChange={(event) => setText(event.target.value)} />
        </label>
        <button type="button" className="studio-button" disabled={changed === 0} onClick={() => void preferences.update((current) => ({ ...current, keys: {} }))}>
          Reset all{changed > 0 ? ` (${changed})` : ""}
        </button>
      </div>
      <p className="settings-line settings-dim">Click a key and press the new one. Esc cancels. Keys need Ctrl, Alt or an F key to work while a text field has focus.</p>
      {listed.length === 0 ? <p className="settings-line settings-dim" role="status">No command or key matches “{text}”.</p> : (
        <table className="settings-keys">
          <caption className="visually-hidden">Keyboard shortcuts</caption>
          <colgroup><col /><col className="settings-keys-key" /><col className="settings-keys-act" /></colgroup>
          <thead><tr><th scope="col">Command</th><th scope="col">Key</th><th scope="col"><span className="visually-hidden">Actions</span></th></tr></thead>
          <tbody>
            {listed.map((row) => {
              const label = labelOf(row);
              const edit = editing?.id === row.id ? editing : null;
              return (
                <Fragment key={row.id}>
                  <tr data-changed={row.changed || undefined}>
                    <th scope="row">
                      <span className="settings-key-label" title={label}>{label}</span>
                      <span className="settings-key-group">{groupOf(row.spec.id)}{row.spec.workspaces.length === 1 ? ` · ${row.spec.workspaces[0] === "studio" ? "Studio" : "Booth"} only` : ""}</span>
                    </th>
                    <td>
                      {edit?.phase === "listen" ? (
                        <button
                          type="button" className="settings-key settings-key-listening" autoFocus aria-label={`Press the new key for ${label}`}
                          onKeyDown={(event) => onCapture(event, edit)} onBlur={() => setEditing(null)}
                        >
                          Press a key…
                        </button>
                      ) : (
                        <button
                          type="button" className="settings-key" aria-label={`${label}: ${row.chord ? chordLabel(row.chord, mac) : "no key"}. Change`}
                          onClick={() => setEditing({ id: row.id, spec: row.spec, phase: "listen", note: null })}
                        >
                          {row.chord ? <kbd>{chordLabel(row.chord, mac)}</kbd> : <span className="settings-dim">None</span>}
                          {row.changed ? <span className="settings-key-changed">changed</span> : null}
                        </button>
                      )}
                      {edit?.phase === "listen" && edit.note ? <p className="settings-key-note" role="alert">{edit.note}</p> : null}
                    </td>
                    <td className="settings-key-actions">
                      {row.changed ? (
                        <button type="button" className="settings-key-act" aria-label={`Reset the key of ${label}`} title={row.shortcut ? "Back to the default key" : "Remove this key"} onClick={() => resetOne(row)}>↺</button>
                      ) : null}
                      {row.chord && row.shortcut ? (
                        <button type="button" className="settings-key-act" aria-label={`Remove the key of ${label}`} title="Remove this key" onClick={() => save({ [row.id]: null })}>×</button>
                      ) : null}
                    </td>
                  </tr>
                  {edit?.phase === "conflict" ? (
                    <tr className="settings-key-conflict-row">
                      <td colSpan={3}>
                        <div className="settings-key-conflict" role="alert">
                          <p>
                            <kbd>{chordLabel(edit.chord, mac)}</kbd> already runs {edit.others.map(labelOf).join(", ")}.
                          </p>
                          <div className="settings-actions">
                            <button type="button" className="studio-button studio-button-primary" onClick={() => {
                              save({ [edit.id]: edit.chord, ...Object.fromEntries(edit.others.map((other) => [other.id, null])) });
                              setEditing(null);
                            }}>Use it here, unbind there</button>
                            <button type="button" className="studio-button" onClick={() => setEditing(null)}>Cancel</button>
                          </div>
                        </div>
                      </td>
                    </tr>
                  ) : null}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      )}
      <form className="settings-toolbar" onSubmit={(event) => {
        event.preventDefault();
        const spec = addable.find((one) => one.id === adding);
        if (!spec) return;
        setEditing({ id: addedId(spec), spec, phase: "listen", note: null });
        setAdding("");
      }}>
        <label className="field field-grow">
          <span>Give a command a key</span>
          <select className="studio-input" value={adding} onChange={(event) => setAdding(event.target.value)}>
            <option value="">Choose a command…</option>
            {addable.map((spec) => <option key={spec.id} value={spec.id}>{groupOf(spec.id)}: {spec.label}</option>)}
          </select>
        </label>
        <button type="submit" className="studio-button" disabled={!adding}>Add</button>
      </form>
    </div>
  );
}
