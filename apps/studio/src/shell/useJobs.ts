import { useEffect, useState } from "react";
import type { LibraryJobKind } from "../bridge/library";
import { useServices } from "../services";

/** A running job as the hint bar lists it. */
export interface RunningJob {
  readonly id: string;
  readonly label: string;
  /** 0–1, or null while the total is unknown. */
  readonly fraction: number | null;
}

const LIBRARY_JOB: Readonly<Record<LibraryJobKind, string>> = {
  scan: "Scanning", hash: "Hashing", rekordbox_import: "Importing rekordbox", rekordbox_export: "Exporting rekordbox", club_export: "Exporting for club", clip_import: "Importing clip",
};

/** Library and analysis jobs that are running now, from their pushed events (the UI never polls a job). */
export function useJobs(): readonly RunningJob[] {
  const { library, analysis } = useServices();
  const [jobs, setJobs] = useState<ReadonlyMap<string, RunningJob>>(new Map());
  useEffect(() => {
    const put = (job: RunningJob) => setJobs((all) => new Map(all).set(job.id, job));
    const drop = (id: string) => setJobs((all) => {
      if (!all.has(id)) return all;
      const next = new Map(all);
      next.delete(id);
      return next;
    });
    const stops = [
      library.subscribe((event) => {
        if (event.type !== "library.job") return;
        const id = `library:${event.job}`;
        if (event.state !== "running") return drop(id);
        put({ id, label: `${LIBRARY_JOB[event.kind]}${event.source ? ` ${event.source}` : ""}`, fraction: event.total ? Math.min(1, event.done / event.total) : null });
      }),
      analysis.subscribe((event) => {
        const id = `analysis:${event.job_id}`;
        if (event.type === "analysis.started") put({ id, label: "Analysing", fraction: 0 });
        else if (event.type === "analysis.progress") put({ id, label: `Analysing · ${event.stage}`, fraction: event.fraction });
        else if (event.type === "analysis.done" || event.type === "analysis.failed" || event.type === "analysis.cancelled") drop(id);
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [analysis, library]);
  return [...jobs.values()];
}
