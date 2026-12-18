import { useState } from "react";
import type { Uid } from "../bridge/library";
import { Icon } from "../components/Icon";
import { setControllerFor } from "../panels/set/setStore";
import { useServices, useStore, type Services } from "../services";
import type { ParamField } from "./paletteModel";

/** The set open in the Set panel, once it is a library set (saved or opened); null before. */
export function openSetOf(services: Services): { readonly uid: Uid; readonly name: string } | null {
  const { saved, name } = setControllerFor(services).state.get();
  return saved ? { uid: saved.uid, name: name || "Untitled set" } : null;
}

/** A set argument: always the open set, named, or what to do to have one. */
export function SetField({ label }: { label: string }) {
  const services = useServices();
  const set = useStore(setControllerFor(services).state, (state) => (state.saved ? state.name || "Untitled set" : null));
  return (
    <div className="palette-field">
      <span className="palette-field-label">{label}</span>
      <span className="palette-selection" data-missing={set === null || undefined}>{set === null ? "Save or open a set in the Set panel first" : `The open set, “${set}”`}</span>
    </div>
  );
}

const PICK_TITLES = { folder: "Choose a folder or drive", file: "Choose a file", save: "Save as" } as const;

/** A path argument: the system picker, never a bare text box; shows the chosen path and lets it be changed. */
export function PathField({ field, label, value, onChange }: {
  field: Extract<ParamField, { kind: "path" }>; label: string; value: unknown; onChange: (value: unknown) => void;
}) {
  const { system } = useServices();
  const [problem, setProblem] = useState<string | null>(null);
  const path = typeof value === "string" ? value : null;
  const pick = async () => {
    setProblem(null);
    try {
      const title = PICK_TITLES[field.pick];
      const chosen = field.pick === "folder" ? await system.pickFolder({ title })
        : field.pick === "file" ? await system.pickFile({ title })
        : await system.pickSaveFile({ title, defaultName: field.defaultName });
      if (chosen) onChange(chosen);
    } catch (error) {
      setProblem(error instanceof Error ? error.message : String(error));
    }
  };
  return (
    <div className="palette-field">
      <span className="palette-field-label">{label}</span>
      <div className="palette-path">
        <Icon name="folder" size={14} />
        <span className="palette-selection" data-missing={path === null || undefined} title={path ?? undefined}>{path ?? "Nothing chosen"}</span>
        <button type="button" className="studio-button" aria-label={`${path ? "Change" : "Choose"} ${label.toLowerCase()}`} onClick={() => void pick()}>{path ? "Change…" : "Choose…"}</button>
      </div>
      {problem ? <span className="palette-why" role="alert">The picker failed: {problem}</span> : null}
    </div>
  );
}
