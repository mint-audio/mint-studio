import { useCallback, useEffect, useState } from "react";
import type { AudioHost, DeviceMode } from "../../bridge/engine";
import type { HardwareDevice, HardwareNotice, HardwareSnapshot } from "../../bridge/host";
import { useServices, useStudio } from "../../services";

const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

export function AudioDevices() {
  const { studio } = useServices();
  const devices = useStudio((state) => state.devices);
  const output = useStudio((state) => state.output);
  const connection = useStudio((state) => state.connection);
  const [master, setMaster] = useState("");
  const [cue, setCue] = useState("");
  const [mode, setMode] = useState<DeviceMode>("shared");
  const [frames, setFrames] = useState(256);

  if (connection !== "connected") return <p>The engine is not connected, so devices cannot be listed.</p>;
  if (!devices) return <p>Asking the engine for its devices…</p>;
  if (devices.length === 0) return <p>The engine found no audio output devices.</p>;
  const chosen = devices.find((device) => device.device_id === (master || devices.find((one) => one.is_default)?.device_id));
  const modes = chosen?.modes ?? [];
  const apply = () => {
    if (!chosen) return;
    void studio.command({
      cmd: "output.configure", host: chosen.host as AudioHost, mode: modes.includes(mode) ? mode : "shared", buffer_frames: frames, allow_fallback: true,
      master: { device_id: chosen.device_id }, cue: cue ? { device_id: cue } : null,
    });
  };
  return (
    <form className="row-actions" onSubmit={(event) => { event.preventDefault(); apply(); }}>
      <label className="field">
        <span>Master output</span>
        <select className="studio-input" value={chosen?.device_id ?? ""} onChange={(event) => setMaster(event.target.value)}>
          {devices.map((device) => <option key={device.device_id} value={device.device_id}>{device.name} ({device.host}){device.is_default ? " — default" : ""}</option>)}
        </select>
      </label>
      <label className="field">
        <span>Headphone (cue) output</span>
        <select className="studio-input" value={cue} onChange={(event) => setCue(event.target.value)}>
          <option value="">None</option>
          {devices.map((device) => <option key={device.device_id} value={device.device_id}>{device.name} ({device.host})</option>)}
        </select>
      </label>
      <label className="field">
        <span>Mode</span>
        <select className="studio-input" value={modes.includes(mode) ? mode : "shared"} onChange={(event) => setMode(event.target.value as DeviceMode)}>
          {modes.map((one) => <option key={one} value={one}>{one === "exclusive" ? "Exclusive (lowest latency)" : "Shared"}</option>)}
        </select>
      </label>
      <label className="field">
        <span>Buffer (frames)</span>
        <input className="studio-input" type="number" min={chosen?.min_frames ?? 32} step={32} value={frames} onChange={(event) => setFrames(Number(event.target.value))} />
      </label>
      <button type="submit" className="studio-button studio-button-primary" disabled={!chosen}>Apply</button>
      {output ? <p>Now playing through {output.device}.</p> : null}
    </form>
  );
}

const megabytes = (bytes: number) => `${(bytes / 1_048_576).toFixed(1)} MB`;

export function RecordSection() {
  const { studio } = useServices();
  const recording = useStudio((state) => state.recording);
  const connection = useStudio((state) => state.connection);
  const live = recording?.state === "recording";
  return (
    <>
      <div className="row-actions">
        <button type="button" className="studio-button" aria-pressed={live} disabled={connection !== "connected"} onClick={() => void studio.command(live ? { cmd: "record.stop" } : { cmd: "record.start" })}>
          {live ? "Stop recording" : "Record the master output"}
        </button>
      </div>
      {recording ? (
        <p role={recording.state === "failed" ? "alert" : "status"} className={recording.state === "failed" ? "inline-error" : undefined}>
          {recording.state === "recording" ? "Recording" : recording.state === "failed" ? "Recording failed" : "Saved"} {recording.path} ({megabytes(recording.bytes)})
        </p>
      ) : <p>Records what you hear to a WAV file.</p>}
    </>
  );
}

export function HardwareSection() {
  const { host } = useServices();
  const hardware = host.hardware;
  const [snapshot, setSnapshot] = useState<HardwareSnapshot | null>(null);
  const [notices, setNotices] = useState<readonly HardwareNotice[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [control, setControl] = useState("");
  const [saved, setSaved] = useState<string | null>(null);

  const refresh = useCallback(() => hardware.snapshot().then(setSnapshot, (error: unknown) => setProblem(message(error))), [hardware]);
  useEffect(() => {
    void refresh();
    return hardware.onNotice((notice) => { setNotices((all) => [notice, ...all].slice(0, 5)); void refresh(); });
  }, [hardware, refresh]);

  const run = async (action: () => Promise<unknown>) => {
    setProblem(null);
    try { await action(); await refresh(); } catch (error) { setProblem(message(error)); }
  };

  if (!snapshot) return <p>{problem ?? "Looking for controllers…"}</p>;
  const learning = (device: HardwareDevice) => snapshot.learning.includes(device.device);
  const captured = (device: HardwareDevice) => snapshot.captured.find((one) => one.device === device.device);
  return (
    <>
      {problem ? <p className="inline-error" role="alert">{problem}</p> : null}
      {saved ? <p role="status">Saved {saved}.</p> : null}
      {snapshot.ports.error ? <p className="inline-error" role="alert">MIDI is unavailable: {snapshot.ports.error}</p> : null}
      {!snapshot.ports.error && snapshot.ports.inputs.length === 0 ? <p>No MIDI controller is connected. Plug one in; it appears here by itself.</p> : null}
      <ul className="studio-list">
        {snapshot.ports.inputs.map((port) => {
          const device = snapshot.devices.find((one) => one.port === port);
          return (
            <li key={port} className="studio-row">
              <strong>{port}</strong>
              <label className="field">
                <span>Mapping</span>
                <select className="studio-input" value={snapshot.pins[port] ?? ""} onChange={(event) => void run(() => hardware.pin(port, event.target.value || null))}>
                  <option value="">Choose automatically{device ? ` (now ${snapshot.mappings.find((one) => one.id === device.mapping)?.name ?? device.mapping})` : ""}</option>
                  {snapshot.mappings.map((mapping) => <option key={mapping.id} value={mapping.id}>{mapping.name} ({mapping.origin})</option>)}
                </select>
              </label>
              {device ? (
                learning(device) ? (
                  <>
                    <span className="studio-badge studio-badge-accent">{captured(device) ? `Heard ${captured(device)!.on}` : "Move a control on the device"}</span>
                    <label className="field">
                      <span>Control to bind</span>
                      <input className="studio-input" value={control} onChange={(event) => setControl(event.target.value)} placeholder="deck.1.play" />
                    </label>
                    <button type="button" className="studio-button" disabled={!captured(device) || !control.trim()} onClick={() => void run(async () => setSaved(await hardware.learnAssign(device.device, device.mapping, control.trim(), false)))}>Bind</button>
                    <button type="button" className="studio-button" onClick={() => void run(() => hardware.learnCancel(device.device))}>Stop learning</button>
                  </>
                ) : <button type="button" className="studio-button" onClick={() => void run(() => hardware.learnStart(device.device))}>Learn a control</button>
              ) : <span className="studio-badge">Not connected</span>}
            </li>
          );
        })}
      </ul>
      {snapshot.failures.map((failure) => <p key={failure.file} className="inline-error" role="alert">Mapping {failure.file} was skipped: {failure.errors.join("; ")}</p>)}
      {notices.length > 0 ? <ul className="studio-list" aria-live="polite">{notices.map((notice, at) => <li key={at}>{notice.type.replace("_", " ")}{notice.port ? `: ${notice.port}` : ""}{notice.message ? ` — ${notice.message}` : ""}</li>)}</ul> : null}
    </>
  );
}
