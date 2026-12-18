import { AnalysisError, type AnalysisBridge, type AnalysisErrorCode, type AnalysisEvent } from "../analysis";
import { parseWaveformV2, type MixWaveform, type StemsWaveform } from "../waveformV2";
import { call, subscribe } from "./ipc";

const asError = (code: string | null, message: string) => new AnalysisError((code ?? "cache_io_failed") as AnalysisErrorCode, message);
const run = <T>(command: string, args?: Record<string, unknown>) => call<T>(command, args, asError);

/** The analysis crate's cache and queue in the app shell (`analysis_<verb>`, src/bridge/TAURI_COMMANDS.md). */
export class TauriAnalysis implements AnalysisBridge {
  result: AnalysisBridge["result"] = (trackHash, options) => run("analysis_result", { input: { track_hash: trackHash, effective: options?.effective ?? false } });
  submit: AnalysisBridge["submit"] = (job) => run("analysis_submit", { input: job });
  batch: AnalysisBridge["batch"] = (target, options) => run("analysis_batch", { input: { ...target, force: options?.force ?? false } });
  setPriority: AnalysisBridge["setPriority"] = (jobId, priority) => run("analysis_set_priority", { input: { job_id: jobId, priority } });
  cancel: AnalysisBridge["cancel"] = (jobId) => run("analysis_cancel", { input: { job_id: jobId } });

  async waveformMix(trackHash: string): Promise<MixWaveform> {
    const parsed = parseWaveformV2(await run<ArrayBuffer>("analysis_waveform_mix", { input: { track_hash: trackHash } }));
    if (parsed.kind !== "mix") throw new AnalysisError("invalid_input", "The mix waveform file holds stems.");
    return parsed;
  }

  async waveformStems(trackHash: string, modelId: string): Promise<StemsWaveform> {
    const parsed = parseWaveformV2(await run<ArrayBuffer>("analysis_waveform_stems", { input: { track_hash: trackHash, model_id: modelId } }));
    if (parsed.kind !== "stems") throw new AnalysisError("invalid_input", "The stems waveform file holds the mix.");
    return parsed;
  }

  subscribe(listener: (event: AnalysisEvent) => void): () => void {
    return subscribe<AnalysisEvent>("analysis://event", listener);
  }
}
