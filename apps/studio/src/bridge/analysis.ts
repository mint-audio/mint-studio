// Typed mirror of docs/analysis.md (analysis-result.schema.json, analysis-event.schema.json).
import type { BeatGrid } from "./engine";
import type { Uid } from "./library";
import type { MixWaveform, StemsWaveform } from "./waveformV2";

export type AnalysisSource = "dsp" | "neural" | "user";
export type SectionKind = "intro" | "verse" | "build" | "chorus" | "drop" | "break" | "bridge" | "outro" | "other";

export interface AnalysisGrid {
  readonly beats: readonly number[];
  readonly downbeat_index: number;
  readonly beats_per_bar: number;
  /** 0–1; below 0.55 the grid follows the tracker's beats and may be wrong. */
  readonly trust: number;
  readonly source: AnalysisSource;
}

export interface AnalysisKey {
  readonly tonic: number;
  readonly mode: "major" | "minor";
  readonly confidence: number;
  readonly source: AnalysisSource;
}

export interface Section {
  /** A downbeat index into `grid.beats`. */
  readonly start_beat: number;
  readonly beats: number;
  readonly kind: SectionKind;
  readonly energy: number;
  readonly has_voice?: boolean;
}

export interface Loudness {
  readonly integrated_lufs: number | null;
  readonly true_peak_db: number;
  readonly target_lufs: number;
  /** The auto-gain the engine applies (deck.trim); null when the track is silent. */
  readonly gain_db: number | null;
}

export interface ModelRef {
  readonly id: string;
  readonly sha256: string;
}

/** `analysis-result`. */
export interface AnalysisResult {
  readonly schema_version: 1;
  readonly analysis_version: number;
  readonly track_hash: string;
  readonly decode_sample_rate: number;
  readonly duration_seconds: number;
  readonly analysed_at: string;
  readonly bpm: number | null;
  readonly grid: AnalysisGrid | null;
  readonly key: AnalysisKey | null;
  readonly energy: number;
  readonly sections: readonly Section[];
  readonly loudness: Loudness;
  readonly models: { readonly beats: ModelRef | null; readonly key: ModelRef | null };
  readonly voice_model_id?: string;
}

/** Below this `trust` the grid is shown as unsure (`SURE` in mix::grid::fit). */
export const GRID_SURE = 0.55;

export type AnalysisPriority = "deck" | "batch";
export type AnalysisStage = "decode" | "waveform" | "loudness" | "grid" | "key" | "sections" | "write";
export type AnalysisErrorCode = "invalid_input" | "decode_failed" | "empty_audio" | "stems_not_ready" | "cache_io_failed" | "queue_closed" | "cancelled";

/** `analysis-event`. */
export type AnalysisEvent =
  | { readonly type: "analysis.started"; readonly job_id: string; readonly priority: AnalysisPriority }
  | { readonly type: "analysis.progress"; readonly job_id: string; readonly stage: AnalysisStage; readonly fraction: number }
  | { readonly type: "analysis.waveform"; readonly job_id: string; readonly track_hash: string }
  | {
      readonly type: "analysis.done"; readonly job_id: string; readonly track_hash: string; readonly cached: boolean; readonly seconds: number;
      readonly fallback_from?: readonly { readonly part: "beats" | "key"; readonly model_id: string; readonly reason: string }[];
    }
  | { readonly type: "analysis.failed"; readonly job_id: string; readonly error_code: Exclude<AnalysisErrorCode, "cancelled">; readonly message: string }
  | { readonly type: "analysis.cancelled"; readonly job_id: string };

export class AnalysisError extends Error {
  constructor(readonly code: AnalysisErrorCode, message: string) {
    super(message);
    this.name = "AnalysisError";
  }
}

/** What to analyse in a batch: library tracks, a crate's tracks, or the whole library. */
export type AnalysisTarget = { readonly tracks: readonly Uid[] } | { readonly crate: Uid } | { readonly all: true };

/** Track analysis (docs/analysis.md): cached results, the batch queue and its events, and waveform data. Rejects with `AnalysisError`. */
export interface AnalysisBridge {
  /** The cached result for a track hash, `null` when the track was never analysed. With `effective`, the library's overrides applied. */
  result(trackHash: string, options?: { readonly effective?: boolean }): Promise<AnalysisResult | null>;
  /** Queues one library track; `job_id` names it in every event. `deck` jobs run before every `batch` job. */
  submit(job: { readonly job_id: string; readonly track: Uid; readonly priority: AnalysisPriority; readonly force?: boolean }): Promise<void>;
  /** Queues many at batch priority; answers the job id of each queued track. */
  batch(target: AnalysisTarget, options?: { readonly force?: boolean }): Promise<{ readonly jobs: readonly { readonly job_id: string; readonly track: Uid }[] }>;
  setPriority(jobId: string, priority: AnalysisPriority): Promise<void>;
  cancel(jobId: string): Promise<void>;
  /** `waveform-mix.v2.bin` parsed; rejects with `AnalysisError` `invalid_input` when there is none yet (wait for `analysis.waveform`). */
  waveformMix(trackHash: string): Promise<MixWaveform>;
  /** `waveform-stems.<model>.v2.bin` parsed; `stems_not_ready` without a finished split. */
  waveformStems(trackHash: string, modelId: string): Promise<StemsWaveform>;
  /** Analysis events, pushed. Returns an unsubscribe. */
  subscribe(listener: (event: AnalysisEvent) => void): () => void;
}

/** The engine's `deck.load` beat grid of a result (`analysis::beat_grid`); null without a grid. */
export function resultBeatGrid(result: AnalysisResult): BeatGrid | null {
  if (!result.grid || result.bpm === null) return null;
  return { beats: result.grid.beats, bpm: result.bpm, downbeat_index: result.grid.downbeat_index, beats_per_bar: result.grid.beats_per_bar };
}
