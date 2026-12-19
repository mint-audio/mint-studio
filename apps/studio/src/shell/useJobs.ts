import { useEffect, useState } from "react";
import type { LibraryJobKind } from "../bridge/library";
import { useServices } from "../services";

/** A running job as the hint bar lists it. */
export interface RunningJob {
  readonly id: string;
  readonly label: string;
  /** 0–1, or null while the total is unknown. */
  readonly fraction: number | null;
  /** A finished batch, shown for a moment after its last job ("Analysed 12 songs"). */
  readonly finished?: true;
}

const LIBRARY_JOB: Readonly<Record<LibraryJobKind, string>> = {
  scan: "Scanning", hash: "Hashing", rekordbox_import: "Importing rekordbox", rekordbox_export: "Exporting rekordbox", club_export: "Preparing for rekordbox", clip_import: "Importing clip",
};

const STEM_STAGE: Readonly<Record<"load" | "split" | "encode", string>> = { load: "loading the model", split: "splitting", encode: "saving" };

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

/** How long a finished analysis batch stays in the hint bar as "Analysed N songs". */
export const BATCH_DONE_MS = 4000;

type Job = RunningJob & { readonly source?: string };

/** The analysis batch as the hint bar shows it: songs done of the batch's songs, the stage that moved last, and the last song's fraction. */
interface Batch {
  readonly count: number;
  readonly total: number;
  readonly stage: string | null;
  readonly song: number | null;
  /** The batch finished: shown for a moment as "Analysed N songs". */
  readonly over: boolean;
}

const IDLE: Batch = { count: 0, total: 0, stage: null, song: null, over: false };

/** The jobs map's place-holder for the analysis batch, so it sorts with the library jobs by when it last moved. */
const ANALYSIS = "analysis";

/**
 * Library, analysis and stem jobs and this window's offline renders that are running now, from their pushed events (the UI never polls a job), the one that moved most recently
 * first. Analysis runs one job per song on several workers, so it shows as one batch: the songs finished since the batch began out of the
 * batch's songs ("3 of 12 done": those finished, running and still queued by this window), with the batch's fraction (songs done of all)
 * and the stage that moved last as words only, since each song's stages restart at 0. It stays between songs while any is left running or
 * queued, then shows "Analysed 12 songs" for a few seconds. A lone song shows its own fraction.
 */
export function useJobs(): readonly RunningJob[] {
  const { library, analysis, host, commands } = useServices();
  const names = usePluginNames();
  const [jobs, setJobs] = useState<ReadonlyMap<string, Job>>(new Map());
  const [batch, setBatch] = useState<Batch>(IDLE);
  useEffect(() => {
    // Re-inserted on every move, so the map's last entry is the job that moved most recently.
    const put = (job: Job) => setJobs((all) => {
      const next = new Map(all);
      next.delete(job.id);
      return next.set(job.id, job);
    });
    const drop = (id: string) => setJobs((all) => {
      if (!all.has(id)) return all;
      const next = new Map(all);
      next.delete(id);
      return next;
    });
    const moved = () => put({ id: ANALYSIS, label: "Analysing", fraction: null });
    // Songs of this batch done, and those that ended without a result; the total is these plus the running and queued ones.
    let done = 0;
    let missed = 0;
    let stage: string | null = null;
    let song: number | null = null;
    // The batch ended (nothing running or queued): the next song starts a new one.
    let closed = false;
    let running = new Set<string>();
    let timer: ReturnType<typeof setTimeout> | null = null;
    // The renders shown now, by the executor's count.
    let rendering = new Set<number>();
    const waiting = () => new Set([...running, ...analysis.queued.get()]).size;
    const show = (over: boolean) => setBatch({ count: done, total: done + missed + waiting(), stage, song, over });
    const startSong = (id: string) => {
      if (timer) clearTimeout(timer);
      timer = null;
      if (closed) {
        closed = false;
        done = missed = 0;
      }
      running = new Set(running).add(id);
    };
    const endSong = (id: string, counted: boolean) => {
      if (!running.has(id)) return;
      running = new Set([...running].filter((one) => one !== id));
      if (counted) done += 1;
      else missed += 1;
      if (waiting() > 0) return show(false);
      closed = true;
      stage = song = null;
      drop(ANALYSIS);
      if (done === 0) return setBatch(IDLE);
      show(true);
      timer = setTimeout(() => {
        timer = null;
        setBatch(IDLE);
      }, BATCH_DONE_MS);
    };
    const stops = [
      // Stem splits (a deck's, the Set panel's, `stems.split`): every one reports through the host's stem job events.
      host.onStemJob((event) => {
        const id = `stems:${event.job_id}`;
        if (event.type === "stems.started") put({ id, label: "Splitting stems", fraction: 0 });
        else if (event.type === "stems.progress") put({ id, label: `Splitting stems · ${STEM_STAGE[event.stage]}`, fraction: event.fraction });
        else if (event.type === "stems.done" || event.type === "stems.failed" || event.type === "stems.cancelled") drop(id);
      }),
      // Offline renders answer only at their end: shown from the start to the answer, without a fraction.
      commands.renders.subscribe(() => {
        const now = commands.renders.get();
        for (const render of now) if (!rendering.has(render.id)) put({ id: `render:${render.id}`, label: render.label, fraction: null });
        for (const id of rendering) if (!now.some((render) => render.id === id)) drop(`render:${id}`);
        rendering = new Set(now.map((render) => render.id));
      }),
      // A batch queued by this window counts all its songs at once, before any starts.
      analysis.queued.subscribe(() => { if (running.size > 0) show(false); }),
      library.subscribe((event) => {
        if (event.type !== "library.job") return;
        const id = `library:${event.job}`;
        if (event.state !== "running") return drop(id);
        put({ id, label: LIBRARY_JOB[event.kind], ...(event.source ? { source: event.source } : {}), fraction: event.total ? Math.min(1, event.done / event.total) : null });
      }),
      analysis.subscribe((event) => {
        const id = event.job_id;
        if (event.type === "analysis.started") {
          startSong(id);
          stage = null;
          song = 0;
          show(false);
          moved();
        } else if (event.type === "analysis.progress") {
          if (!running.has(id)) startSong(id);
          stage = event.stage;
          song = event.fraction;
          show(false);
          moved();
        } else if (event.type === "analysis.done" || event.type === "analysis.failed" || event.type === "analysis.cancelled") {
          endSong(id, event.type === "analysis.done");
        }
      }),
    ];
    return () => {
      stops.forEach((stop) => stop());
      if (timer) clearTimeout(timer);
    };
  }, [analysis, commands, host, library]);
  const songs = (count: number) => `${count} song${count === 1 ? "" : "s"}`;
  const running = [...jobs.values()].reverse().map(({ source, ...job }): RunningJob => {
    if (job.id !== ANALYSIS) return source ? { ...job, label: `${job.label} ${names.get(source) ?? source}` } : job;
    const several = batch.total > 1;
    const label = ["Analysing", ...(batch.stage ? [batch.stage] : []), ...(several ? [`${batch.count} of ${batch.total} done`] : [])].join(" · ");
    return { id: job.id, label, fraction: several ? batch.count / batch.total : batch.song };
  });
  return batch.over
    ? [...running, { id: "analysis:batch", label: `Analysed ${songs(batch.count)}`, fraction: 1, finished: true as const }]
    : running;
}
