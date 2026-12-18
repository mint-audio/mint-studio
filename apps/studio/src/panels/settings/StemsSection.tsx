import { StateBlock } from "@mint-studio/ui";
import { useEffect, useState } from "react";
import type { Accelerator } from "../../bridge/host";
import type { AssetState } from "../../bridge/setup";
import { useServices, useStore } from "../../services";
import { AnalysisBatch } from "../setup/AnalysisBatch";
import { ErrorCode } from "../setup/ErrorCode";
import { setupFlowFor } from "../setup/flow";
import { BenchmarkResult } from "../setup/Provision";
import { bytesText, PROVIDER_NAME } from "../setup/words";

const ASSET_STATE: Readonly<Record<AssetState | "unmanaged", string>> = {
  installed: "Installed", unchecked: "Not verified yet", partial: "Partly downloaded", invalid: "Damaged", missing: "Not installed", unmanaged: "From the system",
};
const ASSET_MARK: Readonly<Record<AssetState | "unmanaged", string>> = { installed: "✓", unmanaged: "✓", unchecked: "?", partial: "◐", invalid: "⚠", missing: "○" };

function Accelerators() {
  const { host } = useServices();
  const [list, setList] = useState<{ readonly kind: "pending" } | { readonly kind: "ready"; readonly value: readonly Accelerator[] } | { readonly kind: "failed"; readonly message: string }>({ kind: "pending" });
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    let live = true;
    host.accelerators().then(
      (value) => live && setList({ kind: "ready", value }),
      (error: unknown) => live && setList({ kind: "failed", message: error instanceof Error ? error.message : String(error) }),
    );
    return () => { live = false; };
  }, [host, asked]);
  if (list.kind === "pending") return <StateBlock kind="pending" title="Checking accelerators" />;
  if (list.kind === "failed") {
    return (
      <StateBlock kind="failed" title="Stems: accelerators could not be read" detail={list.message}>
        <button type="button" className="studio-button" onClick={() => { setList({ kind: "pending" }); setAsked((n) => n + 1); }}>Retry</button>
      </StateBlock>
    );
  }
  return (
    <ul className="settings-accels" aria-label="Accelerators">
      {list.value.map((one) => (
        <li key={one.provider} data-state={one.state}>
          <span className="settings-accel-name">{PROVIDER_NAME[one.provider]}</span>
          <span className={`studio-badge${one.state === "active" ? " studio-badge-accent" : ""}`}>{one.state === "active" ? "In use" : one.state === "available" ? "Available" : "Unavailable"}</span>
          {one.reason ? <span className="settings-dim settings-accel-reason" title={one.reason}>{one.reason}</span> : null}
        </li>
      ))}
    </ul>
  );
}

/** Stems and analysis: what is installed, the accelerators, the measured speed, re-runs, and Setup. */
export function StemsSection() {
  const services = useServices();
  const flow = setupFlowFor(services);
  const provision = useStore(flow.state, (state) => state.provision);
  const openSetup = () => {
    flow.reopen();
    flow.go("stems");
    void services.commands.run("view.panel.open", { panel: "setup" });
  };
  const status = provision.status;
  return (
    <div className="settings-stack">
      <div className="settings-pair">
        <p className="settings-help">Install models, accept licences and resume downloads in Setup.</p>
        <button type="button" className="studio-button" onClick={openSetup}>Open stem setup…</button>
      </div>
      <h4 className="settings-subhead">Installed</h4>
      {status.kind === "pending" ? <StateBlock kind="pending" title="Reading what is installed" /> : null}
      {status.kind === "failed" ? (
        <StateBlock kind="failed" title="Stem setup: status could not be read" detail={status.message}>
          <button type="button" className="studio-button" onClick={() => void flow.refreshProvision()}>Retry</button>
          <ErrorCode code={status.code} />
        </StateBlock>
      ) : null}
      {status.kind === "ready" ? (
        <table className="settings-assets">
          <caption className="visually-hidden">Models and runtimes</caption>
          <thead><tr><th scope="col">What</th><th scope="col">State</th><th scope="col">Size</th></tr></thead>
          <tbody>
            {status.value.models.map((model) => (
              <tr key={model.model_id} data-state={model.state}>
                <th scope="row"><span className="settings-asset-kind">Stem model</span>{model.name}</th>
                <td><span aria-hidden="true">{ASSET_MARK[model.state]} </span>{ASSET_STATE[model.state]}{model.license.verified ? "" : ` · ${model.license.spdx}, not verified`}</td>
                <td className="settings-num">{bytesText(model.size_bytes)}</td>
              </tr>
            ))}
            {status.value.analysis_models.map((model) => (
              <tr key={model.model_id} data-state={model.state}>
                <th scope="row"><span className="settings-asset-kind">{model.task === "beats" ? "Beat model" : "Key model"}</span>{model.name}</th>
                <td><span aria-hidden="true">{ASSET_MARK[model.state]} </span>{ASSET_STATE[model.state]}{model.state === "installed" ? "" : " · analysis uses DSP"}</td>
                <td className="settings-num">{bytesText(model.size_bytes)}</td>
              </tr>
            ))}
            {status.value.runtime_packs.map((pack) => (
              <tr key={pack.pack_id} data-state={pack.state}>
                <th scope="row"><span className="settings-asset-kind">Runtime</span>{PROVIDER_NAME[pack.provider]}{pack.ort_version ? ` ${pack.ort_version}` : ""}</th>
                <td><span aria-hidden="true">{ASSET_MARK[pack.state]} </span>{ASSET_STATE[pack.state]}</td>
                <td className="settings-dim" title={pack.devices.join(", ")}>{pack.devices.join(", ") || "No device"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : null}
      <h4 className="settings-subhead">Accelerators</h4>
      <Accelerators />
      <h4 className="settings-subhead">Measured speed</h4>
      {status.kind === "ready" && status.value.models.some((model) => model.state === "installed") ? <BenchmarkResult benchmark={provision.benchmark} /> : (
        <StateBlock kind="unavailable" title="No stem model installed" detail="Install one in stem setup; the speed is measured right after." />
      )}
      <h4 className="settings-subhead">Library analysis</h4>
      <AnalysisBatch allowForce intro />
    </div>
  );
}
