import type { ExportReport, LibraryEvent, LibraryJobKind, RekordboxReport, Uid } from "../../bridge/library";
import { LibraryError } from "../../bridge/library";
import type { Services } from "../../services";
import { Store } from "../../state/store";

export type ReportLoad<R> = { readonly state: "pending" } | { readonly state: "ready"; readonly report: R; readonly path: string } | { readonly state: "failed"; readonly message: string };

/** One library job as the Export sheet shows it, from the command's answer and the `library.job` events (docs/library.md, Events). */
export type JobView<R> =
  | { readonly phase: "idle" }
  | { readonly phase: "starting" }
  | { readonly phase: "running"; readonly done: number; readonly total: number | null }
  | { readonly phase: "finished"; readonly state: "done" | "cancelled"; readonly done: number; readonly total: number | null; readonly report: ReportLoad<R> | null }
  | { readonly phase: "failed"; readonly code: string; readonly message: string };

export type ReportOf<K extends LibraryJobKind> = K extends "club_export" ? ExportReport : RekordboxReport;

/**
 * Follows the jobs of one kind that this window starts. It lives as long as the services, not the sheet: closing the sheet (or switching
 * to Booth) never loses a running export, and reopening shows its progress or report.
 */
export class JobTracker<K extends LibraryJobKind> {
  readonly view = new Store<JobView<ReportOf<K>>>({ phase: "idle" });
  /** The library's job uid, learnt from the first `library.job` of this kind after the start. */
  private job: Uid | null = null;
  private awaiting = false;
  /** The hint bar's voice of the window that started the job: says how it ended, wherever the DJ is looking. */
  private say: ((text: string) => void) | null = null;

  constructor(private readonly services: Services, private readonly kind: K, private readonly title: string) {
    services.library.subscribe((event) => this.onEvent(event));
  }

  get busy(): boolean {
    const phase = this.view.get().phase;
    return phase === "starting" || phase === "running";
  }

  /**
   * Runs the registry command that starts the job; its refusal (`target_invalid`, `no_space`, `busy`, …) ends it as failed. `say` posts
   * the outcome to the hint bar ("Prepare for rekordbox finished: 36 copied, 14 warnings").
   */
  async start(command: string, params: Readonly<Record<string, unknown>>, say: (text: string) => void): Promise<void> {
    if (this.busy) return;
    this.say = say;
    this.job = null;
    this.awaiting = true;
    this.view.set({ phase: "starting" });
    const response = await this.services.commands.run(command, params);
    if (!response.ok) {
      if (this.awaiting || this.busy) {
        this.awaiting = false;
        const code = response.error.domain_code ?? response.error.code;
        this.view.set({ phase: "failed", code, message: response.error.message });
        this.say?.(`${this.title} refused: ${code}`);
      }
      return;
    }
    // The desktop executor answers a waiting job at its end with the report path (docs/control.md, Jobs); events may have said so already.
    const result = response.result as { readonly report?: unknown } | null;
    if (typeof result?.report === "string" && this.busy) this.finish("done", 0, null, result.report);
  }

  async cancel(): Promise<void> {
    if (!this.job) return;
    try {
      await this.services.library.jobCancel(this.job);
    } catch (error) {
      if (!(error instanceof LibraryError && error.code === "not_found")) throw error;
    }
  }

  reset(): void {
    if (!this.busy) this.view.set({ phase: "idle" });
  }

  private onEvent(event: LibraryEvent): void {
    if (event.type !== "library.job" || event.kind !== this.kind) return;
    if (this.job === null) {
      if (!this.awaiting) return;
      this.job = event.job;
    } else if (event.job !== this.job) return;
    if (event.state === "running") {
      this.view.set({ phase: "running", done: event.done, total: event.total });
      return;
    }
    this.awaiting = false;
    if (event.state === "failed") {
      this.view.set({ phase: "failed", code: event.error?.code ?? "io_failed", message: event.error?.message ?? "The job failed." });
      this.services.studio.announce(`${this.title} failed: ${event.error?.code ?? "io_failed"}`);
      this.say?.(`${this.title} failed: ${event.error?.code ?? "io_failed"}`);
      return;
    }
    this.finish(event.state, event.done, event.total, event.report ?? null);
  }

  private finish(state: "done" | "cancelled", done: number, total: number | null, path: string | null): void {
    const current = this.view.get();
    if (current.phase === "finished" && current.report?.state !== "failed") return;
    this.view.set({ phase: "finished", state, done, total, report: path ? { state: "pending" } : null });
    const ended = `${this.title} ${state === "done" ? "finished" : "cancelled"}`;
    this.services.studio.announce(ended);
    if (!path) {
      this.say?.(ended);
      return;
    }
    this.services.library.reportRead(path).then(
      (report) => {
        this.view.update((view) => (view.phase === "finished" ? { ...view, report: { state: "ready", report: report as ReportOf<K>, path } } : view));
        this.say?.(`${ended}: ${reportSummary(report as ReportOf<K>)}`);
      },
      (error: unknown) => {
        this.view.update((view) => (view.phase === "finished"
          ? { ...view, report: { state: "failed", message: error instanceof Error ? error.message : String(error) } } : view));
        this.say?.(`${ended}; its report could not be read`);
      },
    );
  }
}

const count = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** A finished job's report in one line for the hint bar: what was done, then what needs a look. */
export function reportSummary(report: ExportReport | RekordboxReport): string {
  if ("totals" in report) {
    const { copied, rendered, skipped } = report.totals;
    const warnings = report.items.reduce((sum, item) => sum + item.warnings.length, 0) + report.warnings.length;
    return [`${copied} copied`, rendered > 0 ? `${rendered} rendered` : null, skipped > 0 ? `${skipped} skipped` : null, count(warnings, "warning")]
      .filter((part) => part !== null).join(", ");
  }
  const { counts } = report;
  const warnings = count(report.warnings.length, "warning");
  return report.direction === "import"
    ? `${counts.tracks_created} added, ${counts.tracks_matched} updated, ${warnings}`
    : `${count(counts.tracks, "track")}, ${count(counts.playlists, "playlist")}, ${warnings}`;
}

const trackers = new WeakMap<Services, Map<LibraryJobKind, JobTracker<LibraryJobKind>>>();

const TITLES: Partial<Record<LibraryJobKind, string>> = {
  club_export: "Prepare for rekordbox", rekordbox_import: "rekordbox import", rekordbox_export: "rekordbox export",
};

/** The window's tracker for a job kind, made on first use. */
export function jobTracker<K extends LibraryJobKind>(services: Services, kind: K): JobTracker<K> {
  let byKind = trackers.get(services);
  if (!byKind) {
    byKind = new Map();
    trackers.set(services, byKind);
  }
  let tracker = byKind.get(kind);
  if (!tracker) {
    tracker = new JobTracker(services, kind, TITLES[kind] ?? kind);
    byKind.set(kind, tracker);
  }
  return tracker as unknown as JobTracker<K>;
}
