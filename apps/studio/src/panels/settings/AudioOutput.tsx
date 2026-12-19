import { StateBlock } from "@mint-studio/ui";
import { useEffect, useState } from "react";
import type { AudioHost, DeviceMode } from "../../bridge/engine";
import { ErrorCode } from "../setup/ErrorCode";
import { failureCode } from "../setup/flow";
import { useServices, useStudio } from "../../services";

const BUFFER_CHOICES = [64, 128, 256, 512, 1024, 2048] as const;

/** Asks the engine for its devices once while it is connected and has not answered yet. */
function useDevices() {
  const { commands } = useServices();
  const devices = useStudio((state) => state.devices);
  const connection = useStudio((state) => state.connection);
  const [failure, setFailure] = useState<{ readonly code: string; readonly message: string } | null>(null);
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    if (connection !== "connected" || devices !== null) return;
    let live = true;
    void commands.run("app.output.devices").then((response) => {
      if (live && !response.ok) setFailure({ code: failureCode(response.error), message: response.error.message });
    });
    return () => { live = false; };
  }, [commands, connection, devices, asked]);
  return { devices, connection, failure, retry: () => { setFailure(null); setAsked((n) => n + 1); } };
}

/**
 * Why the reported latency is not the buffer's length: the driver reports the whole output path, the buffer plus the device's own
 * queue and converters. Said only when they differ by more than rounding.
 */
export function latencyWhy(reportedMs: number, frames: number, rate: number): string {
  if (rate <= 0) return "";
  const bufferMs = (frames / rate) * 1000;
  if (Math.abs(reportedMs - bufferMs) < 0.1) return "The buffer alone.";
  return `The driver's whole output path: the ${frames}-frame buffer is ${bufferMs.toFixed(1)} ms of it, the device and driver add ${Math.max(0, reportedMs - bufferMs).toFixed(1)} ms.`;
}

/** What plays now: device, format and latency as the engine reports them (`output.state`). */
export function OutputSummary() {
  const output = useStudio((state) => state.output);
  const xruns = useStudio((state) => state.xruns);
  if (!output) return null;
  if (output.mode === "none") {
    return (
      <p className="settings-note" data-tone="warning">
        <span className="settings-note-mark" aria-hidden="true">⊘</span>
        No output device: decks are silent, and everything else (library, analysis, stems, preparing sets) works.
      </p>
    );
  }
  return (
    <dl className="settings-facts">
      <div><dt>Playing through</dt><dd>{output.device} <span className="settings-dim">({output.host}, {output.mode})</span></dd></div>
      <div><dt>Format</dt><dd className="settings-num">{output.sampleRate} Hz · {output.bufferFrames} frames</dd></div>
      <div>
        <dt>Latency</dt>
        <dd className="settings-num">
          {output.reportedLatencyMs.toFixed(1)} ms reported · {output.measuredRoundTripMs === null ? "not measured" : `${output.measuredRoundTripMs.toFixed(1)} ms measured`}
          <span className="settings-dim settings-latency-why">{latencyWhy(output.reportedLatencyMs, output.bufferFrames, output.sampleRate)}</span>
        </dd>
      </div>
      <div><dt>Dropouts</dt><dd className="settings-num">{xruns}</dd></div>
      {output.fallback ? <div><dt>Fallback</dt><dd>{output.fallback}</dd></div> : null}
    </dl>
  );
}

/**
 * The master and headphone (cue) device choice from the engine's `capabilities`, mode and buffer; Apply sends `app.output.configure`.
 * Its four states: asking (pending), no devices (empty), engine away (unavailable), the engine refused (failed).
 */
export function OutputDevices({ onApplied }: { readonly onApplied?: () => void }) {
  const { commands } = useServices();
  const { devices, connection, failure, retry } = useDevices();
  const output = useStudio((state) => state.output);
  const [master, setMaster] = useState("");
  const [cue, setCue] = useState("");
  const [mode, setMode] = useState<DeviceMode>("shared");
  const [frames, setFrames] = useState<number | null>(null);
  const [applying, setApplying] = useState(false);
  const [refusal, setRefusal] = useState<{ readonly code: string; readonly message: string } | null>(null);
  const [applied, setApplied] = useState<string | null>(null);

  if (connection !== "connected") {
    return <StateBlock kind="unavailable" title="The audio engine is not connected" detail="Devices are listed once the engine is back. Everything else keeps working." />;
  }
  if (failure) {
    return (
      <StateBlock kind="failed" title="Audio engine: devices could not be listed" detail={failure.message}>
        <button type="button" className="studio-button" onClick={retry}>Retry</button>
        <ErrorCode code={failure.code} />
      </StateBlock>
    );
  }
  if (devices === null) return <StateBlock kind="pending" title="Asking the engine for its devices" />;
  if (devices.length === 0) {
    return <StateBlock kind="empty" title="No audio output devices found" detail="Plug in an interface or headphones; the list refreshes when the engine sees it. You can still prepare without one." />;
  }

  const chosen = devices.find((device) => device.device_id === master) ?? devices.find((device) => device.name === output?.device) ?? devices.find((device) => device.is_default) ?? devices[0]!;
  const modes = chosen.modes;
  const shownMode = modes.includes(mode) ? mode : modes[0] ?? "shared";
  const shownFrames = frames ?? chosen.default_frames;
  const apply = async () => {
    setApplying(true);
    setRefusal(null);
    setApplied(null);
    const response = await commands.run("app.output.configure", {
      host: chosen.host as AudioHost, mode: shownMode, buffer_frames: shownFrames,
      master: { device_id: chosen.device_id }, cue: cue ? { device_id: cue } : null,
    });
    setApplying(false);
    if (response.ok) {
      setApplied(`Using ${chosen.name}${cue ? ` with headphones on ${devices.find((device) => device.device_id === cue)?.name ?? cue}` : ""}: ${shownMode}, ${shownFrames} frames.`);
      onApplied?.();
    } else setRefusal({ code: failureCode(response.error), message: response.error.message });
  };

  return (
    <form className="settings-form" onSubmit={(event) => { event.preventDefault(); void apply(); }}>
      <label className="field">
        <span>Master output</span>
        <select className="studio-input" value={chosen.device_id} onChange={(event) => setMaster(event.target.value)}>
          {devices.map((device) => <option key={device.device_id} value={device.device_id}>{device.name} ({device.host}){device.is_default ? " · default" : ""}</option>)}
        </select>
      </label>
      <label className="field">
        <span>Headphones (cue)</span>
        <select className="studio-input" value={cue} onChange={(event) => setCue(event.target.value)}>
          <option value="">None: cue on the master</option>
          {devices.filter((device) => device.device_id !== chosen.device_id).map((device) => <option key={device.device_id} value={device.device_id}>{device.name} ({device.host})</option>)}
        </select>
      </label>
      <div className="settings-form-row">
        <label className="field">
          <span>Mode</span>
          <select className="studio-input" value={shownMode} onChange={(event) => setMode(event.target.value as DeviceMode)}>
            {modes.map((one) => <option key={one} value={one}>{one === "exclusive" ? "Exclusive (lowest latency)" : "Shared"}</option>)}
          </select>
        </label>
        <label className="field">
          <span>Buffer</span>
          <select className="studio-input" value={shownFrames} onChange={(event) => setFrames(Number(event.target.value))}>
            {[...new Set([...BUFFER_CHOICES, chosen.default_frames])].filter((one) => one >= chosen.min_frames).sort((a, b) => a - b).map((one) => (
              <option key={one} value={one}>{one} frames{chosen.supported_rates[0] ? ` · ${((one / chosen.supported_rates[0]) * 1000).toFixed(1)} ms` : ""}</option>
            ))}
          </select>
        </label>
      </div>
      <p className="settings-line" role={refusal ? "alert" : "status"}>
        {refusal ? <span className="settings-error">The audio engine could not use this output. {refusal.message}</span> : null}
        {applied ? <><span className="settings-ok" aria-hidden="true">✓</span> {applied}</> : null}
      </p>
      {refusal ? <ErrorCode code={refusal.code} /> : null}
      <div className="settings-actions">
        <button type="submit" className="studio-button studio-button-primary" disabled={applying}>{applying ? "Applying…" : "Use this output"}</button>
      </div>
    </form>
  );
}

/**
 * The measured round trip (`output.calibrate`, feature `calibrate`). No 1.2 engine lists that feature in `hello`, so the control is shown
 * disabled with its reason rather than offered and then refused.
 */
export function MeasureLatency() {
  const output = useStudio((state) => state.output);
  if (!output || output.mode === "none") return null;
  return (
    <div className="settings-inline">
      <button type="button" className="studio-button" disabled aria-describedby="measure-latency-why">Measure latency</button>
      <span className="settings-line settings-dim" id="measure-latency-why">This engine cannot measure the round trip yet; the latency above is what the driver reports.</span>
    </div>
  );
}
