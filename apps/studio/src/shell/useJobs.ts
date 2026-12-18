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
  scan: "Scanning", hash: "Hashing", rekordbox_import: "Importing rekordbox", rekordbox_export: "Exporting rekordbox", club_export: "Preparing for rekordbox", clip_import: "Importing clip",
};

/** Source plugin names by id ("Local files"), kept current by the host's change events; an id stays as said until its name is known. */
function usePluginNames(): ReadonlyMap<string, string> {
  const { host } = useServices();
  const [names, setNames] = useState<ReadonlyMap<string, string>>(new Map());
  useEffect(() => {
    let live = true;
    const refresh = () => host.listPlugins().then(
      (plugins) => { if (live) setNames(new Map(plugins.map((plugin) => [plugin.id, plugin.name]))); },
      // The plugin list failing is reported by the Plugins panel; here the job keeps the id it came with.
      () => undefined,
    );
    void refresh();
    const off = host.onPluginsChanged(() => void refresh());
    return () => { live = false; off(); };
  }, [host]);
  return names;
}

/** Library and analysis jobs that are running now, from their pushed events (the UI never polls a job). */
export function useJobs(): readonly RunningJob[] {
  const { library, analysis } = useServices();
  const names = usePluginNames();
  const [jobs, setJobs] = useState<ReadonlyMap<string, RunningJob & { readonly source?: string }>>(new Map());
  useEffect(() => {
    const put = (job: RunningJob & { readonly source?: string }) => setJobs((all) => new Map(all).set(job.id, job));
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
        put({ id, label: LIBRARY_JOB[event.kind], ...(event.source ? { source: event.source } : {}), fraction: event.total ? Math.min(1, event.done / event.total) : null });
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
  return [...jobs.values()].map(({ source, ...job }) => (source ? { ...job, label: `${job.label} ${names.get(source) ?? source}` } : job));
}
