import { StateBlock } from "@mint-studio/ui";
import { useState } from "react";
import { Icon } from "../../components/Icon";
import { useServices, useStore } from "../../services";
import { exportForm, scopeOf, type ExportForm } from "./exportForm";
import { jobTracker } from "./jobs";
import { JobStatus } from "./JobStatus";
import { exportFolder, LIBRARY_ERROR_HINT } from "./labels";
import { ClubReport, ReportSlot } from "./Reports";
import { ScopePicker } from "./ScopePicker";

/** Checks the library makes before copying, shown on the target line (docs/library.md, Export for club: Checks before copying). */
const TARGET_CODES = ["target_invalid", "no_space"] as const;

/** Export for club: copy the chosen tracks and a rekordbox XML to a stick or folder, then the report (DESIGN.md, Export). */
export function ClubExport() {
  const services = useServices();
  const { system, view } = services;
  const formStore = exportForm(services);
  const form = useStore(formStore, (state) => state.club);
  const selection = useStore(view, (state) => state.selection.tracks);
  const tracker = jobTracker(services, "club_export");
  const job = useStore(tracker.view, (state) => state);
  const [pickProblem, setPickProblem] = useState<string | null>(null);
  const busy = job.phase === "starting" || job.phase === "running";
  const set = (change: Partial<ExportForm["club"]>) => formStore.update((state) => ({ ...state, club: { ...state.club, ...change } }));
  const scope = scopeOf(form.scope, form.nodes, selection);
  const targetProblem = job.phase === "failed" && (TARGET_CODES as readonly string[]).includes(job.code) ? job : null;

  const choose = async () => {
    setPickProblem(null);
    try {
      const target = await system.pickFolder({ title: "Export for club to…" });
      if (target) {
        set({ target });
        tracker.reset();
      }
    } catch (error) {
      setPickProblem(error instanceof Error ? error.message : String(error));
    }
  };

  const start = () => {
    if (!form.target || !scope) return;
    void tracker.start("export.club", {
      target: form.target, scope, profile: form.profile, render_edits: form.renderEdits, skip_unsupported: form.skipUnsupported,
    });
  };

  return (
    <div className="export-pane">
      <div className="export-field">
        <span className="section-label" id="club-target-label">Target folder or drive</span>
        <div className="export-target" data-problem={targetProblem ? true : undefined}>
          <Icon name="folder" size={18} />
          <span className="export-path" aria-labelledby="club-target-label" title={form.target ?? undefined}>{form.target ?? "None chosen"}</span>
          <button type="button" className="studio-button" disabled={busy} onClick={() => void choose()}>{form.target ? "Change…" : "Choose…"}</button>
        </div>
        <p className="export-line" role={targetProblem || pickProblem ? "alert" : undefined} data-tone={targetProblem || pickProblem ? "bad" : undefined}>
          {targetProblem ? <><Icon name="warning" size={14} />Library: {targetProblem.code}. {targetProblem.message} {LIBRARY_ERROR_HINT[targetProblem.code]}</>
            : pickProblem ? <><Icon name="warning" size={14} />The folder picker failed: {pickProblem}</>
            : form.target ? <>Writes <code>{exportFolder(form.target)}</code>. Free space and the file system are checked before anything is copied.</> : null}
        </p>
      </div>

      <ScopePicker name="club-scope" legend="What to export" choice={form.scope} nodes={form.nodes} allowTracks disabled={busy}
        onChange={(choice, nodes) => set({ scope: choice, nodes })} />

      <fieldset className="export-options" disabled={busy}>
        <legend className="section-label">Player profile</legend>
        <div className="export-segments" role="radiogroup" aria-label="Player profile">
          <label className="export-segment"><input type="radio" name="club-profile" checked={form.profile === "cdj-safe"} onChange={() => set({ profile: "cdj-safe" })} /><span>CDJ-safe</span></label>
          <label className="export-segment"><input type="radio" name="club-profile" checked={form.profile === "any"} onChange={() => set({ profile: "any" })} /><span>Any player</span></label>
        </div>
        <p className="export-note">{form.profile === "cdj-safe"
          ? "Checks formats and sample rates against what CDJs play: MP3, AAC, WAV and AIFF at 44.1 or 48 kHz pass; others are flagged."
          : "Copies everything as it is and checks nothing."}</p>
        <label className="export-check">
          <input type="checkbox" checked={form.renderEdits} onChange={(event) => set({ renderEdits: event.target.checked })} />
          <span>Render edits<small>Each saved edit becomes an extra WAV track, rendered from the track's split stems.</small></span>
        </label>
        <label className="export-check">
          <input type="checkbox" checked={form.skipUnsupported} disabled={form.profile !== "cdj-safe"} onChange={(event) => set({ skipUnsupported: event.target.checked })} />
          <span>Skip formats CDJs cannot play<small>{form.profile === "cdj-safe" ? "Leaves OGG, Opus, WMA, APE, WavPack and DSD files off the stick." : "Only with the CDJ-safe profile."}</small></span>
        </label>
      </fieldset>

      <div className="export-run">
        {!form.target ? (
          <StateBlock kind="unavailable" title="Choose where to export" detail="Pick a USB stick, a drive or a folder. Mint Studio writes a MintStudio folder there.">
            <button type="button" className="studio-button" onClick={() => void choose()}>Choose a folder…</button>
          </StateBlock>
        ) : !scope ? (
          <StateBlock kind="empty" title="Nothing selected" detail={form.scope === "tracks" ? "Select tracks in the library, or choose another option above." : "Tick at least one crate or folder, or choose Whole library."} />
        ) : (
          <>
            <JobStatus tracker={tracker} verb="Exporting for club" unit="tracks" inline={TARGET_CODES} />
            {busy ? null : (
              <button type="button" className="studio-button studio-button-primary export-go" onClick={start}>
                <Icon name="forward" size={16} />Export for club
              </button>
            )}
          </>
        )}
        {job.phase === "finished" ? (
          <ReportSlot load={job.report}>
            {(report) => (
              <ClubReport report={report} cancelled={job.state === "cancelled"} onReveal={() => void system.reveal(exportFolder(report.target))} />
            )}
          </ReportSlot>
        ) : null}
      </div>
    </div>
  );
}
