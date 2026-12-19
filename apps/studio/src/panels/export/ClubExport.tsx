import { SegmentedControl, StateBlock } from "@mint-studio/ui";
import { useState } from "react";
import type { CrateNode } from "../../bridge/library";
import { Icon } from "../../components/Icon";
import { useServices, useStore } from "../../services";
import { useHint } from "../../shell/hints";
import { exportForm, scopeOf, type ExportForm } from "./exportForm";
import { jobTracker } from "./jobs";
import { JobStatus } from "./JobStatus";
import { exportFolder, LIBRARY_ERROR_HINT } from "./labels";
import { ClubReport, ReportSlot } from "./Reports";
import { useScopeStats, type ScopeStatsLoad } from "./scopeStats";
import { ScopePicker, useCrateTree } from "./ScopePicker";

/** Checks the library makes before copying, shown on the target line (docs/library.md, Export for club: Checks before copying). */
const TARGET_CODES = ["target_invalid", "no_space"] as const;

const NO_NODES: readonly CrateNode[] = [];

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** What the chosen scope holds, under the picker: its distinct tracks, the crate entries that repeat one, and saved edits. */
function ScopeLine({ load }: { load: ScopeStatsLoad | null }) {
  if (!load) return null;
  if (load.state === "pending") return <p className="export-note" role="status">Counting the tracks in this choice…</p>;
  if (load.state === "failed") return <p className="export-line" role="alert" data-tone="bad"><Icon name="warning" size={14} />The tracks could not be counted: {load.message}</p>;
  const { tracks, entries, withEdits } = load.stats;
  const repeats = entries - tracks;
  return (
    <p className="export-note" role="status">
      <strong>{plural(tracks, "track")}</strong>
      {repeats > 0 ? ` from ${plural(entries, "crate entry", "crate entries")}: ${repeats} ${repeats === 1 ? "repeats a track" : "repeat tracks"} already in another chosen crate, copied once.` : "."}
      {withEdits > 0 ? ` ${plural(withEdits, "track has", "tracks have")} saved edits.` : ""}
    </p>
  );
}

/**
 * Prepare for rekordbox: copy the chosen tracks and a rekordbox XML to a stick or folder, then the report (DESIGN.md, Export). The DJ
 * finishes the stick in rekordbox (ADR 0007: Mint Studio writes no CDJ database), so the flow is named for what it does.
 */
export function ClubExport() {
  const services = useServices();
  const { library, system, view } = services;
  const formStore = exportForm(services);
  const form = useStore(formStore, (state) => state.club);
  const selection = useStore(view, (state) => state.selection.tracks);
  const say = useHint();
  const tracker = jobTracker(services, "club_export");
  const job = useStore(tracker.view, (state) => state);
  const [pickProblem, setPickProblem] = useState<string | null>(null);
  const busy = job.phase === "starting" || job.phase === "running";
  const set = (change: Partial<ExportForm["club"]>) => formStore.update((state) => ({ ...state, club: { ...state.club, ...change } }));
  const scope = scopeOf(form.scope, form.nodes, selection);
  const [tree] = useCrateTree();
  const stats = useScopeStats(library, scope, tree.state === "ready" ? tree.nodes : form.scope === "nodes" ? null : NO_NODES);
  const ready = stats?.state === "ready" ? stats.stats : null;
  const renderEdits = form.renderEdits ?? (ready ? ready.withEdits > 0 : false);
  const targetProblem = job.phase === "failed" && (TARGET_CODES as readonly string[]).includes(job.code) ? job : null;

  const choose = async () => {
    setPickProblem(null);
    try {
      const target = await system.pickFolder({ title: "Prepare for rekordbox on…" });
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
    set({ startedWith: ready });
    void tracker.start("export.club", {
      target: form.target, scope, profile: form.profile, render_edits: renderEdits, skip_unsupported: form.profile === "cdj-safe" && form.skipUnsupported,
    }, say);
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

      <ScopePicker legend="What to export" choice={form.scope} nodes={form.nodes} allowTracks disabled={busy}
        onChange={(choice, nodes) => set({ scope: choice, nodes })} />
      <ScopeLine load={stats} />

      <fieldset className="export-options" disabled={busy}>
        <legend className="section-label">Player profile</legend>
        <SegmentedControl label="Player profile" disabled={busy} value={form.profile} onChange={(profile) => set({ profile })}
          options={[{ value: "cdj-safe", label: "CDJ-safe" }, { value: "any", label: "Any player" }]} />
        <p className="export-note">{form.profile === "cdj-safe"
          ? "Checks every file against what CDJs play: MP3, AAC, WAV and AIFF at 44.1 or 48 kHz pass. FLAC and ALAC are copied and flagged: only newer players read them. Audio is copied as it is, never converted."
          : "Copies everything as it is and checks nothing."}</p>
        <label className="export-check">
          <input type="checkbox" checked={renderEdits} onChange={(event) => set({ renderEdits: event.target.checked })} />
          <span>Render edits<small>{ready && ready.withEdits > 0 && form.renderEdits === null
            ? `On because ${plural(ready.withEdits, "track", "tracks")} here ${ready.withEdits === 1 ? "has" : "have"} saved edits. `
            : ""}Each saved edit becomes an extra WAV track, rendered from the track's split stems when it has them, otherwise from its full mix.</small></span>
        </label>
        <label className="export-check">
          <input type="checkbox" checked={form.profile === "cdj-safe" && form.skipUnsupported} disabled={form.profile !== "cdj-safe"} onChange={(event) => set({ skipUnsupported: event.target.checked })} />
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
            <JobStatus tracker={tracker} verb="Preparing for rekordbox" unit="tracks" inline={TARGET_CODES} />
            {busy ? null : (
              <button type="button" className="studio-button studio-button-primary export-go" onClick={start}>
                <Icon name="forward" size={16} />Prepare for rekordbox
              </button>
            )}
          </>
        )}
        {job.phase === "finished" ? (
          <ReportSlot load={job.report}>
            {(report) => (
              <ClubReport report={report} cancelled={job.state === "cancelled"} startedWith={form.startedWith} onReveal={() => void system.reveal(exportFolder(report.target))} />
            )}
          </ReportSlot>
        ) : null}
      </div>
    </div>
  );
}
