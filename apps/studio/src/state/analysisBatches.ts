import type { AnalysisBridge, AnalysisEvent, AnalysisPriority, AnalysisResult, AnalysisTarget } from "../bridge/analysis";
import type { Uid } from "../bridge/library";
import type { MixWaveform, StemsWaveform } from "../bridge/waveformV2";
import { Store } from "./store";

const ENDED_KEPT = 4096;

/**
 * The analysis bridge, keeping the job ids this window queued with `batch` until each ends, so the hint bar can count a batch as
 * "n of N" (a batch the window did not queue, from the command line, still counts the songs it sees).
 */
export class BatchedAnalysis implements AnalysisBridge {
  /** Job ids queued by `batch` that have not ended yet. */
  readonly queued = new Store<ReadonlySet<string>>(new Set());
  /** Jobs that ended lately, so one that ends before its batch's answer arrives is not counted as queued. */
  private readonly ended: string[] = [];

  constructor(private readonly bridge: AnalysisBridge) {
    bridge.subscribe((event) => {
      if (event.type !== "analysis.done" && event.type !== "analysis.failed" && event.type !== "analysis.cancelled") return;
      this.ended.push(event.job_id);
      if (this.ended.length > ENDED_KEPT) this.ended.splice(0, this.ended.length - ENDED_KEPT);
      const queued = this.queued.get();
      if (!queued.has(event.job_id)) return;
      const next = new Set(queued);
      next.delete(event.job_id);
      this.queued.set(next);
    });
  }

  result(trackHash: string, options?: { readonly effective?: boolean }): Promise<AnalysisResult | null> {
    return this.bridge.result(trackHash, options);
  }

  submit(job: { readonly job_id: string; readonly track: Uid; readonly priority: AnalysisPriority; readonly force?: boolean }): Promise<void> {
    return this.bridge.submit(job);
  }

  async batch(target: AnalysisTarget, options?: { readonly force?: boolean }): Promise<{ readonly jobs: readonly { readonly job_id: string; readonly track: Uid }[] }> {
    const answer = await this.bridge.batch(target, options);
    const ended = new Set(this.ended);
    const fresh = answer.jobs.map((job) => job.job_id).filter((id) => !ended.has(id));
    if (fresh.length > 0) this.queued.update((queued) => new Set([...queued, ...fresh]));
    return answer;
  }

  setPriority(jobId: string, priority: AnalysisPriority): Promise<void> {
    return this.bridge.setPriority(jobId, priority);
  }

  cancel(jobId: string): Promise<void> {
    return this.bridge.cancel(jobId);
  }

  waveformMix(trackHash: string): Promise<MixWaveform> {
    return this.bridge.waveformMix(trackHash);
  }

  waveformStems(trackHash: string, modelId: string): Promise<StemsWaveform> {
    return this.bridge.waveformStems(trackHash, modelId);
  }

  subscribe(listener: (event: AnalysisEvent) => void): () => void {
    return this.bridge.subscribe(listener);
  }
}
