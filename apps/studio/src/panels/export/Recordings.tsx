import { StateBlock } from "@mint-studio/ui";
import { useState } from "react";
import { formatTime } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices, useStore, useStudio } from "../../services";
import { baseName, folderOf, formatBytes } from "./labels";
import { recordingsLog, type RecordingEntry } from "./recordingsLog";

const WHEN = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", hourCycle: "h23" });

/** Recording the master output and the recent recordings, each with Reveal (`record.progress`, docs/engine-protocol.md). */
export function Recordings() {
  const services = useServices();
  const { commands, system } = services;
  const log = recordingsLog(services);
  const list = useStore(log.view, (state) => state);
  const recording = useStudio((state) => state.recording);
  const connection = useStudio((state) => state.connection);
  const sampleRate = useStudio((state) => state.output?.sampleRate ?? 48_000);
  const [problem, setProblem] = useState<string | null>(null);
  const live = recording?.state === "recording";

  const toggle = async () => {
    setProblem(null);
    const response = await commands.run("export.record.toggle");
    if (!response.ok) setProblem(`${response.error.domain_code ?? response.error.code}: ${response.error.message}`);
  };
  const reveal = (path: string) => {
    setProblem(null);
    system.reveal(path).catch((error: unknown) => setProblem(`The file manager could not show ${baseName(path)}. ${error instanceof Error ? error.message : String(error)}`));
  };

  return (
    <div className="export-pane">
      <section className="export-section" aria-labelledby="rec-now-title">
        <h3 id="rec-now-title">Record the mix</h3>
        {connection !== "connected" ? (
          <StateBlock kind="unavailable" title="Recording needs the audio engine" detail="The engine is not connected. Recording comes back when it is." />
        ) : (
          <div className="export-recorder" data-live={live || undefined}>
            <span className="export-rec-dot" aria-hidden="true"><Icon name="record" size={14} /></span>
            <div className="export-rec-text" aria-live="polite">
              <strong>{live ? "Recording" : "Not recording"}</strong>
              <span>{live && recording
                ? <>{formatTime(recording.frames / sampleRate)} · {formatBytes(recording.bytes)} · <span title={recording.path}>{baseName(recording.path)}</span></>
                : "Records what the master output plays to a WAV file."}</span>
            </div>
            <button type="button" className={`studio-button${live ? " export-stop" : " studio-button-primary"}`} aria-keyshortcuts="Control+Shift+R" onClick={() => void toggle()}>
              {live ? "Stop recording" : "Start recording"}
            </button>
          </div>
        )}
        <p className="export-line" role={problem ? "alert" : undefined} data-tone={problem ? "bad" : undefined}>
          {problem ? <><Icon name="warning" size={14} />{problem}</> : <>Shortcut <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>R</kbd> starts and stops recording in both workspaces.</>}
        </p>
      </section>

      <section className="export-section" aria-labelledby="rec-list-title">
        <h3 id="rec-list-title">Recent recordings</h3>
        {list.state === "pending" ? (
          <div role="status" aria-label="Loading recordings" data-state="pending">
            {Array.from({ length: 3 }, (_, at) => <span key={at} className="studio-skeleton export-skeleton-row" aria-hidden="true" />)}
          </div>
        ) : (
          <>
            {list.state === "failed" ? <StateBlock kind="failed" title="Recordings list" detail={list.message} /> : null}
            {list.entries.length === 0 ? (
              <StateBlock kind="empty" title="No recordings yet" detail="Start recording above, or press Ctrl Shift R while you play." />
            ) : (
              <ul className="export-recordings" aria-label="Recent recordings">
                {list.entries.map((entry) => <RecordingRow key={entry.path} entry={entry} onReveal={() => reveal(entry.path)} />)}
              </ul>
            )}
          </>
        )}
      </section>
    </div>
  );
}

function RecordingRow({ entry, onReveal }: { entry: RecordingEntry; onReveal: () => void }) {
  const name = baseName(entry.path);
  return (
    <li className="export-recording" data-failed={entry.failed || undefined}>
      <Icon name={entry.failed ? "warning" : "wave"} size={18} />
      <div className="export-recording-text">
        <span className="export-recording-name" title={entry.path}>{name}</span>
        <span className="export-recording-meta">
          {entry.failed ? <span className="studio-badge studio-badge-danger">Failed</span> : null}
          <span>{formatTime(entry.seconds)}</span>
          <span>{formatBytes(entry.bytes)}</span>
          <span>{WHEN.format(new Date(entry.endedAt))}</span>
          {folderOf(entry.path) ? <span className="export-recording-folder" title={folderOf(entry.path)}>{folderOf(entry.path)}</span> : null}
        </span>
      </div>
      <button type="button" className="studio-button" aria-label={`Reveal ${name}`} onClick={onReveal}><Icon name="folder" size={16} />Reveal</button>
    </li>
  );
}
