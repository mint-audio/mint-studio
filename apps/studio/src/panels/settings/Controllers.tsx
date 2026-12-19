import { StateBlock } from "@mint-studio/ui";
import { useCallback, useEffect, useState } from "react";
import type { HardwareDevice, HardwareNotice, HardwareSnapshot } from "../../bridge/host";
import { useServices } from "../../services";
import { setupFlowFor } from "../setup/flow";
import { ControlPicker } from "./ControlPicker";

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

type Snapshot = { readonly kind: "pending" } | { readonly kind: "ready"; readonly value: HardwareSnapshot } | { readonly kind: "failed"; readonly message: string };

/** The hardware snapshot, refreshed on every hot-plug or learn notice. */
export function useHardware() {
  const { host } = useServices();
  const hardware = host.hardware;
  const [snapshot, setSnapshot] = useState<Snapshot>({ kind: "pending" });
  const [notices, setNotices] = useState<readonly HardwareNotice[]>([]);
  const refresh = useCallback(() => hardware.snapshot().then(
    (value) => setSnapshot({ kind: "ready", value }),
    (error: unknown) => setSnapshot({ kind: "failed", message: messageOf(error) }),
  ), [hardware]);
  useEffect(() => {
    void refresh();
    return hardware.onNotice((notice) => {
      if (PLAYING_NOTICES.has(notice.type)) return;
      setNotices((all) => [notice, ...all].slice(0, 4));
      void refresh();
    });
  }, [hardware, refresh]);
  return { snapshot, notices, refresh };
}

const NOTICE_TEXT: Readonly<Record<HardwareNotice["type"], string>> = {
  connected: "Connected", disconnected: "Disconnected", rejected: "Not recognised", open_failed: "Could not open", output_error: "Lights failed", learned: "Learned",
  command: "Ran", command_failed: "Command failed", instance_state: "Controller state", mapping_warning: "Mapping warning",
};

/** Notices a controller sends while played (every button press, every page change): they change nothing the snapshot shows. */
const PLAYING_NOTICES: ReadonlySet<HardwareNotice["type"]> = new Set(["command", "instance_state"]);

function Learn({ device, mapping, snapshot, refresh }: { readonly device: HardwareDevice; readonly mapping: string; readonly snapshot: HardwareSnapshot; readonly refresh: () => Promise<unknown> }) {
  const { host } = useServices();
  const [path, setPath] = useState<string | null>(null);
  const [replace, setReplace] = useState(false);
  const [result, setResult] = useState<{ readonly ok: boolean; readonly text: string } | null>(null);
  const heard = snapshot.captured.find((one) => one.device === device.device);
  const learning = snapshot.learning.includes(device.device);
  const run = async (action: () => Promise<string | void>, ok?: (value: string) => string) => {
    setResult(null);
    try {
      const value = await action();
      if (ok && typeof value === "string") setResult({ ok: true, text: ok(value) });
    } catch (error) {
      setResult({ ok: false, text: messageOf(error) });
    }
    await refresh();
  };
  if (!learning) {
    return (
      <div className="settings-actions">
        <button type="button" className="studio-button" onClick={() => void run(() => host.hardware.learnStart(device.device))}>Learn a control…</button>
        <p className="settings-line" role={result && !result.ok ? "alert" : "status"}>
          {result ? <span className={result.ok ? undefined : "settings-error"}>{result.text}</span> : null}
        </p>
      </div>
    );
  }
  return (
    <div className="settings-learn">
      <p className="settings-learn-heard" role="status">
        <span className="settings-learn-dot" data-heard={heard ? "true" : undefined} aria-hidden="true" />
        {heard ? <>Heard <code className="settings-code">{heard.on}</code></> : "Move a control on the device…"}
      </p>
      <ControlPicker onChange={setPath} />
      <label className="settings-check">
        <input type="checkbox" checked={replace} onChange={(event) => setReplace(event.target.checked)} />
        <span>Replace what this control already does</span>
      </label>
      <div className="settings-actions">
        <button
          type="button" className="studio-button studio-button-primary" disabled={!heard || !path}
          onClick={() => void run(() => host.hardware.learnAssign(device.device, mapping, path!, replace), (file) => `Saved to ${file}.`)}
        >
          Bind
        </button>
        <button type="button" className="studio-button" onClick={() => void run(() => host.hardware.learnCancel(device.device))}>Stop learning</button>
      </div>
      <p className="settings-line" role={result && !result.ok ? "alert" : "status"}>
        {result ? <span className={result.ok ? undefined : "settings-error"}>{result.ok ? result.text : `Controller: ${result.text}`}</span> : null}
      </p>
    </div>
  );
}

/**
 * Connected controllers: the mapping in use, a pin to a chosen mapping (kept across hot-plug), and (with `learn`) learn mode with the
 * control picker. States: looking (pending), none plugged in (empty), MIDI unavailable (unavailable), host error (failed).
 */
export function Controllers({ learn }: { readonly learn: boolean }) {
  const services = useServices();
  const { host } = services;
  const { snapshot, notices, refresh } = useHardware();
  const [refusal, setRefusal] = useState<string | null>(null);
  if (snapshot.kind === "pending") return <StateBlock kind="pending" title="Looking for controllers" />;
  if (snapshot.kind === "failed") {
    return (
      <StateBlock kind="failed" title="Controllers: the hardware service failed" detail={snapshot.message}>
        <button type="button" className="studio-button" onClick={() => void refresh()}>Retry</button>
      </StateBlock>
    );
  }
  const state = snapshot.value;
  if (state.ports.error) return <StateBlock kind="unavailable" title="MIDI is unavailable" detail={`${state.ports.error} Controllers work again once the system's MIDI service is back.`} />;
  const pin = async (port: string, mapping: string | null) => {
    setRefusal(null);
    try { await host.hardware.pin(port, mapping); } catch (error) { setRefusal(`${port}: ${messageOf(error)}`); }
    // A pin sends no hardware notice: Setup's controller step reads the snapshot again too.
    await Promise.all([refresh(), setupFlowFor(services).refreshController()]);
  };
  const mappingName = (id: string) => state.mappings.find((one) => one.id === id)?.name ?? id;
  return (
    <div className="settings-stack">
      {state.ports.inputs.length === 0 ? (
        <StateBlock kind="empty" title="No controller plugged in" detail="Plug one in: it appears here by itself, with the mapping that matches it." />
      ) : (
        <ul className="settings-devices" aria-label="Controllers">
          {state.ports.inputs.map((port) => {
            const device = state.devices.find((one) => one.port === port);
            const pinned = state.pins[port] ?? "";
            return (
              <li key={port} className="settings-card">
                <div className="settings-device-head">
                  <span className="settings-device-name" title={port}>{port}</span>
                  <span className={`studio-badge${device ? " studio-badge-accent" : ""}`}>{pinned ? "Pinned" : device ? "Matched" : "No mapping"}</span>
                </div>
                <p className="settings-line settings-dim">
                  {device
                    ? `Using ${mappingName(device.mapping)}${pinned ? " (pinned)" : ""}.`
                    : pinned ? `Pinned to ${mappingName(pinned)}; it is used as soon as the device opens.` : "No mapping matched this device. Pin one below."}
                </p>
                <label className="field">
                  <span>Mapping</span>
                  <select className="studio-input" value={pinned} onChange={(event) => void pin(port, event.target.value || null)}>
                    <option value="">Choose automatically</option>
                    {state.mappings.map((mapping) => <option key={mapping.id} value={mapping.id}>{mapping.name} {mapping.version} ({mapping.origin === "user" ? "yours" : "shipped"})</option>)}
                  </select>
                </label>
                {learn && device ? <Learn device={device} mapping={device.mapping} snapshot={state} refresh={refresh} /> : null}
              </li>
            );
          })}
        </ul>
      )}
      <p className="settings-line" role={refusal ? "alert" : undefined}>{refusal ? <span className="settings-error">Controller: {refusal}</span> : null}</p>
      {state.failures.map((failure) => (
        <StateBlock key={failure.file} kind="failed" title={`Mapping ${failure.file} was skipped`} detail={failure.errors.join("; ")} />
      ))}
      {notices.length > 0 ? (
        <ul className="settings-notices" aria-live="polite" aria-label="Controller events">
          {notices.map((notice, at) => (
            <li key={at}><strong>{NOTICE_TEXT[notice.type]}</strong>{notice.port ? ` ${notice.port}` : ""}{notice.message ? `: ${notice.message}` : ""}</li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
