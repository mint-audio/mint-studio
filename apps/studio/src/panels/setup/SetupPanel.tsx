import { StateBlock } from "@mint-studio/ui";
import { useEffect, useRef, type KeyboardEvent } from "react";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import { useHint } from "../../shell/hints";
import { useSheet } from "../../workspace/SheetHost";
import { Controllers } from "../settings/Controllers";
import { MusicFolders } from "../settings/MusicFolders";
import { OutputDevices, OutputSummary } from "../settings/AudioOutput";
import { AnalysisBatch } from "./AnalysisBatch";
import { ErrorCode } from "./ErrorCode";
import { awaitingConsent, noStemModel, setupFlowFor, STEP_HEADING, STEP_IDS, STEP_TITLE, type SetupFlowState, type StepId } from "./flow";
import { BenchmarkResult, ProvisionPlan } from "./Provision";

/** What a step's chip in the stepper says beside its number: failed (until retried), working (with percent), done, skipped, or nothing yet. */
export function stepStatus(step: StepId, flow: SetupFlowState, outputReady: boolean): { readonly text: string; readonly tone: "done" | "skipped" | "working" | "failed" | "todo" } {
  const mark = flow.progress.marks[step];
  if (failed(step, flow)) return { text: "Failed", tone: "failed" };
  if (step === "stems") {
    const jobs = Object.values(flow.provision.jobs).filter((job) => job.phase === "download" || job.phase === "verify" || job.phase === "starting");
    if (jobs.length > 0) {
      const total = jobs.reduce((sum, job) => sum + job.totalBytes, 0);
      const done = jobs.reduce((sum, job) => sum + job.doneBytes, 0);
      return { text: total > 0 ? `${Math.round((done / total) * 100)}%` : "Starting", tone: "working" };
    }
    if (flow.provision.benchmark?.kind === "pending") return { text: "Measuring", tone: "working" };
  }
  if (step === "music" && flow.scan.event?.state === "running") return { text: "Scanning", tone: "working" };
  if (step === "analysis" && (flow.analysis.phase === "running" || flow.analysis.phase === "starting")) {
    return { text: flow.analysis.total > 0 ? `${Math.round((flow.analysis.done / flow.analysis.total) * 100)}%` : "Starting", tone: "working" };
  }
  if (step === "analysis" && flow.analysis.phase === "paused") return { text: "Paused", tone: "working" };
  // Real state first: work that is finished is done whatever the mark says, and a "done" mark the machine contradicts is not.
  const done = finished(step, flow, outputReady) || (mark === "done" && !contradicted(step, flow));
  // A model still waiting for its licence keeps the step open: the rest is in, that one is not.
  if (done && step === "stems" && awaitingConsent(flow.provision).length > 0) return { text: "Needs consent", tone: "todo" };
  if (done) return { text: "Done", tone: "done" };
  if (mark === "skipped") return { text: "Skipped", tone: "skipped" };
  const left = flow.facts.unanalysed;
  if (step === "analysis" && left !== null && left > 0) return { text: `${count.format(left)} to analyse`, tone: "todo" };
  return { text: "", tone: "todo" };
}

const count = new Intl.NumberFormat();

/** Whether what the machine says now denies a step's "done" mark: no music folder shared, or songs still without an analysis. */
function contradicted(step: StepId, flow: SetupFlowState): boolean {
  if (step === "music") return flow.facts.folders === 0;
  if (step === "analysis") return flow.facts.unanalysed !== null && flow.facts.unanalysed > 0;
  // Pins and devices live in the hardware host, not in the mark: none there now means no controller is set up.
  if (step === "controller") return flow.facts.controller === false;
  return false;
}

/** Whether a step's work stopped on an error the DJ has not retried yet: a download, the plan or benchmark, the scan, the batch. */
function failed(step: StepId, flow: SetupFlowState): boolean {
  switch (step) {
    case "stems": {
      const { provision } = flow;
      return Object.values(provision.jobs).some((job) => job.phase === "failed") || provision.status.kind === "failed" || provision.plan.kind === "failed"
        || provision.benchmark?.kind === "failed";
    }
    case "music": return flow.scan.error !== null || flow.scan.event?.state === "failed";
    case "analysis": return flow.analysis.phase === "failed";
    case "output":
    case "controller": return false;
  }
}

/**
 * Whether a step's work is visibly complete, marked or not, from what the machine says: an output plays, a music folder is shared, a
 * model is installed, every song has an analysis (or this run's batch finished), a controller has a mapping in use or pinned.
 */
function finished(step: StepId, flow: SetupFlowState, outputReady: boolean): boolean {
  const { facts } = flow;
  switch (step) {
    case "output": return outputReady;
    case "music": return (facts.folders ?? 0) > 0 || (facts.folders === null && flow.scan.event?.state === "done");
    case "stems": return flow.provision.status.kind === "ready" && !noStemModel(flow.provision.status.value);
    case "analysis": return facts.unanalysed === null ? flow.analysis.phase === "done" : facts.unanalysed === 0 && (facts.songs ?? 0) > 0;
    case "controller": return facts.controller === true;
  }
}

const TONE_MARK = { done: "✓", skipped: "–", working: "…", failed: "", todo: "" } as const;

const listWords = (items: readonly string[]): string =>
  items.length <= 1 ? items.join("") : `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;

function OutputStep() {
  return (
    <>
      <p className="setup-lead">Choose where the master goes and, if you have one, a second output for headphones. Without a device the decks stay silent and you can still prepare.</p>
      <OutputSummary />
      <OutputDevices />
    </>
  );
}

function StemsStep() {
  const services = useServices();
  const flow = setupFlowFor(services);
  const provision = useStore(flow.state, (state) => state.provision);
  const status = provision.status.kind === "ready" ? provision.status.value : null;
  const ready = status !== null && !noStemModel(status);
  const modelKey = provision.plan.kind === "ready" ? `model/${provision.plan.value.model_id}` : null;
  const declinedModel = modelKey !== null && provision.declined.includes(modelKey);
  return (
    <>
      <p className="setup-lead">Stems split each song into vocals, drums, bass and music, so you can mute, solo and mix them. Splitting runs on your graphics card when it can.</p>
      {provision.plan.kind === "pending" ? <StateBlock kind="pending" title="Checking this machine and what is installed" /> : null}
      {provision.plan.kind === "failed" ? (
        <StateBlock kind="failed" title="Stem setup: the plan could not be made" detail={provision.plan.message}>
          <button type="button" className="studio-button" onClick={() => void flow.refreshProvision()}>Retry</button>
          <ErrorCode code={provision.plan.code} />
        </StateBlock>
      ) : null}
      {provision.plan.kind === "ready" ? <ProvisionPlan plan={provision.plan.value} status={status} /> : null}
      {provision.refusal && provision.refusal.asset === null ? (
        <p className="settings-line" role="alert"><span className="settings-error">Stem setup: {provision.refusal.message}</span></p>
      ) : null}
      {declinedModel ? (
        <StateBlock kind="unavailable" title="Stems stay off" detail="You declined the stem model's licence. Decks play the full mix; you can reconsider here at any time." />
      ) : null}
      <h4 className="setup-subhead">Speed on this machine</h4>
      {ready ? <BenchmarkResult benchmark={provision.benchmark} /> : (
        <StateBlock kind="unavailable" title="Measured after the stem model is installed" detail="The benchmark splits a short clip on each accelerator and picks the fastest." />
      )}
    </>
  );
}

function StepBody({ step }: { readonly step: StepId }) {
  switch (step) {
    case "output": return <OutputStep />;
    case "music": return <><p className="setup-lead">Add the folders that hold your music. The library scans them and keeps watching for new songs.</p><MusicFolders /></>;
    case "stems": return <StemsStep />;
    case "analysis": return <><p className="setup-lead">Analyse the library now so every song has its grid, key and waveform before you need it. You can keep working while it runs.</p><AnalysisBatch allowForce={false} intro={false} /></>;
    case "controller": return <><p className="setup-lead">Plug in your controller. Mint Studio picks its mapping by itself; pin another one if you prefer.</p><Controllers learn={false} /></>;
  }
}

const SKIP_TEXT: Readonly<Record<StepId, string>> = {
  output: "Skip: no device, prepare only", music: "Skip for now", stems: "Skip: play without stems", analysis: "Skip: analyse as I go", controller: "Skip: no controller",
};

/**
 * Setup (DESIGN.md, Setup): five steps, each skippable and each with its four states. A Studio sheet: dismissible ("Finish later"), and
 * resumable, since downloads, the scan and the analysis keep running in `SetupFlow` while it is closed.
 */
export function SetupPanel() {
  const services = useServices();
  const sheet = useSheet();
  const say = useHint();
  const flow = setupFlowFor(services);
  const state = useStore(flow.state, (value) => value);
  const outputReady = useStudio((studio) => studio.output !== null && studio.output.mode !== "none");
  const current = state.progress.current;
  const index = STEP_IDS.indexOf(current);
  const heading = useRef<HTMLHeadingElement>(null);
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  const moved = useRef(false);

  useEffect(() => {
    if (moved.current) heading.current?.focus();
    moved.current = false;
  }, [current]);

  const go = (step: StepId) => {
    moved.current = true;
    flow.go(step);
  };
  const finishLater = () => {
    flow.dismiss();
    sheet?.close();
  };
  const onTabKey = (event: KeyboardEvent<HTMLButtonElement>, at: number) => {
    const to = event.key === "ArrowRight" || event.key === "ArrowDown" ? at + 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? at - 1 : event.key === "Home" ? 0 : event.key === "End" ? STEP_IDS.length - 1 : null;
    if (to === null) return;
    event.preventDefault();
    const next = (to + STEP_IDS.length) % STEP_IDS.length;
    tabs.current[next]?.focus();
    flow.go(STEP_IDS[next]!);
  };
  const last = index === STEP_IDS.length - 1;
  const advance = (mark: "done" | "skipped") => {
    if (!last) {
      moved.current = true;
      flow.mark(current, mark);
      return;
    }
    // A step still working (a download, the scan, the batch) is neither skipped nor done: its job keeps running, its chip follows it.
    const skipped = flow.finish(mark, (step) => {
      const now = flow.state.get();
      return stepStatus(step, now, outputReady).tone === "working" ? "working" : finished(step, now, outputReady) ? "done" : "open";
    });
    if (skipped.length > 0) say(`Setup skipped ${listWords(skipped.map((step) => STEP_TITLE[step]))}; reopen it from Settings`);
    sheet?.close();
  };
  const allMarked = STEP_IDS.every((id) => state.progress.marks[id]);

  return (
    <PanelBody label="Setup" className="setup">
      <header className="setup-head">
        <div>
          <h2 className="setup-title">Set up Mint Studio</h2>
          <p className="setup-subtitle">{allMarked ? "Everything is set. Change any step here, or later in Settings." : "Every step can be skipped and changed later in Settings."}</p>
        </div>
        <button type="button" className="studio-button studio-button-ghost" onClick={finishLater}>{allMarked || last ? "Close" : "Finish later"}</button>
      </header>
      <div className="setup-steps" role="tablist" aria-label="Setup steps">
        {STEP_IDS.map((step, at) => {
          const status = stepStatus(step, state, outputReady);
          return (
            <button
              key={step} ref={(node) => { tabs.current[at] = node; }} type="button" role="tab" id={`setup-tab-${step}`} aria-controls="setup-step"
              aria-selected={step === current} tabIndex={step === current ? 0 : -1} className="setup-step" data-tone={status.tone}
              onClick={() => go(step)} onKeyDown={(event) => onTabKey(event, at)}
            >
              <span className="setup-step-number" aria-hidden="true">{status.tone === "failed" ? <Icon name="warning" size={14} /> : TONE_MARK[status.tone] || at + 1}</span>
              <span className="setup-step-text">
                <span className="setup-step-title">{STEP_TITLE[step]}</span>
                <span className="setup-step-status">{status.text || "To do"}</span>
              </span>
            </button>
          );
        })}
      </div>
      <section className="setup-body" role="tabpanel" id="setup-step" aria-labelledby={`setup-tab-${current}`}>
        <h3 className="setup-step-heading" ref={heading} tabIndex={-1}>{index + 1}. {STEP_HEADING[current]}</h3>
        <StepBody step={current} />
      </section>
      <footer className="setup-foot">
        <button type="button" className="studio-button" disabled={index === 0} onClick={() => go(STEP_IDS[index - 1]!)}>Back</button>
        <span className="setup-foot-gap" />
        <button type="button" className="studio-button studio-button-ghost" onClick={() => advance("skipped")}>{SKIP_TEXT[current]}</button>
        <button type="button" className="studio-button studio-button-primary" onClick={() => advance("done")}>{last ? "Finish" : "Continue"}</button>
      </footer>
    </PanelBody>
  );
}
