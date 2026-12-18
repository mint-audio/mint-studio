import { StateBlock } from "@mint-studio/ui";
import { useId, useState } from "react";
import type { FirstRun, ProvisionStatus, SetupPlan, SetupStep } from "../../bridge/setup";
import { useServices, useStore } from "../../services";
import { ErrorCode } from "./ErrorCode";
import { awaitingConsent, keyOf, setupFlowFor, type AssetJob, type Load } from "./flow";
import { ASSET_KIND, PROVIDER_NAME, PROVISION_WORDS, bytesText, speedWords, splitSentence } from "./words";

/** The name of a plan step's asset, from the status (the plan names assets by id only). */
function assetName(status: ProvisionStatus | null, step: SetupStep): string {
  const { kind, id } = step.asset;
  if (!status) return id;
  if (kind === "model") return status.models.find((one) => one.model_id === id)?.name ?? id;
  if (kind === "analysis_model") return status.analysis_models.find((one) => one.model_id === id)?.name ?? id;
  const pack = status.runtime_packs.find((one) => one.pack_id === id);
  return pack ? `${PROVIDER_NAME[pack.provider]} runtime` : id;
}

const ACTIVE = new Set<AssetJob["phase"]>(["starting", "download", "verify"]);

function JobLine({ job, name }: { readonly job: AssetJob; readonly name: string }) {
  if (job.phase === "starting") return <span className="setup-asset-state">Starting…</span>;
  if (job.phase === "verify") return <span className="setup-asset-state">Verifying {name}…</span>;
  if (job.phase === "download") {
    const percent = job.totalBytes > 0 ? Math.round((job.doneBytes / job.totalBytes) * 100) : 0;
    return (
      <span className="setup-asset-progress">
        <span className="studio-progress" role="progressbar" aria-label={`Downloading ${name}`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
          <span className="studio-progress-bar" style={{ width: `${percent}%` }} />
        </span>
        <span className="setup-asset-bytes">
          {bytesText(job.doneBytes)} of {bytesText(job.totalBytes)} · {percent}%{job.resumedBytes > 0 ? ` · resumed at ${bytesText(job.resumedBytes)}` : ""}
        </span>
      </span>
    );
  }
  return null;
}

function Consent({ step, name }: { readonly step: Extract<SetupStep, { state: "needs_consent" }>; readonly name: string }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  const id = useId();
  const [accepted, setAccepted] = useState(false);
  const { license } = step;
  return (
    <div className="setup-consent" role="group" aria-labelledby={`${id}-title`}>
      <p className="setup-consent-title" id={`${id}-title`}>Licence of {name}: <strong>{license.spdx}</strong></p>
      <p className="setup-consent-text">
        Mint Studio has <strong>not verified</strong> this licence. The weights are published by their authors under {license.spdx}
        {license.url ? <>; read it at <a href={license.url} target="_blank" rel="noreferrer">{license.url}</a></> : null}. Accept only if your use fits it.
      </p>
      <label className="settings-check">
        <input type="checkbox" checked={accepted} onChange={(event) => setAccepted(event.target.checked)} />
        <span>I have read the {license.spdx} licence and accept it</span>
      </label>
      <div className="settings-actions">
        <button type="button" className="studio-button studio-button-primary" disabled={!accepted} onClick={() => void flow.accept(step).then((recorded) => (recorded ? flow.install(step.asset) : undefined))}>Accept and download</button>
        <button type="button" className="studio-button" onClick={() => flow.decline(step.asset)}>Decline</button>
      </div>
    </div>
  );
}

function StepRow({ step, status }: { readonly step: SetupStep; readonly status: ProvisionStatus | null }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  const key = keyOf(step.asset);
  const job = useStore(flow.state, (state) => state.provision.jobs[key]);
  const declined = useStore(flow.state, (state) => state.provision.declined.includes(key));
  const refusal = useStore(flow.state, (state) => (state.provision.refusal?.asset === key ? state.provision.refusal : null));
  const name = assetName(status, step);
  const running = job !== undefined && ACTIVE.has(job.phase);
  const installed = step.remaining_bytes === 0 || job?.phase === "done";

  let stateText: string;
  let mark: string;
  if (installed) { stateText = "Installed"; mark = "✓"; }
  else if (declined) { stateText = "Declined: stays unavailable"; mark = "⊘"; }
  else if (running) { stateText = "Downloading"; mark = "↓"; }
  else if (job?.phase === "failed") { stateText = "Download failed"; mark = "⚠"; }
  else if (step.state === "needs_consent") { stateText = "Needs your consent"; mark = "?"; }
  else if (step.state === "blocked") { stateText = "No download source"; mark = "⊘"; }
  else { stateText = `${bytesText(step.remaining_bytes)} to download`; mark = "○"; }
  const tone = installed ? "ok" : job?.phase === "failed" || refusal ? "failed" : declined || step.state === "blocked" ? "muted" : running ? "active" : "idle";

  return (
    <li className="setup-asset" data-tone={tone}>
      <span className="setup-asset-mark" aria-hidden="true">{mark}</span>
      <div className="setup-asset-body">
        <div className="setup-asset-head">
          <span className="setup-asset-kind">{ASSET_KIND[step.asset.kind]}</span>
          <span className="setup-asset-name" title={name}>{name}</span>
          <span className="setup-asset-state">{stateText}</span>
        </div>
        {running && job ? <JobLine job={job} name={name} /> : null}
        {job?.phase === "failed" && job.error ? (
          <div className="setup-asset-problem" role="alert">
            <p className="setup-asset-error">{job.error.message || PROVISION_WORDS[job.error.code] || "The download stopped."}</p>
            <ErrorCode code={job.error.code} />
          </div>
        ) : null}
        {refusal ? (
          <div className="setup-asset-problem" role="alert">
            <p className="setup-asset-error">{refusal.message || (refusal.code ? PROVISION_WORDS[refusal.code] : undefined) || "Mint Studio refused this step."}</p>
            <ErrorCode code={refusal.code} />
          </div>
        ) : null}
        {!installed && !declined && step.state === "needs_consent" ? <Consent step={step} name={name} /> : null}
        {!installed && step.state === "blocked" ? (
          <div className="settings-actions">
            <button type="button" className="studio-button" onClick={() => void flow.chooseSources()}>Choose a sources file…</button>
            <button type="button" className="studio-button" onClick={() => void flow.chooseFile(step.asset)}>Choose the file…</button>
          </div>
        ) : null}
      </div>
      <div className="setup-asset-actions">
        {running ? <button type="button" className="studio-button" onClick={() => void flow.cancel(step.asset)}>Cancel</button> : null}
        {!installed && !running && !declined && step.state === "ready" ? (
          <button type="button" className="studio-button" onClick={() => void flow.install(step.asset)}>{job?.phase === "failed" || job?.phase === "cancelled" ? "Retry" : "Download"}</button>
        ) : null}
        {declined && !installed ? <button type="button" className="studio-button studio-button-ghost" onClick={() => flow.reconsider(step.asset)}>Reconsider</button> : null}
      </div>
    </li>
  );
}

/** The plan's one total: what is left to download, and what waits for a licence apart from it ("Key detector (13 MB)"). */
function footText(left: number, fetchable: number, waiting: readonly string[], complete: boolean): string {
  const gated = waiting.join(", ");
  const verb = waiting.length === 1 ? "waits" : "wait";
  if (fetchable === 0) return gated ? `${gated} ${verb} for your consent above.` : complete ? "Everything is installed." : "";
  const apart = gated ? `, apart from ${gated}, which ${verb} for your consent above` : "";
  return `${bytesText(left)} left to download${apart}. Downloads resume where they stopped.`;
}

/** The recommended plan (docs/stems.md: status → plan → steps): detected hardware, sizes, consent, resumable downloads. */
export function ProvisionPlan({ plan, status }: { readonly plan: SetupPlan; readonly status: ProvisionStatus | null }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  const provision = useStore(flow.state, (state) => state.provision);
  const { jobs, declined } = provision;
  const fetchable = plan.steps.filter((step) => step.state === "ready" && step.remaining_bytes > 0 && jobs[keyOf(step.asset)]?.phase !== "done" && !declined.includes(keyOf(step.asset)));
  const running = Object.values(jobs).some((job) => ACTIVE.has(job.phase));
  const toFetch = fetchable.filter((step) => !(jobs[keyOf(step.asset)] && ACTIVE.has(jobs[keyOf(step.asset)]!.phase)));
  // One number: what is still to come down for the ready steps; a started download resumes, so it counts the bytes it still needs.
  const left = fetchable.reduce((sum, step) => {
    const job = jobs[keyOf(step.asset)];
    return sum + (job && job.totalBytes > 0 ? Math.max(0, job.totalBytes - job.doneBytes) : step.remaining_bytes);
  }, 0);
  const waiting = awaitingConsent(provision).map((step) => `${assetName(status, step)} (${bytesText(step.remaining_bytes)})`);
  const complete = plan.steps.every((step) => step.remaining_bytes === 0 || jobs[keyOf(step.asset)]?.phase === "done" || declined.includes(keyOf(step.asset)));
  return (
    <div className="setup-plan">
      <div className="setup-hardware">
        <span className="setup-hardware-label">Recommended</span>
        <span className="setup-hardware-value">{PROVIDER_NAME[plan.expected.provider]} on {plan.expected.device}</span>
        <span className="setup-hardware-reason">{plan.reason}{plan.expected.projected_rtf ? ` Measured ${speedWords(plan.expected.projected_rtf)}.` : ""}</span>
      </div>
      <ul className="setup-assets" aria-label="What Setup installs">
        {plan.steps.map((step) => <StepRow key={keyOf(step.asset)} step={step} status={status} />)}
      </ul>
      <div className="setup-plan-foot">
        <span className="settings-dim setup-plan-total">{footText(left, fetchable.length, waiting, complete)}</span>
        {toFetch.length > 0 ? (
          <button type="button" className="studio-button studio-button-primary" onClick={() => void flow.installAll()}>
            {running ? "Download the rest" : "Download all"}
          </button>
        ) : null}
      </div>
    </div>
  );
}

/** The first-run benchmark: "This machine splits a 4-minute song in N s on <device>", the fallback and each provider's result. */
export function BenchmarkResult({ benchmark }: { readonly benchmark: Load<FirstRun> | null }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  if (benchmark === null) {
    return (
      <div className="settings-inline">
        <button type="button" className="studio-button" onClick={() => void flow.benchmark(false)}>Measure this machine</button>
        <span className="settings-dim">Splits a short generated clip on each accelerator, about half a minute.</span>
      </div>
    );
  }
  if (benchmark.kind === "pending") return <StateBlock kind="pending" title="Measuring this machine" detail="Verifying the model, then splitting on each accelerator." />;
  if (benchmark.kind === "failed") {
    return (
      <StateBlock kind="failed" title="Stems: the benchmark failed" detail={benchmark.message}>
        <button type="button" className="studio-button" onClick={() => void flow.benchmark(false)}>Retry</button>
        <ErrorCode code={benchmark.code} />
      </StateBlock>
    );
  }
  const run = benchmark.value;
  return (
    <div className="setup-benchmark">
      {run.selected.projected_rtf ? (
        <p className="setup-benchmark-headline">
          <span className="settings-ok" aria-hidden="true">✓</span> {splitSentence(run.selected.projected_rtf, run.selected.device)}
          <span className="setup-benchmark-sub"> {PROVIDER_NAME[run.selected.provider]}, {speedWords(run.selected.projected_rtf)}.</span>
        </p>
      ) : <p className="setup-benchmark-headline">Stems split with {PROVIDER_NAME[run.selected.provider]} on {run.selected.device}.</p>}
      {run.fallback_from ? (
        <p className="settings-note" data-tone="warning">
          <span className="settings-note-mark" aria-hidden="true">!</span>
          {PROVIDER_NAME[run.fallback_from.provider]} was skipped ({run.fallback_from.error_code}): {run.fallback_from.reason}
        </p>
      ) : null}
      <table className="setup-results">
        <caption className="visually-hidden">Benchmark per accelerator</caption>
        <thead><tr><th scope="col">Accelerator</th><th scope="col">Device</th><th scope="col">Result</th></tr></thead>
        <tbody>
          {run.results.map((result) => (
            <tr key={`${result.provider}-${result.device.name}`} data-selected={result.provider === run.selected.provider || undefined}>
              <th scope="row">{PROVIDER_NAME[result.provider]}{result.provider === run.selected.provider ? <span className="studio-badge studio-badge-accent">In use</span> : null}</th>
              <td title={result.device.name}>{result.device.name}</td>
              <td className="settings-num">
                {result.status === "ok" ? `${result.projected_rtf.toFixed(1)}× real time` : <span className="settings-error">⚠ {result.status}: {result.reason}</span>}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="settings-actions">
        <button type="button" className="studio-button" onClick={() => void flow.benchmark(true)}>Measure again</button>
      </div>
    </div>
  );
}
