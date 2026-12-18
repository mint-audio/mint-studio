import { HoldButton } from "@mint-studio/ui";
import { useEffect, useRef, useState, type FormEvent } from "react";
import type { EditList, Uid } from "../../bridge/library";
import type { Versions } from "./useEditorData";

export interface VersionsBarProps {
  readonly versions: Versions;
  readonly open: Uid | null;
  readonly unsaved: boolean;
  /** The working regions play the whole track once, start to end: Save and Save as are off, there is nothing to keep. */
  readonly noChanges: boolean;
  /** Beats per bar of the current grid, to flag versions cut on another. */
  readonly perBar: number;
  readonly busy: boolean;
  readonly onOpen: (uid: Uid | null) => void;
  readonly onSave: () => void;
  readonly onSaveAs: (name: string) => void;
  readonly onRename: (name: string) => void;
  readonly onDelete: () => void;
  readonly onRetry: () => void;
}

type Naming = { readonly mode: "save-as" | "rename"; readonly name: string } | null;

const MAX_NAME = 64;

/** Named versions of the track (`edits_list`): open, save, save as, rename, delete, and Original (no edit list). */
export function VersionsBar({ versions, open, unsaved, noChanges, perBar, busy, onOpen, onSave, onSaveAs, onRename, onDelete, onRetry }: VersionsBarProps) {
  const [naming, setNaming] = useState<Naming>(null);
  const nameField = useRef<HTMLInputElement | null>(null);
  const namingMode = naming?.mode ?? null;
  // The suggested name is selected when the field opens, so typing replaces it.
  useEffect(() => {
    if (namingMode === null) return;
    nameField.current?.focus();
    nameField.current?.select();
  }, [namingMode]);
  if (versions.state === "pending") {
    return <div className="editor-versions" role="status" aria-label="Loading versions"><span className="studio-skeleton editor-versions-skeleton" aria-hidden="true" /></div>;
  }
  if (versions.state === "failed") {
    return (
      <div className="editor-versions editor-versions-failed" role="alert">
        <span>Versions could not be read: {versions.message}</span>
        <button type="button" className="studio-button" onClick={onRetry}>Retry</button>
      </div>
    );
  }
  const list = versions.list;
  const current: EditList | undefined = list.find((one) => one.uid === open);
  if (naming) {
    const name = naming.name.trim();
    const taken = list.some((one) => one.name === name && one.uid !== (naming.mode === "rename" ? open : null));
    const submit = (event: FormEvent) => {
      event.preventDefault();
      if (!name || taken) return;
      if (naming.mode === "save-as") onSaveAs(name);
      else onRename(name);
      setNaming(null);
    };
    return (
      <form className="editor-versions" onSubmit={submit} onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); setNaming(null); } }}>
        <label className="editor-versions-name">
          <span>{naming.mode === "save-as" ? "Save as" : "Rename to"}</span>
          <input
            className="studio-input"
            ref={nameField}
            value={naming.name}
            maxLength={MAX_NAME}
            aria-invalid={taken || undefined}
            aria-describedby={taken ? "editor-name-taken" : undefined}
            onChange={(event) => setNaming({ ...naming, name: event.target.value })}
          />
        </label>
        {taken ? <span id="editor-name-taken" className="editor-versions-note">A version has that name</span> : null}
        <button type="submit" className="studio-button studio-button-primary" disabled={!name || taken || busy}>{naming.mode === "save-as" ? "Save" : "Rename"}</button>
        <button type="button" className="studio-button studio-button-ghost" onClick={() => setNaming(null)}>Cancel</button>
      </form>
    );
  }
  const suggested = () => {
    const base = current ? `${current.name} copy` : "Edit";
    let name = base;
    for (let at = 2; list.some((one) => one.name === name); at += 1) name = `${base} ${at}`;
    return name.slice(0, MAX_NAME);
  };
  return (
    <div className="editor-versions">
      <label className="editor-versions-pick">
        <span className="visually-hidden">Version</span>
        <select className="studio-input" value={open ?? ""} onChange={(event) => onOpen(event.target.value === "" ? null : event.target.value)}>
          <option value="">Original (no edits)</option>
          {list.map((one) => (
            <option key={one.uid} value={one.uid}>{one.name}{one.beats_per_bar !== perBar ? " (grid changed)" : ""}</option>
          ))}
        </select>
      </label>
      {current && current.beats_per_bar !== perBar ? (
        <span className="studio-badge editor-badge-warn" title={`Cut on a grid of ${current.beats_per_bar} beats per bar; the grid now has ${perBar}.`}>Grid changed since this edit</span>
      ) : null}
      {unsaved && !noChanges ? <span className="studio-badge editor-badge-unsaved">Unsaved</span> : null}
      {noChanges && unsaved ? <span id="editor-no-changes" className="studio-badge editor-badge-muted" title="The regions play the whole track once, start to end: nothing to save">Same as the original</span> : null}
      <button
        type="button"
        className="studio-button"
        disabled={!current || !unsaved || noChanges || busy}
        onClick={onSave}
        aria-keyshortcuts="Control+S"
        title={noChanges ? "Nothing changed from the original: the regions play the whole track once" : "Save the open version (Ctrl+S)"}
      >
        Save
      </button>
      <button
        type="button"
        className="studio-button"
        disabled={noChanges || busy}
        onClick={() => setNaming({ mode: "save-as", name: suggested() })}
        aria-describedby={noChanges && unsaved ? "editor-no-changes" : undefined}
        title={noChanges ? "Nothing changed from the original: edit the track first" : "Save the regions as a new version"}
      >
        Save as…
      </button>
      <button type="button" className="studio-button studio-button-ghost" disabled={!current || busy} onClick={() => current && setNaming({ mode: "rename", name: current.name })}>Rename</button>
      <HoldButton required className="studio-button studio-button-ghost studio-button-danger" disabled={!current || busy} onConfirm={onDelete} aria-label={current ? `Delete version ${current.name}` : "Delete version"} title="Hold to delete the open version">
        Delete
      </HoldButton>
    </div>
  );
}
