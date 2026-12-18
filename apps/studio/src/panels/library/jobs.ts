import type { AnalysisBridge, AnalysisEvent } from "../../bridge/analysis";
import type { HostBridge } from "../../bridge/host";
import type { Uid } from "../../bridge/library";
import { Store } from "../../state/store";

/** A track's running or last failed job, as its row shows it (DESIGN.md, Library: analysis and stems status per row). */
export type RowJob =
  | { readonly state: "queued" }
  | { readonly state: "running"; readonly fraction: number; readonly stage: string }
  | { readonly state: "failed"; readonly code: string; readonly message: string };

export interface RowJobs {
  readonly analysis: Readonly<Record<Uid, RowJob>>;
  readonly stems: Readonly<Record<Uid, RowJob>>;
  /** Deck-priority analysis jobs running now (a deck analysing the track it loaded), whoever started them. */
  readonly deckJobs: number;
}

const STAGE_WORDS: Readonly<Record<string, string>> = {
  decode: "Decoding", waveform: "Waveform", loudness: "Loudness", grid: "Beat grid", key: "Key", sections: "Sections", write: "Saving",
  load: "Loading model", split: "Splitting", encode: "Encoding",
};

/**
 * Follows the analysis and stem jobs the library started, by job id, so each row can show its progress. One per window: it outlives
 * the panel, so a workspace switch keeps the progress (jobs keep running, DESIGN.md, Switching).
 */
export class JobTracker {
  readonly state = new Store<RowJobs>({ analysis: {}, stems: {}, deckJobs: 0 });
  private readonly analysisJobs = new Map<string, Uid>();
  private readonly deckJobs = new Set<string>();
  private readonly stemJobs = new Map<string, Uid>();

  constructor(analysis: AnalysisBridge, host: HostBridge) {
    analysis.subscribe((event) => {
      this.followDeckJob(event);
      const uid = this.analysisJobs.get(event.job_id);
      if (!uid) return;
      switch (event.type) {
        case "analysis.started": return this.put("analysis", uid, { state: "running", fraction: 0, stage: "Starting" });
        case "analysis.progress": return this.put("analysis", uid, { state: "running", fraction: event.fraction, stage: STAGE_WORDS[event.stage] ?? event.stage });
        case "analysis.waveform": return;
        case "analysis.failed":
          this.analysisJobs.delete(event.job_id);
          return this.put("analysis", uid, { state: "failed", code: event.error_code, message: event.message });
        case "analysis.done":
        case "analysis.cancelled":
          this.analysisJobs.delete(event.job_id);
          return this.put("analysis", uid, null);
      }
    });
    host.onStemJob((event) => {
      const uid = this.stemJobs.get(event.job_id);
      if (!uid) return;
      switch (event.type) {
        case "stems.progress": return this.put("stems", uid, { state: "running", fraction: event.fraction, stage: STAGE_WORDS[event.stage] ?? event.stage });
        case "stems.failed":
          this.stemJobs.delete(event.job_id);
          return this.put("stems", uid, { state: "failed", code: event.error_code, message: event.message });
        case "stems.done":
        case "stems.cancelled":
          this.stemJobs.delete(event.job_id);
          return this.put("stems", uid, null);
        default:
          return undefined;
      }
    });
  }

  private followDeckJob(event: AnalysisEvent): void {
    const before = this.deckJobs.size;
    if (event.type === "analysis.started" && event.priority === "deck") this.deckJobs.add(event.job_id);
    else if (event.type === "analysis.done" || event.type === "analysis.failed" || event.type === "analysis.cancelled") this.deckJobs.delete(event.job_id);
    if (this.deckJobs.size !== before) this.state.update((all) => ({ ...all, deckJobs: this.deckJobs.size }));
  }

  /** Jobs the analysis queue accepted (`analysis.run`'s answer). */
  analysing(jobs: readonly { readonly job_id: string; readonly track: Uid }[]): void {
    for (const job of jobs) {
      this.analysisJobs.set(job.job_id, job.track);
      this.put("analysis", job.track, { state: "queued" });
    }
  }

  splitting(jobId: string, track: Uid): void {
    this.stemJobs.set(jobId, track);
    this.put("stems", track, { state: "queued" });
  }

  /** A split that ended without its events (a refusal before the job started). */
  splitFailed(jobId: string, track: Uid, code: string, message: string): void {
    this.stemJobs.delete(jobId);
    this.put("stems", track, { state: "failed", code, message });
  }

  splitDone(jobId: string, track: Uid): void {
    this.stemJobs.delete(jobId);
    this.put("stems", track, null);
  }

  private put(kind: "analysis" | "stems", uid: Uid, job: RowJob | null): void {
    this.state.update((all) => {
      const next = { ...all[kind] };
      if (job) next[uid] = job;
      else delete next[uid];
      return { ...all, [kind]: next };
    });
  }
}

const trackers = new WeakMap<AnalysisBridge, JobTracker>();

export function jobTracker(analysis: AnalysisBridge, host: HostBridge): JobTracker {
  let tracker = trackers.get(analysis);
  if (!tracker) {
    tracker = new JobTracker(analysis, host);
    trackers.set(analysis, tracker);
  }
  return tracker;
}
