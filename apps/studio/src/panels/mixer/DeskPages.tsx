import { Knob, StateBlock } from "@mint-studio/ui";
import { PAD_INDICES, type CrossfaderCurve, type MasterFxSlot, type PadIndex } from "../../bridge/engine";
import { gainDb } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices, useStudio } from "../../services";
import { MASTER_FX_SLOTS } from "../../state/fx";
import { filterText, numberOf, recordTime } from "./mixerModel";
import { MixerMeter } from "./MixerMeter";

function PadRow({ row }: { row: PadIndex }) {
  const { studio } = useServices();
  const gain = useStudio((state) => numberOf(state.controls[`row.${row}.gain`], 1));
  const filter = useStudio((state) => numberOf(state.controls[`row.${row}.filter`], 0));
  const muted = useStudio((state) => state.controls[`row.${row}.mute`] === true);
  const cue = useStudio((state) => state.controls[`row.${row}.cue`] === true);
  const playing = useStudio((state) => PAD_INDICES.some((column) => {
    const value = state.controls[`clip.${row}.${column}.state`];
    return value === "playing" || value === "stopping";
  }));
  return (
    <section className="mx-padrow" aria-label={`Pad row ${row}${playing ? ", playing" : ""}`} data-muted={muted || undefined} data-playing={playing || undefined}>
      <span className="mx-padrow-id" aria-hidden="true">
        <span className="mx-padrow-number">{row}</span>
        <MixerMeter pick={(frame) => frame?.rows[row]} channels={1} lamp={false} className="mx-meter-row" />
      </span>
      <Knob
        label={`Row ${row} level`}
        value={gain}
        min={0}
        max={1.5}
        defaultValue={1}
        step={0.01}
        size="sm"
        valueText={`Row ${row}, ${gainDb(gain)}`}
        onChange={(value) => void studio.command({ cmd: "row.gain", row, gain: value })}
      />
      <Knob
        label={`Row ${row} filter`}
        value={filter}
        min={-1}
        max={1}
        defaultValue={0}
        step={0.01}
        bipolar
        color="--studio-accent"
        size="sm"
        valueText={`Row ${row}, ${filterText(filter)}`}
        onChange={(value) => void studio.command({ cmd: "row.filter", row, value })}
      />
      <button type="button" className="mx-key mx-mute" aria-pressed={muted} aria-label={`Mute row ${row}`} data-hint={`Mute pad row ${row} on the master (the headphones still hear it when cued)`} onClick={() => void studio.command({ cmd: "row.mute", row, on: !muted })}>
        M
      </button>
      <button type="button" className="mx-key mx-pfl" aria-pressed={cue} aria-label={`Headphone cue, row ${row}`} data-hint={`Send pad row ${row} to the headphones`} onClick={() => void studio.command({ cmd: "row.cue", row, on: !cue })}>
        <Icon name="headphones" size={14} />
      </button>
    </section>
  );
}

/** The pad grid rows as a compact sub-mixer: level, filter, mute, cue and meter per row (engine protocol 1.2, Pad grid). */
export function PadsPage() {
  const hasPads = useStudio((state) => state.features.includes("pad_grid"));
  if (!hasPads) {
    return <StateBlock kind="unavailable" title="This engine does not support the pad grid" detail="Pad rows appear here when the engine offers the pad grid." />;
  }
  return (
    <div className="mx-pads" role="group" aria-label="Pad rows">
      {PAD_INDICES.map((row) => <PadRow key={row} row={row} />)}
    </div>
  );
}

function MasterFx({ slot }: { slot: MasterFxSlot }) {
  const { studio } = useServices();
  const on = useStudio((state) => state.controls[`fx.master.${slot}.on`] === true);
  const mix = useStudio((state) => numberOf(state.controls[`fx.master.${slot}.mix`], 0));
  const unit = useStudio((state) => state.fx.master[slot].unit);
  const name = useStudio((state) => (unit === null ? null : state.fx.catalog?.find((one) => one.id === unit)?.name ?? unit));
  const empty = name === null ? `Master effect ${slot} is empty: choose an effect in the Effects panel` : null;
  return (
    <div className="mx-row mx-mfx" data-hint-disabled={empty ?? undefined}>
      <button
        type="button"
        className="mx-key mx-send"
        aria-pressed={on}
        aria-label={`Master effect ${slot}${name ? ` (${name})` : ", empty"}`}
        disabled={empty !== null}
        data-hint={name ? `Switch master effect ${slot} (${name}) on or off` : undefined}
        onClick={() => void studio.command({ cmd: "fx.master.on", slot, on: !on })}
      >
        <span className="mx-key-name">M{slot}</span>
        <span className="mx-key-value">{name ?? "Empty"}</span>
      </button>
      <Knob
        label={`Master effect ${slot} mix`}
        value={mix}
        min={0}
        max={1}
        defaultValue={0}
        step={0.01}
        size="sm"
        disabled={empty !== null}
        valueText={`Master effect ${slot} mix, ${Math.round(mix * 100)}%`}
        onChange={(value) => void studio.command({ cmd: "fx.master.mix", slot, mix: value })}
      />
    </div>
  );
}

const CURVES: readonly { readonly curve: CrossfaderCurve; readonly label: string }[] = [
  { curve: "constant_power", label: "Blend" },
  { curve: "smooth", label: "Smooth" },
  { curve: "sharp", label: "Sharp" },
  { curve: "cut", label: "Cut" },
];

const isCurve = (value: unknown): value is CrossfaderCurve => CURVES.some((one) => one.curve === value);

function CurvePicker() {
  const { studio } = useServices();
  const raw = useStudio((state) => state.controls["mixer.crossfader.curve"]);
  const curve = isCurve(raw) ? raw : "constant_power";
  return (
    <label className="mx-row mx-curve" data-hint="Crossfader curve: Blend for long mixes, Cut for scratching">
      <select className="studio-input" aria-label="Crossfader curve" value={curve} onChange={(event) => isCurve(event.target.value) && void studio.command({ cmd: "mixer.crossfader.curve", curve: event.target.value })}>
        {CURVES.map((one) => <option key={one.curve} value={one.curve}>{one.label} curve</option>)}
      </select>
    </label>
  );
}

function Recorder() {
  const { studio } = useServices();
  const active = useStudio((state) => state.controls["record.active"] === true);
  const recording = useStudio((state) => state.recording);
  const rate = useStudio((state) => state.output?.sampleRate ?? 48000);
  const failed = recording?.state === "failed";
  const time = recording ? recordTime(recording.frames, rate) : "0:00";
  const status = failed ? "Failed" : active ? time : recording?.state === "stopped" ? `Saved ${time}` : "Idle";
  return (
    <div className="mx-rec" data-state={failed ? "failed" : active ? "recording" : "idle"}>
      <button
        type="button"
        className="mx-key mx-rec-button"
        aria-pressed={active}
        aria-label={active ? "Stop recording" : "Record the master"}
        data-hint={active ? "Stop recording the master output" : "Record the master output to a WAV file"}
        onClick={() => void studio.toggleRecord()}
      >
        <Icon name="record" size={14} />
        <span>{active ? "Stop" : "Rec"}</span>
      </button>
      <span className="mx-rec-status" role="status" aria-label={failed ? "Recording failed" : active ? `Recording ${time}` : recording?.state === "stopped" ? `Recording saved, ${time}` : "Not recording"} title={recording?.path ?? undefined}>
        {failed ? <Icon name="warning" size={12} /> : null}
        {status}
      </span>
    </div>
  );
}

/** Master level and meter, crossfader curve and the recorder; headphones (mix, level and meter); the two master effect slots. */
export function MasterPage() {
  const { studio } = useServices();
  const master = useStudio((state) => numberOf(state.controls["mixer.master.gain"], 1));
  const cueMix = useStudio((state) => numberOf(state.controls["mixer.cue.mix"], 0.5));
  const cueGain = useStudio((state) => numberOf(state.controls["mixer.cue.gain"], 1));
  const hasMasterFx = useStudio((state) => state.features.includes("fx_master"));
  return (
    <div className="mx-master">
      <section className="mx-master-group" aria-label="Master">
        <div className="mx-row">
          <Knob label="Master level" value={master} min={0} max={1.5} defaultValue={1} step={0.01} size="sm" valueText={`Master, ${gainDb(master)}`} onChange={(gain) => void studio.command({ cmd: "mixer.master.gain", gain })} />
          <span className="mx-caption" aria-hidden="true"><span className="mx-key-name">Master</span><span className="mx-key-value">{gainDb(master)}</span></span>
        </div>
        <MixerMeter pick={(frame) => frame?.master} orientation="horizontal" className="mx-meter-wide" />
        <CurvePicker />
        <Recorder />
      </section>
      <section className="mx-master-group" aria-label="Headphones">
        <div className="mx-row">
          <Knob label="Headphone mix, cue to master" value={cueMix} min={0} max={1} defaultValue={0.5} step={0.01} bipolar size="sm" valueText={`Headphones ${Math.round((1 - cueMix) * 100)}% cue, ${Math.round(cueMix * 100)}% master`} onChange={(value) => void studio.command({ cmd: "mixer.cue.mix", value })} />
          <span className="mx-caption" aria-hidden="true"><span className="mx-key-name">Cue mix</span><span className="mx-key-value">{cueMix < 0.005 ? "Cue" : cueMix > 0.995 ? "Master" : `${Math.round((1 - cueMix) * 100)}/${Math.round(cueMix * 100)}`}</span></span>
        </div>
        <div className="mx-row">
          <Knob label="Headphone level" value={cueGain} min={0} max={1.5} defaultValue={1} step={0.01} size="sm" valueText={`Headphones, ${gainDb(cueGain)}`} onChange={(gain) => void studio.command({ cmd: "mixer.cue.gain", gain })} />
          <span className="mx-caption" aria-hidden="true"><span className="mx-key-name"><Icon name="headphones" size={11} /> Phones</span><span className="mx-key-value">{gainDb(cueGain)}</span></span>
        </div>
        <MixerMeter pick={(frame) => frame?.cue} orientation="horizontal" className="mx-meter-wide" />
      </section>
      <section className="mx-master-group mx-master-fx" aria-label="Master effects">
        <h4 className="mx-group-title">Master FX</h4>
        {hasMasterFx
          ? MASTER_FX_SLOTS.map((slot) => <MasterFx key={slot} slot={slot} />)
          : <p className="mx-note">This engine has no master effects.</p>}
      </section>
    </div>
  );
}
