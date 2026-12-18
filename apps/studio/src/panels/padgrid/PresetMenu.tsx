import { HoldButton, StateBlock } from "@mint-studio/ui";
import { useEffect, useRef, useState } from "react";
import type { PadPreset } from "../../bridge/library";
import { useServices, useStore } from "../../services";
import { usePadActions } from "./clipDrag";
import { PadIcon } from "./PadIcon";
import { Popover } from "./Popover";
import { QUANTIZE_LABEL } from "./padModel";
import { libraryLists, padView } from "./padView";

function PresetRow({ preset, current, onLoaded }: { preset: PadPreset; current: boolean; onLoaded: () => void }) {
  const actions = usePadActions();
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(preset.name);
  const commit = () => {
    const next = name.trim();
    setRenaming(false);
    if (next && next !== preset.name) void actions.renamePreset(preset, next);
    else setName(preset.name);
  };
  return (
    <li className="pad-preset" data-current={current || undefined}>
      {renaming ? (
        <input
          className="studio-input pad-preset-name-input"
          aria-label={`New name for ${preset.name}`}
          value={name}
          maxLength={128}
          autoFocus
          onChange={(event) => setName(event.target.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") commit();
            if (event.key === "Escape") {
              event.stopPropagation();
              setName(preset.name);
              setRenaming(false);
            }
          }}
        />
      ) : (
        <button type="button" className="pad-preset-load" onClick={() => void actions.loadPreset(preset).then(onLoaded)} aria-label={`Load ${preset.name}`}>
          <span className="pad-preset-name">{preset.name}</span>
          <span className="pad-preset-meta">{preset.pads.length} pads · {QUANTIZE_LABEL[preset.quantize]}{current ? " · loaded" : ""}</span>
        </button>
      )}
      <button type="button" className="pad-tool" aria-label={`Rename ${preset.name}`} onClick={() => setRenaming(true)}>Rename</button>
      <HoldButton required className="pad-tool pad-tool-danger" aria-label={`Delete ${preset.name}`} onConfirm={() => void actions.deletePreset(preset)}>Delete</HoldButton>
    </li>
  );
}

/** Pad presets (Studio): load, save the grid as a new preset or over the loaded one, rename and delete, from the library's `pads_*`. */
export function PresetMenu() {
  const { studio, library } = useServices();
  const actions = usePadActions();
  const list = libraryLists(library).presets;
  const presets = useStore(list.state, (state) => state);
  const current = useStore(padView(studio), (state) => state.preset);
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const trigger = useRef<HTMLButtonElement>(null);
  useEffect(() => (open ? list.use() : undefined), [list, open]);
  const currentPreset = presets.state === "ready" ? presets.value.find((one) => one.uid === current) ?? null : null;
  const close = () => setOpen(false);

  const save = async () => {
    const next = name.trim();
    if (!next) return;
    if (await actions.savePreset(next)) setName("");
  };

  const body = () => {
    if (presets.state === "pending") return <div className="pad-preset-skeleton" role="status" aria-label="Loading presets">{[0, 1, 2].map((at) => <span key={at} className="studio-skeleton studio-skeleton-line" />)}</div>;
    if (presets.state === "failed") {
      return (
        <StateBlock kind="failed" title="Pad presets could not be read" detail={`Library: ${presets.message}`}>
          <button type="button" className="studio-button" onClick={() => void list.reload()}>Retry</button>
        </StateBlock>
      );
    }
    if (presets.value.length === 0) return <StateBlock kind="empty" title="No presets yet" detail="Load clips onto pads, then save the grid as a preset below." />;
    return (
      <ul className="pad-presets">
        {presets.value.map((preset) => <PresetRow key={preset.uid} preset={preset} current={preset.uid === current} onLoaded={close} />)}
      </ul>
    );
  };

  return (
    <div className="pad-menu">
      <button ref={trigger} type="button" className="pad-tool" aria-label="Pad presets" aria-expanded={open} aria-haspopup="true" onClick={() => setOpen(!open)} data-hint="Pad presets: load, save, rename, delete">
        <PadIcon name="presets" size={16} />
        <span>Presets</span>
      </button>
      {open ? (
        <Popover label="Pad presets" onClose={close} returnFocus={trigger} className="pad-presets-popover">
          <p className="pad-popover-title">Pad presets</p>
          {body()}
          <form className="pad-preset-save" onSubmit={(event) => { event.preventDefault(); void save(); }}>
            <input className="studio-input" aria-label="New preset name" placeholder="Save grid as…" value={name} maxLength={128} onChange={(event) => setName(event.target.value)} />
            <button type="submit" className="studio-button" disabled={!name.trim()}>Save</button>
            {currentPreset ? (
              <button type="button" className="studio-button" onClick={() => void actions.savePreset(currentPreset.name, currentPreset.uid)} aria-label={`Update ${currentPreset.name} with the grid`}>Update</button>
            ) : null}
          </form>
        </Popover>
      ) : null}
    </div>
  );
}
