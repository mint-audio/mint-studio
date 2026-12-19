import { useMemo, useState } from "react";
import { Icon } from "../../components/Icon";
import { useServices, useStore } from "../../services";
import { useHint } from "../../shell/hints";
import { exportForm, scopeOf, type ExportForm } from "./exportForm";
import { jobTracker } from "./jobs";
import { JobStatus } from "./JobStatus";
import { IMPORT_NEVER_CARRIED } from "./labels";
import { ReportSlot, RekordboxReportView } from "./Reports";
import { flattenTree, ScopePicker, useCrateTree } from "./ScopePicker";

const XML = [{ name: "rekordbox XML", extensions: ["xml"] }] as const;

const CONFLICT = {
  merge: "Merge: keep my cues and fields, fill what is empty from the XML",
  prefer_xml: "Prefer the XML: its cues, grids and fields win",
  keep_library: "Keep my library: nothing I have is changed",
} as const;

/** rekordbox XML: import a collection with its report, export the library or chosen crates (docs/library.md, rekordbox XML). */
export function RekordboxExchange() {
  return (
    <div className="export-pane">
      <ImportSection />
      <ExportSection />
    </div>
  );
}

function PathLine({ label, path, empty, onPick, disabled }: { label: string; path: string | null; empty: string; onPick: () => void; disabled: boolean }) {
  return (
    <div className="export-target">
      <Icon name="list" size={18} />
      <span className="export-path" aria-label={label} title={path ?? undefined}>{path ?? empty}</span>
      <button type="button" className="studio-button" disabled={disabled} onClick={onPick}>{path ? "Change…" : "Choose…"}</button>
    </div>
  );
}

function ImportSection() {
  const services = useServices();
  const { system } = services;
  const formStore = exportForm(services);
  const form = useStore(formStore, (state) => state.rbImport);
  const say = useHint();
  const tracker = jobTracker(services, "rekordbox_import");
  const job = useStore(tracker.view, (state) => state);
  const [tree] = useCrateTree();
  const folders = useMemo(() => (tree.state === "ready" ? flattenTree(tree.nodes).filter((row) => row.node.kind === "folder") : []), [tree]);
  const [pickProblem, setPickProblem] = useState<string | null>(null);
  const busy = job.phase === "starting" || job.phase === "running";
  const set = (change: Partial<ExportForm["rbImport"]>) => formStore.update((state) => ({ ...state, rbImport: { ...state.rbImport, ...change } }));
  const mapRows = form.pathMap;
  const setRow = (at: number, change: Partial<(typeof mapRows)[number]>) => set({ pathMap: mapRows.map((row, n) => (n === at ? { ...row, ...change } : row)) });

  const pick = async () => {
    setPickProblem(null);
    try {
      const path = await system.pickFile({ title: "Import a rekordbox collection XML", filters: XML });
      if (path) {
        set({ path });
        tracker.reset();
      }
    } catch (error) {
      setPickProblem(error instanceof Error ? error.message : String(error));
    }
  };

  const start = () => {
    if (!form.path) return;
    const pathMap = form.pathMap.filter((row) => row.from.trim() && row.to.trim());
    void tracker.start("library.import_rekordbox", {
      path: form.path, on_conflict: form.onConflict, grids: form.grids,
      ...(form.offsetMs !== 0 ? { offset_ms: form.offsetMs } : {}),
      ...(pathMap.length > 0 ? { path_map: pathMap } : {}),
      ...(form.intoFolder ? { into_folder: form.intoFolder } : {}),
    }, say);
  };

  return (
    <section className="export-section" aria-labelledby="rb-import-title">
      <h3 id="rb-import-title">Import from rekordbox</h3>
      <PathLine label="Collection XML to import" path={form.path} empty="No XML chosen" onPick={() => void pick()} disabled={busy} />
      {pickProblem ? <p className="export-line" role="alert" data-tone="bad"><Icon name="warning" size={14} />The file picker failed: {pickProblem}</p> : null}

      <fieldset className="export-options" disabled={busy}>
        <legend className="visually-hidden">Import options</legend>
        <label className="field">
          When a track is in both
          <select className="studio-input" value={form.onConflict} onChange={(event) => set({ onConflict: event.target.value as ExportForm["rbImport"]["onConflict"] })}>
            {Object.entries(CONFLICT).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </label>
        <div className="export-grid-2">
          <label className="field">
            Beat grids
            <select className="studio-input" value={form.grids} onChange={(event) => set({ grids: event.target.value as ExportForm["rbImport"]["grids"] })}>
              <option value="import">{form.onConflict === "prefer_xml" ? "Take rekordbox's grids, over grids you edited (not locked ones)" : "Take rekordbox's grids where you have not edited one"}</option>
              <option value="keep_analysis">Keep Mint Studio's analysis</option>
            </select>
          </label>
          <label className="field">
            Cue and grid offset (ms)
            <input className="studio-input" type="number" step={1} min={-500} max={500} value={form.offsetMs}
              onChange={(event) => set({ offsetMs: Number.isFinite(event.target.valueAsNumber) ? Math.round(event.target.valueAsNumber) : 0 })} />
          </label>
        </div>
        <label className="field">
          Place playlists in
          <select className="studio-input" value={form.intoFolder ?? ""} onChange={(event) => set({ intoFolder: event.target.value || null })}>
            <option value="">A new folder “rekordbox” with today’s date and time, at the top</option>
            {folders.map(({ node, depth }) => <option key={node.uid} value={node.uid}>{`${" ".repeat(depth * 2)}${node.name}`}</option>)}
          </select>
        </label>
        <div className="export-map">
          <span className="section-label">Moved music folders</span>
          <p className="export-note">When the XML comes from another computer, map its music folder to where the files are now.</p>
          {mapRows.map((row, at) => (
            <div key={at} className="export-map-row">
              <input className="studio-input" aria-label={`Folder in the XML, row ${at + 1}`} placeholder="D:\Music" value={row.from} onChange={(event) => setRow(at, { from: event.target.value })} />
              <Icon name="right" size={16} />
              <input className="studio-input" aria-label={`Folder here, row ${at + 1}`} placeholder="/Users/me/Music" value={row.to} onChange={(event) => setRow(at, { to: event.target.value })} />
              <button type="button" className="studio-button studio-button-ghost" aria-label={`Remove mapping ${at + 1}`} onClick={() => set({ pathMap: mapRows.filter((_, n) => n !== at) })}>
                <Icon name="x" size={16} />
              </button>
            </div>
          ))}
          <button type="button" className="studio-button studio-button-ghost export-add" disabled={mapRows.length >= 64} onClick={() => set({ pathMap: [...mapRows, { from: "", to: "" }] })}>
            <Icon name="plus" size={16} />Add a folder mapping
          </button>
        </div>
      </fieldset>

      <p className="export-note export-never">
        <Icon name="warning" size={14} />
        <span>rekordbox XML never carries: {IMPORT_NEVER_CARRIED.join(", ")}. The report after the import lists what was added, updated and lost.</span>
      </p>

      <div className="export-run">
        <JobStatus tracker={tracker} verb="Importing" unit="tracks" />
        {busy ? null : (
          <button type="button" className="studio-button studio-button-primary export-go" disabled={!form.path} onClick={start}
            title={form.path ? undefined : "Choose a rekordbox XML first"}>
            Import collection
          </button>
        )}
        {job.phase === "finished" ? (
          <ReportSlot load={job.report}>
            {(report, path) => <RekordboxReportView report={report} revealLabel="Show report" onReveal={() => void system.reveal(path)} />}
          </ReportSlot>
        ) : null}
      </div>
    </section>
  );
}

function ExportSection() {
  const services = useServices();
  const { system } = services;
  const formStore = exportForm(services);
  const form = useStore(formStore, (state) => state.rbExport);
  const say = useHint();
  const tracker = jobTracker(services, "rekordbox_export");
  const job = useStore(tracker.view, (state) => state);
  const [pickProblem, setPickProblem] = useState<string | null>(null);
  const busy = job.phase === "starting" || job.phase === "running";
  const set = (change: Partial<ExportForm["rbExport"]>) => formStore.update((state) => ({ ...state, rbExport: { ...state.rbExport, ...change } }));
  const scope = scopeOf(form.scope, form.nodes, []);

  const pick = async () => {
    setPickProblem(null);
    try {
      const path = await system.pickSaveFile({ title: "Export rekordbox XML", defaultName: "mint-studio-collection.xml", filters: XML });
      if (path) {
        set({ path });
        tracker.reset();
      }
    } catch (error) {
      setPickProblem(error instanceof Error ? error.message : String(error));
    }
  };

  const start = () => {
    if (!form.path || !scope) return;
    void tracker.start("library.export_rekordbox", { path: form.path, scope, tags_to_comment: form.tagsToComment }, say);
  };

  return (
    <section className="export-section" aria-labelledby="rb-export-title">
      <h3 id="rb-export-title">Export to rekordbox</h3>
      <PathLine label="XML file to write" path={form.path} empty="No file chosen" onPick={() => void pick()} disabled={busy} />
      {pickProblem ? <p className="export-line" role="alert" data-tone="bad"><Icon name="warning" size={14} />The file picker failed: {pickProblem}</p> : null}
      <ScopePicker legend="What to export" choice={form.scope} nodes={form.nodes} allowTracks={false} disabled={busy}
        onChange={(choice, nodes) => set({ scope: choice === "tracks" ? "all" : choice, nodes })} />
      <label className="export-check">
        <input type="checkbox" checked={form.tagsToComment} disabled={busy} onChange={(event) => set({ tagsToComment: event.target.checked })} />
        <span>Write tags into the comment<small>rekordbox XML has no tags; this appends them as “/* Tag1 / Tag2 */”.</small></span>
      </label>
      <div className="export-run">
        <JobStatus tracker={tracker} verb="Exporting XML" unit="tracks" />
        {busy ? null : (
          <button type="button" className="studio-button studio-button-primary export-go" disabled={!form.path || !scope} onClick={start}
            title={!form.path ? "Choose where to save first" : !scope ? "Tick a crate or folder first" : undefined}>
            Export XML
          </button>
        )}
        {job.phase === "finished" ? (
          <ReportSlot load={job.report}>
            {(report) => <RekordboxReportView report={report} revealLabel="Show file" onReveal={() => void system.reveal(report.file)} />}
          </ReportSlot>
        ) : null}
      </div>
    </section>
  );
}
