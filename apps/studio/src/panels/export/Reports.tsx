import { StateBlock } from "@mint-studio/ui";
import { useEffect, useRef, type ReactNode } from "react";
import type { ExportReport, ExportReportItem, ExportSkipReason, ExportWarningCode, RekordboxReport, RekordboxWarningCode } from "../../bridge/library";
import { Icon } from "../../components/Icon";
import type { ReportLoad } from "./jobs";
import { EXPORT_WARNING, formatBytes, REKORDBOX_LOST, REKORDBOX_WARNING, SKIP_REASON } from "./labels";

export function Tiles({ tiles, label }: { tiles: readonly (readonly [string, string | number, ("warn" | "bad" | undefined)?])[]; label: string }) {
  return (
    <dl className="export-tiles" aria-label={label}>
      {tiles.map(([name, value, tone]) => (
        <div key={name} className="export-tile" data-tone={tone}>
          <dt>{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function Group({ tone, title, count, children }: { tone: "warn" | "skip"; title: string; count: number; children: ReactNode }) {
  return (
    <details className="export-group" data-tone={tone}>
      <summary>
        <Icon name={tone === "skip" ? "x" : "warning"} size={16} />
        <span className="export-group-title">{title}</span>
        <span className="export-group-kind">{tone === "skip" ? "Skipped" : "Warning"}</span>
        <span className="export-group-count">{count}</span>
      </summary>
      {children}
    </details>
  );
}

/** The library's message for a report-wide warning, after its label unless it already says the same thing. */
export function warningText(title: string, message: string): { readonly title: string | null; readonly message: string } {
  const plain = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
  return plain(message).startsWith(plain(title)) ? { title: null, message } : { title, message };
}

const itemName = (item: ExportReportItem) => `${item.artist ? `${item.artist} – ` : ""}${item.title}`;

/** Club export report: totals, then items grouped by code, warnings first then skips, each opening to its tracks (DESIGN.md, Export). */
export function ClubReport({ report, cancelled, onReveal }: { report: ExportReport; cancelled: boolean; onReveal: () => void }) {
  const warnings = new Map<ExportWarningCode, ExportReportItem[]>();
  const skips = new Map<ExportSkipReason, ExportReportItem[]>();
  for (const item of report.items) {
    for (const code of item.warnings) warnings.set(code, [...(warnings.get(code) ?? []), item]);
    if (item.action === "skipped" && item.reason) skips.set(item.reason, [...(skips.get(item.reason) ?? []), item]);
  }
  const global = report.warnings.filter((warning) => !warnings.has(warning.code));
  const { totals } = report;
  return (
    <section className="export-report" aria-label="Export report">
      <header className="export-report-head">
        <span className={`export-report-mark${cancelled ? " export-report-mark-warn" : ""}`}><Icon name={cancelled ? "warning" : "check"} size={18} /></span>
        <div>
          <h4>{cancelled ? "Export cancelled" : "Export finished"}</h4>
          <p>{cancelled ? "The XML and the report cover what was copied before the cancel." : `Import MintStudio/rekordbox.xml into rekordbox, then export to the stick from there.`}</p>
        </div>
        <button type="button" className="studio-button studio-button-primary" onClick={onReveal}><Icon name="folder" size={16} />Open folder</button>
      </header>
      <Tiles label="Totals" tiles={[
        ["Copied", totals.copied], ["Rendered edits", totals.rendered], ["Up to date", totals.up_to_date],
        ["Skipped", totals.skipped, totals.skipped > 0 ? "bad" : undefined], ["Playlists", totals.playlists], ["Written", formatBytes(totals.bytes_copied)],
      ]} />
      {warnings.size + skips.size + global.length === 0 ? <p className="export-clean"><Icon name="check" size={16} />Every track copied with no warnings.</p> : (
        <div className="export-groups">
          {global.map((warning) => {
            const text = warningText(EXPORT_WARNING[warning.code], warning.message);
            return (
              <p key={warning.code} className="export-global" data-tone="warn">
                <Icon name="warning" size={16} /><span>{text.title ? <><strong>{text.title}.</strong> </> : null}{text.message}</span>
              </p>
            );
          })}
          {[...warnings].map(([code, items]) => (
            <Group key={code} tone="warn" title={EXPORT_WARNING[code]} count={items.length}>
              <ul className="export-items">{items.map((item) => <li key={`${item.track}-${item.edit_list ?? ""}`} title={item.target_path}>{itemName(item)}</li>)}</ul>
            </Group>
          ))}
          {[...skips].map(([reason, items]) => (
            <Group key={reason} tone="skip" title={SKIP_REASON[reason]} count={items.length}>
              <ul className="export-items">{items.map((item) => <li key={`${item.track}-${item.edit_list ?? ""}`}>{itemName(item)}</li>)}</ul>
            </Group>
          ))}
        </div>
      )}
    </section>
  );
}

/** rekordbox import or export report: what was added, updated and written, what could not be carried, and the warnings by code. */
export function RekordboxReportView({ report, onReveal, revealLabel }: { report: RekordboxReport; onReveal: () => void; revealLabel: string }) {
  const { counts } = report;
  const byCode = new Map<RekordboxWarningCode, RekordboxReport["warnings"][number][]>();
  for (const warning of report.warnings) byCode.set(warning.code, [...(byCode.get(warning.code) ?? []), warning]);
  const importing = report.direction === "import";
  return (
    <section className="export-report" aria-label={importing ? "Import report" : "Export report"}>
      <header className="export-report-head">
        <span className="export-report-mark"><Icon name="check" size={18} /></span>
        <div>
          <h4>{importing ? "Import finished" : "Export finished"}</h4>
          <p title={report.file}>{importing ? `From ${report.product ? `${report.product}, ` : ""}` : "To "}{report.file}</p>
        </div>
        <button type="button" className="studio-button" onClick={onReveal}><Icon name="folder" size={16} />{revealLabel}</button>
      </header>
      <Tiles label="Counts" tiles={importing ? [
        ["Added", counts.tracks_created], ["Updated", counts.tracks_matched], ["Files missing", counts.tracks_file_missing, counts.tracks_file_missing > 0 ? "warn" : undefined],
        ["Playlists", counts.playlists], ["Hot cues", counts.hot_cues], ["Grids", counts.grids],
      ] : [
        ["Tracks", counts.tracks], ["Playlists", counts.playlists], ["Folders", counts.folders], ["Hot cues", counts.hot_cues], ["Loops", counts.loops], ["Grids", counts.grids],
      ]} />
      <p className="export-note">
        {counts.memory_cues} memory cues{importing ? `, ${counts.memory_cues_deduplicated} repeats of hot cues dropped` : ""}, {counts.loops} loops, {counts.playlist_entries} playlist entries in {counts.folders} {counts.folders === 1 ? "folder" : "folders"}.
      </p>
      {report.lost.length > 0 ? (
        <div className="export-lost">
          <h5 className="section-label">Not carried over</h5>
          <ul>{report.lost.map((lost) => <li key={lost.what}><span>{REKORDBOX_LOST[lost.what]}</span><span className="export-group-count">{lost.count}</span></li>)}</ul>
        </div>
      ) : null}
      {byCode.size > 0 ? (
        <div className="export-groups">
          {[...byCode].map(([code, list]) => (
            <Group key={code} tone="warn" title={REKORDBOX_WARNING[code]} count={list.length}>
              <ul className="export-items">{list.map((warning, at) => <li key={at}>{warning.message}{warning.xml_track_id ? <span className="export-muted"> · TrackID {warning.xml_track_id}</span> : null}</li>)}</ul>
            </Group>
          ))}
        </div>
      ) : <p className="export-clean"><Icon name="check" size={16} />No warnings.</p>}
    </section>
  );
}

/**
 * A finished job's report, with its own pending and failed states. When the report arrives while the sheet is open it is scrolled into
 * view, so a DJ watching the form's top sees the job end; reopening the sheet on an old report leaves the scroll alone.
 */
export function ReportSlot<R>({ load, children }: { load: ReportLoad<R> | null; children: (report: R, path: string) => ReactNode }) {
  const slot = useRef<HTMLDivElement>(null);
  const arrived = useRef(load?.state !== "ready");
  const state = load?.state ?? "none";
  useEffect(() => {
    if (state === "pending") arrived.current = true;
    if (state === "ready" && arrived.current) {
      arrived.current = false;
      const reduced = document.documentElement.dataset["reducedMotion"] === "true";
      slot.current?.scrollIntoView?.({ block: "start", behavior: reduced ? "auto" : "smooth" });
    }
  }, [state]);
  return (
    <div ref={slot} className="export-report-slot">
      {!load ? <StateBlock kind="unavailable" title="No report" detail="The library wrote no report for this job." />
        : load.state === "pending" ? <StateBlock kind="pending" title="Reading the report" />
        : load.state === "failed" ? <StateBlock kind="failed" title="Report could not be read" detail={load.message} />
        : children(load.report, load.path)}
    </div>
  );
}
