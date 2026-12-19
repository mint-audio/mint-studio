import { StateBlock } from "@mint-studio/ui";
import { useEffect, useState } from "react";
import { useServices, useStore } from "../../services";
import { ErrorCode } from "./ErrorCode";
import { measuredSecondsPerSong, setupFlowFor, type Load } from "./flow";
import { durationWords } from "./words";

const STAGE_TEXT: Readonly<Record<string, string>> = {
  decode: "reading audio", waveform: "drawing waveforms", loudness: "measuring loudness", grid: "finding the beat grid", key: "finding the key",
  sections: "finding sections", write: "saving",
};

const songs = (count: number) => `${count} ${count === 1 ? "song" : "songs"}`;

/**
 * How many songs a new batch would analyse, and how long that takes at the pace last measured on this machine. Asked again whenever the
 * batch is idle or finished.
 */
function BatchForecast({ asked }: { readonly asked: number }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  const pace = useStore(flow.state, (state) => state.progress.secondsPerSong);
  const [count, setCount] = useState<Load<number>>({ kind: "pending" });
  const [retries, setRetries] = useState(0);
  useEffect(() => {
    let live = true;
    setCount({ kind: "pending" });
    flow.countUnanalysed().then(
      (value) => { if (live) setCount({ kind: "ready", value }); },
      (error: unknown) => {
        if (!live) return;
        const code = typeof error === "object" && error !== null && "code" in error && typeof error.code === "string" ? error.code : null;
        setCount({ kind: "failed", code, message: error instanceof Error ? error.message : String(error) });
      },
    );
    return () => { live = false; };
  }, [flow, asked, retries]);

  switch (count.kind) {
    case "pending": return <p className="settings-line settings-dim" role="status">Counting songs without an analysis…</p>;
    case "failed":
      return (
        <div className="settings-inline" role="alert">
          <span className="settings-line settings-error">Songs without an analysis could not be counted: {count.message}</span>
          <button type="button" className="studio-button" onClick={() => setRetries((n) => n + 1)}>Count again</button>
          <ErrorCode code={count.code} />
        </div>
      );
    case "ready":
      if (count.value === 0) return <p className="settings-line settings-dim" role="status">Every song has an analysis; new songs are analysed as they arrive.</p>;
      return (
        <p className="settings-line" role="status">
          {`${songs(count.value)} need analysis · ${pace === null ? "the time on this machine shows once the first songs are done" : `${durationWords(count.value * pace)} on this machine`}`}
        </p>
      );
  }
}

/** "about 12 min left", from the pace of this batch once a few songs finished, else the pace last measured here. */
function timeLeft(remaining: number, measured: number | null, remembered: number | null): string {
  const pace = measured ?? remembered;
  return pace === null ? "time left shows after the first few songs" : `${durationWords(remaining * pace)} left`;
}

/**
 * The library analysis batch (DESIGN.md, Setup; Settings, Stems and analysis): start, progress with the stage, pause and resume, and the
 * failures by track. `force` re-analyses songs that already have a result.
 */
export function AnalysisBatch({ allowForce, intro }: { readonly allowForce: boolean; readonly intro: boolean }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  const batch = useStore(flow.state, (state) => state.analysis);
  const remembered = useStore(flow.state, (state) => state.progress.secondsPerSong);
  const left = useStore(flow.state, (state) => state.facts.unanalysed);
  const percent = batch.total > 0 ? (batch.done / batch.total) * 100 : 0;
  const startButtons = (
    <>
      <button type="button" className="studio-button studio-button-primary" onClick={() => void flow.analyse(false)}>{left !== null && left > 0 ? `Analyse ${songs(left)}` : "Analyse new songs"}</button>
      {allowForce ? <button type="button" className="studio-button" onClick={() => void flow.analyse(true)}>Re-analyse every song</button> : null}
    </>
  );

  switch (batch.phase) {
    case "idle":
      return (
        <div className="settings-stack">
          {intro ? <p className="settings-line settings-dim">Finds beat grids, keys, sections, energy and loudness, and draws the waveforms. Decks load faster and the library sorts by BPM and key once it ran.</p> : null}
          <BatchForecast asked={0} />
          <div className="settings-actions">{startButtons}</div>
        </div>
      );
    case "starting":
      return <StateBlock kind="pending" title={batch.force ? "Queuing every song" : "Queuing songs without an analysis"} />;
    case "failed":
      return (
        <StateBlock kind="failed" title="Analysis: the batch could not start" detail={batch.error?.message}>
          <button type="button" className="studio-button" onClick={() => void flow.analyse(batch.force)}>Retry</button>
          <ErrorCode code={batch.error?.code} />
        </StateBlock>
      );
    case "done":
      if (batch.total === 0) {
        return (
          <StateBlock kind="empty" title="Every song is already analysed" detail="New songs are analysed as they arrive or when a deck loads them.">
            {allowForce ? <button type="button" className="studio-button" onClick={() => void flow.analyse(true)}>Re-analyse every song</button> : null}
          </StateBlock>
        );
      }
      return (
        <div className="settings-stack">
          <p className="settings-line" role="status">
            <span className="settings-ok" aria-hidden="true">✓</span> Analysed {batch.total - batch.failures.length} of {batch.total} songs
            {batch.failures.length > 0 ? `; ${batch.failures.length} could not be analysed` : ""}.
          </p>
          <Failures />
          <BatchForecast asked={batch.total} />
          <div className="settings-actions">{startButtons}</div>
        </div>
      );
    case "running":
    case "pausing":
    case "paused":
      return (
        <div className="settings-stack">
          <StateBlock
            kind="pending" title={batch.phase === "paused" ? "Analysis paused" : `Analysing ${batch.total} songs`} progress={percent}
            detail={`${batch.done} of ${batch.total} done${batch.phase === "running" ? ` · ${timeLeft(batch.total - batch.done, measuredSecondsPerSong(batch, performance.now()), remembered)}` : ""}${batch.phase === "running" && batch.stage ? ` · now ${STAGE_TEXT[batch.stage] ?? batch.stage}` : ""}${batch.phase === "paused" ? " · the rest waits until you resume" : ""}`}
          >
            {batch.phase === "paused" ? (
              <button type="button" className="studio-button studio-button-primary" onClick={() => void flow.resumeAnalysis()}>Resume</button>
            ) : (
              <button type="button" className="studio-button" disabled={batch.phase === "pausing"} onClick={() => void flow.pauseAnalysis()}>{batch.phase === "pausing" ? "Pausing…" : "Pause"}</button>
            )}
          </StateBlock>
          <Failures />
        </div>
      );
  }
}

function Failures() {
  const services = useServices();
  const failures = useStore(setupFlowFor(services).state, (state) => state.analysis.failures);
  if (failures.length === 0) return null;
  return (
    <details className="settings-details">
      <summary>{failures.length} {failures.length === 1 ? "song" : "songs"} failed</summary>
      <ul className="settings-failures">
        {failures.slice(0, 50).map((failure) => <li key={failure.track}><code className="settings-code">{failure.code}</code> {failure.message}</li>)}
      </ul>
    </details>
  );
}
