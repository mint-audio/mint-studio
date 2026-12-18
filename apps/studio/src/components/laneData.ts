import { useEffect, useState } from "react";
import { AnalysisError, type AnalysisBridge, type AnalysisEvent, type AnalysisResult } from "../bridge/analysis";
import type { LibraryBridge, StoredCue, Uid } from "../bridge/library";
import type { MixWaveform, StemsWaveform } from "../bridge/waveformV2";
import { useServices, useStore } from "../services";
import { Store } from "../state/store";

/** One waveform file as a lane sees it (DESIGN.md, States: four distinct states). */
export type WaveEntry<T> =
  | { readonly state: "pending"; readonly fraction: number | null }
  | { readonly state: "ready"; readonly data: T }
  | { readonly state: "unavailable"; readonly reason: string }
  | { readonly state: "failed"; readonly code: string; readonly message: string };

/** Stems waveforms are optional: `none` means no split for this model yet, and the lane offers the other modes. */
export type StemsEntry = WaveEntry<StemsWaveform> | { readonly state: "none" };

/** The share of an analysis job done when its mix waveform is written (`decode` and `waveform`, docs/analysis.md). */
const WAVEFORM_SHARE = 0.15;
/** How many tracks' waveforms stay in memory: four decks and a few just ejected. */
const KEEP = 8;

const codeOf = (error: unknown) => (error instanceof AnalysisError ? error.code : "io_error");
const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/**
 * The v2 waveform files of the tracks on decks, by track hash, from the analysis bridge (docs/analysis.md, Waveform data v2). A track
 * with no mix waveform yet is queued for analysis at deck priority and fills in on `analysis.waveform`.
 */
export class LaneWaveforms {
  readonly mixes = new Store<Readonly<Record<string, WaveEntry<MixWaveform>>>>({});
  readonly stems = new Store<Readonly<Record<string, StemsEntry>>>({});
  /** Analysis results (sections) of tracks a deck loaded before they were analysed; null while there is none. */
  readonly results = new Store<Readonly<Record<string, AnalysisResult | null>>>({});
  /** Our analysis job per track hash, so its progress and failure land on the right lane. */
  private readonly jobs = new Map<string, string>();
  private serial = 0;

  constructor(private readonly analysis: AnalysisBridge) {
    analysis.subscribe((event) => this.onEvent(event));
  }

  private putMix(hash: string, entry: WaveEntry<MixWaveform>): void {
    this.mixes.update((all) => {
      const next = { ...all, [hash]: entry };
      const keys = Object.keys(next);
      for (const old of keys.slice(0, Math.max(0, keys.length - KEEP))) delete next[old];
      return next;
    });
  }

  private putStems(key: string, entry: StemsEntry): void {
    this.stems.update((all) => {
      const next = { ...all, [key]: entry };
      const keys = Object.keys(next);
      for (const old of keys.slice(0, Math.max(0, keys.length - KEEP))) delete next[old];
      return next;
    });
  }

  /** Loads the mix waveform unless it is loaded or loading; `retry` starts over after a failure. */
  ensureMix(hash: string, track: Uid | null, retry = false): void {
    const known = this.mixes.get()[hash];
    if (known && (!retry || known.state === "pending")) return;
    this.putMix(hash, { state: "pending", fraction: null });
    this.analysis.waveformMix(hash).then(
      (data) => this.putMix(hash, { state: "ready", data }),
      (error: unknown) => {
        if (codeOf(error) === "invalid_input") this.analyse(hash, track, retry);
        else this.putMix(hash, { state: "failed", code: codeOf(error), message: messageOf(error) });
      },
    );
  }

  /**
   * Reads the mix waveform again after `analysis.waveform` or `analysis.done` (of any job for the track: the deck may have queued its own).
   * "None yet" (`invalid_input`) while our job still runs stays pending: only the job's own failure, or a finished job without a file,
   * is a failure.
   */
  private reread(hash: string, finished: boolean): void {
    this.analysis.waveformMix(hash).then(
      (data) => this.putMix(hash, { state: "ready", data }),
      (error: unknown) => {
        if (this.mixes.get()[hash]?.state === "ready") return;
        if (codeOf(error) === "invalid_input" && (!finished || this.jobs.has(hash))) return;
        this.putMix(hash, { state: "failed", code: codeOf(error), message: messageOf(error) });
      },
    );
  }

  /** Queues the track at deck priority (docs/analysis.md: a deck load runs before every batch job). */
  private analyse(hash: string, track: Uid | null, force: boolean): void {
    if (!track) {
      this.putMix(hash, { state: "unavailable", reason: "This song is not in the library, so it cannot be analysed." });
      return;
    }
    const jobId = `waveforms-${hash.slice(0, 12)}-${(this.serial += 1).toString(36)}`;
    this.jobs.set(hash, jobId);
    this.analysis.submit({ job_id: jobId, track, priority: "deck", ...(force ? { force } : {}) }).catch((error: unknown) => {
      this.jobs.delete(hash);
      if (codeOf(error) === "queue_closed") this.putMix(hash, { state: "unavailable", reason: "Analysis is turned off, so there is no waveform to draw." });
      else this.putMix(hash, { state: "failed", code: codeOf(error), message: messageOf(error) });
    });
  }

  /** Reads the track's analysis result once; `analysis.done` reads it again. */
  ensureResult(hash: string): void {
    if (hash in this.results.get()) return;
    this.readResult(hash);
  }

  private readResult(hash: string): void {
    this.analysis.result(hash).then(
      (result) => this.results.update((all) => {
        const next = { ...all, [hash]: result };
        const keys = Object.keys(next);
        for (const old of keys.slice(0, Math.max(0, keys.length - KEEP))) delete next[old];
        return next;
      }),
      () => this.results.update((all) => ({ ...all, [hash]: null })),
    );
  }

  ensureStems(hash: string, modelId: string): void {
    const key = `${hash}/${modelId}`;
    if (this.stems.get()[key]) return;
    this.putStems(key, { state: "pending", fraction: null });
    this.analysis.waveformStems(hash, modelId).then(
      (data) => this.putStems(key, { state: "ready", data }),
      (error: unknown) => this.putStems(key, codeOf(error) === "stems_not_ready" ? { state: "none" } : { state: "failed", code: codeOf(error), message: messageOf(error) }),
    );
  }

  private hashOfJob(jobId: string): string | null {
    for (const [hash, job] of this.jobs) if (job === jobId) return hash;
    return null;
  }

  private onEvent(event: AnalysisEvent): void {
    if (event.type === "analysis.done" && event.track_hash in this.results.get()) this.readResult(event.track_hash);
    if (event.type === "analysis.waveform" || event.type === "analysis.done") {
      const hash = event.track_hash;
      const entry = this.mixes.get()[hash];
      const ours = this.jobs.get(hash) === event.job_id;
      if (ours && event.type === "analysis.done") this.jobs.delete(hash);
      if (!entry || entry.state === "ready") return;
      if (entry.state !== "pending") this.putMix(hash, { state: "pending", fraction: null });
      this.reread(hash, event.type === "analysis.done");
      return;
    }
    const hash = this.hashOfJob(event.job_id);
    if (!hash) return;
    const ready = this.mixes.get()[hash]?.state === "ready";
    if (event.type === "analysis.progress") {
      // The waveform is written after `decode` and `waveform`, the first 15 % of the job; past that the lane is reading the file.
      if (!ready) this.putMix(hash, { state: "pending", fraction: event.fraction >= WAVEFORM_SHARE ? null : event.fraction / WAVEFORM_SHARE });
    } else if (event.type === "analysis.failed") {
      this.jobs.delete(hash);
      if (!ready) this.putMix(hash, { state: "failed", code: event.error_code, message: event.message });
    } else if (event.type === "analysis.cancelled") {
      this.jobs.delete(hash);
      if (!ready) this.putMix(hash, { state: "unavailable", reason: "The analysis of this song was cancelled." });
    }
  }
}

const sources = new WeakMap<AnalysisBridge, LaneWaveforms>();

/** The waveform source of the app's analysis bridge (one per window). */
export function laneWaveforms(analysis: AnalysisBridge): LaneWaveforms {
  let source = sources.get(analysis);
  if (!source) {
    source = new LaneWaveforms(analysis);
    sources.set(analysis, source);
  }
  return source;
}

/**
 * A lane's mix and stems waveforms, loading them as the deck's track changes, and the track's analysis result when the deck loaded
 * without one (`loaded`).
 */
export function useLaneWaveforms(hash: string | null, modelId: string | null, track: Uid | null, loaded: AnalysisResult | null): {
  readonly source: LaneWaveforms; readonly mix: WaveEntry<MixWaveform> | null; readonly stems: StemsEntry | null; readonly result: AnalysisResult | null;
} {
  const { analysis } = useServices();
  const source = laneWaveforms(analysis);
  const mix = useStore(source.mixes, (all) => (hash ? all[hash] ?? null : null));
  const stems = useStore(source.stems, (all) => (hash && modelId ? all[`${hash}/${modelId}`] ?? null : null));
  const fetched = useStore(source.results, (all) => (hash ? all[hash] ?? null : null));
  useEffect(() => {
    if (hash) source.ensureMix(hash, track);
  }, [source, hash, track]);
  useEffect(() => {
    if (hash && modelId) source.ensureStems(hash, modelId);
  }, [source, hash, modelId]);
  useEffect(() => {
    if (hash && !loaded) source.ensureResult(hash);
  }, [source, hash, loaded]);
  return { source, mix, stems, result: loaded ?? fetched };
}

/**
 * The library's cues of a track (names, colours, memory cues), re-read when the deck's cues change (the app shell saves them first) and
 * when the library says its cues changed.
 */
export function useStoredCues(library: LibraryBridge, track: Uid | null, revision: unknown): readonly StoredCue[] {
  const [cues, setCues] = useState<{ readonly track: Uid | null; readonly cues: readonly StoredCue[] }>({ track: null, cues: [] });
  const [changes, setChanges] = useState(0);
  useEffect(() => library.subscribe((event) => {
    if (event.type === "library.changed" && (!event.areas || event.areas.includes("cues"))) setChanges((count) => count + 1);
  }), [library]);
  useEffect(() => {
    if (!track) return;
    let live = true;
    library.cuesGet(track).then(
      (stored) => { if (live) setCues({ track, cues: stored.cues }); },
      () => { if (live) setCues({ track, cues: [] }); },
    );
    return () => { live = false; };
  }, [library, track, revision, changes]);
  return cues.track === track ? cues.cues : [];
}
