import { Knob, SegmentedControl } from "@mint-studio/ui";
import { useEffect, useRef, useState } from "react";
import { TRACK_COLOURS, type TrackColour } from "../../bridge/library";
import { useServices, useStore, useStudio } from "../../services";
import { padKey } from "../../state/pads";
import { useWorkspaceMode } from "../../workspace/useProfile";
import { usePadActions } from "./clipDrag";
import { Popover } from "./Popover";
import { isBusy, LAUNCH_MODES, MODE_LABEL, type PadAt } from "./padModel";
import { libraryLists } from "./padView";

const COLOUR_NAME: Readonly<Record<TrackColour, string>> = {
  pink: "Pink", red: "Red", orange: "Orange", yellow: "Yellow", green: "Green", aqua: "Aqua", blue: "Blue", purple: "Purple",
};

const formatDb = (db: number) => `${db > 0 ? "+" : db < 0 ? "−" : ""}${Math.abs(db).toFixed(1)} dB`;
const GAIN_COMMIT_MS = 250;

/**
 * Per-pad settings (Studio): name, colour, launch mode, follow tempo and gain. Name, colour and gain are the library clip's (`clip.update`);
 * mode and follow tempo load the pad again, so they wait while it is queued or playing (`pad_busy`).
 */
export function PadSettings({ pad, focusName, returnFocus, onClose }: { pad: PadAt; focusName: boolean; returnFocus: () => HTMLElement | null; onClose: () => void }) {
  const { library } = useServices();
  const actions = usePadActions();
  const cell = useStudio((state) => state.pads[padKey(pad.row, pad.column)]);
  const clips = useStore(libraryLists(library).clips.state, (state) => state);
  const clip = clips.state === "ready" && cell.clip ? clips.value.find((one) => one.uid === cell.clip) ?? null : null;
  const [name, setName] = useState(clip?.name ?? "");
  const [gain, setGain] = useState(clip?.gain_db ?? 0);
  const nameField = useRef<HTMLInputElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const modeChoice = useRef<HTMLDivElement>(null);
  const gainTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const busy = isBusy(cell);
  const booth = useWorkspaceMode() === "booth";
  const busyReason = busy ? "Stop the pad to change this" : undefined;

  useEffect(() => {
    if (focusName) nameField.current?.focus();
    else (modeChoice.current?.querySelector<HTMLElement>("[tabindex=\"0\"]") ?? closeButton.current)?.focus();
  }, [focusName]);
  useEffect(() => setName(clip?.name ?? ""), [clip?.name]);
  useEffect(() => setGain(clip?.gain_db ?? 0), [clip?.gain_db]);
  useEffect(() => () => {
    if (gainTimer.current) clearTimeout(gainTimer.current);
  }, []);
  useEffect(() => {
    if (cell.state === "empty") onClose();
  }, [cell.state, onClose]);

  const title = `Row ${pad.row}, column ${pad.column}`;
  if (!clip) {
    return (
      <Popover label={`Settings for ${title}`} onClose={onClose} returnFocus={returnFocus} className="pad-settings">
        <p className="pad-popover-title">{title}</p>
        <p className="pad-settings-note" role="status">
          {clips.state === "pending" ? "Reading the clip from the library…" : "This pad's clip is not in the library, so it has no settings to keep. Drop a library clip on it."}
        </p>
        <button ref={closeButton} type="button" className="studio-button" onClick={onClose}>Close</button>
      </Popover>
    );
  }

  const commitName = () => {
    const next = name.trim();
    if (next && next !== clip.name) void actions.updateClip(clip.uid, { name: next });
    else setName(clip.name);
  };

  return (
    <Popover label={`Settings for ${title}`} onClose={onClose} returnFocus={returnFocus} className="pad-settings">
      <p className="pad-popover-title">{title}</p>
      <label className="field">
        Name
        <input
          ref={nameField}
          className="studio-input"
          value={name}
          maxLength={128}
          onChange={(event) => setName(event.target.value)}
          onBlur={commitName}
          onKeyDown={(event) => {
            if (event.key === "Enter") commitName();
          }}
        />
      </label>
      <fieldset className="pad-settings-group">
        <legend>Colour</legend>
        <div className="pad-swatches" role="radiogroup" aria-label="Colour">
          <button
            type="button"
            role="radio"
            className="pad-swatch"
            aria-checked={clip.colour === null}
            aria-label="No colour"
            title="No colour"
            onClick={() => void actions.updateClip(clip.uid, { colour: null })}
          />
          {TRACK_COLOURS.map((colour) => (
            <button
              key={colour}
              type="button"
              role="radio"
              className="pad-swatch"
              data-colour={colour}
              aria-checked={clip.colour === colour}
              aria-label={COLOUR_NAME[colour]}
              title={COLOUR_NAME[colour]}
              onClick={() => void actions.updateClip(clip.uid, { colour })}
            />
          ))}
        </div>
      </fieldset>
      <fieldset className="pad-settings-group" disabled={busy}>
        <legend>Launch mode{busy ? <span className="pad-settings-why"> · {busyReason}</span> : null}</legend>
        <SegmentedControl
          ref={modeChoice}
          label="Launch mode"
          size={booth ? "booth" : "compact"}
          block
          disabled={busy}
          value={cell.mode}
          onChange={(mode) => void actions.setMode(pad, mode, clip)}
          options={LAUNCH_MODES.map((mode) => ({ value: mode, label: MODE_LABEL[mode], ...(busyReason ? { disabledReason: busyReason } : {}) }))}
        />
      </fieldset>
      <div className="pad-settings-row">
        <label className="pad-check">
          <input
            type="checkbox"
            checked={cell.followTempo !== false}
            disabled={busy}
            onChange={(event) => void actions.setFollowTempo(pad, clip, event.target.checked)}
          />
          Follow tempo
        </label>
        <div className="pad-settings-gain">
          <Knob
            label={`Gain of ${clip.name}`}
            caption="Gain"
            value={gain}
            min={-24}
            max={24}
            defaultValue={0}
            step={0.5}
            valueText={formatDb(gain)}
            disabled={busy}
            size="sm"
            bipolar
            onChange={(value) => {
              setGain(value);
              if (gainTimer.current) clearTimeout(gainTimer.current);
              gainTimer.current = setTimeout(() => void actions.setGain(pad, clip.uid, value), GAIN_COMMIT_MS);
            }}
          />
          <span className="pad-settings-value">{formatDb(gain)}</span>
        </div>
      </div>
      <div className="pad-settings-actions">
        <button type="button" className="studio-button" disabled={busy} data-hint-disabled={busyReason} onClick={() => {
          actions.unload(pad);
          onClose();
        }}>Clear pad</button>
        <button type="button" className="studio-button" onClick={onClose}>Done</button>
      </div>
      <p className="visually-hidden" aria-live="polite">{busy ? `${title} is ${cell.state}: stop it to change its mode, tempo or gain.` : ""}</p>
    </Popover>
  );
}
