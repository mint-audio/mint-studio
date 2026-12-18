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
    const response = await commands.run("app.output.configure", {
      host: chosen.host as AudioHost, mode: shownMode, buffer_frames: shownFrames,
      master: { device_id: chosen.device_id }, cue: cue ? { device_id: cue } : null,
    });
    setApplying(false);
    if (response.ok) onApplied?.();
    else setRefusal({ code: failureCode(response.error), message: response.error.message });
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
      <p className="settings-line" role={refusal ? "alert" : undefined}>
        {refusal ? <span className="settings-error">The audio engine could not use this output. {refusal.message}</span> : null}
      </p>
      {refusal ? <ErrorCode code={refusal.code} /> : null}
      <div className="settings-actions">
        <button type="submit" className="studio-button studio-button-primary" disabled={applying}>{applying ? "Applying…" : "Use this output"}</button>
      </div>
    </form>
  );
}

/** `app.output.calibrate`: plays a click and listens for it on a looped-back input; `calibration.result` gives the round trip. */
export function MeasureLatency() {
  const { commands, engine } = useServices();
  const output = useStudio((state) => state.output);
  const [state, setState] = useState<
    { readonly kind: "idle" } | { readonly kind: "pending" } | { readonly kind: "done"; readonly ms: number } | { readonly kind: "failed" | "unavailable"; readonly code: string; readonly message: string }
  >({ kind: "idle" });
  useEffect(() => engine.subscribe((message) => {
    if (message.kind === "event" && message.event.event === "calibration.result") setState({ kind: "done", ms: message.event.round_trip_ms });
  }), [engine]);
  if (!output || output.mode === "none") return null;
  const measure = async () => {
    setState({ kind: "pending" });
    const response = await commands.run("app.output.calibrate");
    if (!response.ok) setState({ kind: failureCode(response.error) === "unsupported_command" ? "unavailable" : "failed", code: failureCode(response.error), message: response.error.message });
  };
  return (
    <div className="settings-inline">
      <button type="button" className="studio-button" onClick={() => void measure()} disabled={state.kind === "pending"}>
        {state.kind === "pending" ? "Measuring…" : "Measure latency"}
      </button>
      <span className="settings-line" role="status">
        {state.kind === "idle" ? <span className="settings-dim">Connect an output to an input with a cable first.</span> : null}
        {state.kind === "pending" ? "Listening for the click…" : null}
        {state.kind === "done" ? <span className="settings-num">Round trip {state.ms.toFixed(1)} ms</span> : null}
        {state.kind === "unavailable" ? <span className="settings-dim">This engine cannot measure latency.</span> : null}
        {state.kind === "failed" ? <span className="settings-error">The latency could not be measured. {state.message}</span> : null}
      </span>
      {state.kind === "failed" ? <ErrorCode code={state.code} /> : null}
    </div>
  );
}
