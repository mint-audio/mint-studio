//! Track preparation: decode, analyse the beat grid, split stems (or hit the cache), and name what `deck.load` needs.
use std::path::{Path, PathBuf};

use mint_studio_mix::audio::RATE;
use mint_studio_stems::audio::{decode_file, resample};
use mint_studio_stems::bench::{WorkerCommand, DEFAULT_TIMEOUT};
use mint_studio_stems::engine::{Engine, EngineConfig, JobRequest};
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{AudioFormat, ErrorCode};
use serde::Serialize;
use serde_json::{json, Value};

use crate::analysis::{self, AnalysisError};

pub const DEFAULT_MODEL: &str = "htdemucs";

#[derive(Clone, Debug)]
pub struct PrepContext {
    pub cache_dir: PathBuf,
    pub models_dir: PathBuf,
    pub runtime_dir: PathBuf,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct BeatGridOut {
    pub beats: Vec<f64>,
    pub bpm: f64,
    pub downbeat_index: u32,
}

/// What the UI sends in `deck.load`, plus how the stems were made.
#[derive(Debug, Serialize, PartialEq)]
pub struct Prepared {
    pub track_hash: String,
    pub model_id: String,
    pub beat_grid: BeatGridOut,
    pub cached: bool,
    pub provider: String,
    pub device: String,
    pub duration_seconds: f64,
    /// 0 to 1 from the grid fit; `None` when the song was too irregular to fit one.
    pub grid_trust: Option<f64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct PrepError {
    /// A stem error code (`stem-error-code` schema) or `analysis_failed`.
    pub code: String,
    pub message: String,
}

fn stems_error(error: mint_studio_stems::SplitError) -> PrepError {
    PrepError { code: serde_json::to_value(error.code).ok().and_then(|c| c.as_str().map(str::to_owned)).unwrap_or_else(|| "internal".into()), message: error.message }
}

impl From<AnalysisError> for PrepError {
    fn from(error: AnalysisError) -> Self {
        PrepError { code: "analysis_failed".into(), message: error.to_string() }
    }
}

/// Runs one prep job. `emit` receives `prep.stage` events and the stem job's own `stems.*` events (the `stem-event` schema), verbatim.
pub fn prepare(ctx: &PrepContext, job_id: &str, input: &Path, model_id: &str, cancel: &CancelToken, emit: &mut dyn FnMut(Value)) -> Result<Prepared, PrepError> {
    let stage = |name: &str| json!({"type": "prep.stage", "job_id": job_id, "stage": name});
    emit(stage("decode"));
    let pcm = decode_file(input).map_err(stems_error)?;
    let sound = if pcm.sample_rate as usize == RATE { pcm.clone() } else { resample(&pcm, RATE as u32).map_err(stems_error)? };
    emit(stage("analyse"));
    let found = analysis::analyse(&sound.channels)?;

    emit(stage("stems"));
    let engine = Engine::new(EngineConfig {
        cache_dir: ctx.cache_dir.clone(),
        models_dir: ctx.models_dir.clone(),
        runtime_dir: ctx.runtime_dir.clone(),
        worker: WorkerCommand::current_exe().map_err(|e| PrepError { code: ErrorCode::ProviderLoadFailed.to_string(), message: e.to_string() })?,
        bench_timeout: DEFAULT_TIMEOUT,
        format: AudioFormat::Flac,
        fault: None,
    })
    .map_err(stems_error)?;
    let mut cached = false;
    let request = JobRequest { input: input.to_path_buf(), model_id: model_id.to_owned(), hop_percent: None, provider: None };
    let meta = engine
        .run(job_id, &request, cancel, &mut |event| {
            if let mint_studio_stems::types::EventKind::Done { cached: hit, .. } = &event.kind {
                cached = *hit;
            }
            if let Ok(value) = serde_json::to_value(&event) {
                emit(value);
            }
        })
        .map_err(stems_error)?;
    emit(stage("ready"));
    Ok(Prepared {
        track_hash: meta.track_hash,
        model_id: meta.model_id,
        beat_grid: BeatGridOut { beats: found.beats, bpm: found.bpm, downbeat_index: found.downbeat_index },
        cached,
        provider: meta.provider.to_string(),
        device: meta.device,
        duration_seconds: meta.duration_seconds,
        grid_trust: found.trust,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_studio_stems::types::{CacheMeta, Layout, Provider};

    fn scratch(name: &str) -> PathBuf {
        let dir = crate::testutil::scratch_dir(name);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 20 s of a 120 bpm kick pattern as a wav file.
    fn write_track(path: &Path) {
        let spec = hound::WavSpec { channels: 2, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..44_100 * 20 {
            let into = (i % 22_050) as f32;
            let v = (-(into) / 600.0).exp() * (std::f32::consts::TAU * 60.0 * into / 44_100.0).sin();
            let sample = (v * 20_000.0) as i16;
            writer.write_sample(sample).unwrap();
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn context(root: &Path) -> PrepContext {
        let models = root.join("models");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates/stems/models/htdemucs.json"), models.join("htdemucs.json")).unwrap();
        PrepContext { cache_dir: root.join("cache"), models_dir: models, runtime_dir: root.join("runtime") }
    }

    #[test]
    fn a_cached_split_is_reused_and_reports_its_device() {
        let root = scratch("prep-cache-hit");
        let ctx = context(&root);
        let track = root.join("track.wav");
        write_track(&track);
        let hash = decode_file(&track).unwrap().content_hash();
        let entry = ctx.cache_dir.join("stems").join(&hash).join(DEFAULT_MODEL);
        std::fs::create_dir_all(&entry).unwrap();
        let files: Vec<String> = ["voice", "drums", "bass", "rest"].iter().map(|s| format!("{s}.flac")).collect();
        for file in &files {
            std::fs::write(entry.join(file), b"fLaC").unwrap();
        }
        let meta = CacheMeta {
            schema_version: 1, track_hash: hash.clone(), model_id: DEFAULT_MODEL.into(), model_version: Some("1.0.0".into()),
            model_sha256: "d05c269d0178d2a72ad484b10b11dd370193fc923201c3b27a99f848745db70a".into(), layout: Layout::StereoPerStem,
            format: AudioFormat::Flac, files, decode_sample_rate: 44_100, sample_rate: 44_100, duration_seconds: 20.0, provider: Provider::Cuda,
            device: "Test GPU".into(), ort_version: "1.32.0".into(), hop_percent: 75, split_seconds: 1.0, rtf: 20.0, created_at: "2026-01-01T00:00:00Z".into(),
        };
        std::fs::write(entry.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        std::fs::write(entry.join("done"), "").unwrap();

        let mut events = Vec::new();
        let prepared = prepare(&ctx, "job-1", &track, DEFAULT_MODEL, &CancelToken::default(), &mut |e| events.push(e)).unwrap();
        assert!(prepared.cached);
        assert_eq!((prepared.provider.as_str(), prepared.device.as_str()), ("cuda", "Test GPU"));
        assert_eq!(prepared.track_hash, hash);
        assert!((prepared.beat_grid.bpm - 120.0).abs() < 0.5, "{}", prepared.beat_grid.bpm);
        let types: Vec<&str> = events.iter().filter_map(|e| e["type"].as_str()).collect();
        assert_eq!(types, ["prep.stage", "prep.stage", "prep.stage", "stems.started", "stems.done", "prep.stage"]);
    }

    #[test]
    fn a_missing_model_fails_with_the_stem_error_code() {
        let root = scratch("prep-no-model");
        let ctx = context(&root);
        let track = root.join("track.wav");
        write_track(&track);
        let mut events = Vec::new();
        let error = prepare(&ctx, "job-2", &track, DEFAULT_MODEL, &CancelToken::default(), &mut |e| events.push(e)).unwrap_err();
        assert_eq!(error.code, "model_missing");
        assert_eq!(events.last().unwrap()["type"], "stems.failed");
    }

    #[test]
    fn an_unreadable_file_fails_as_decode_failed() {
        let root = scratch("prep-no-file");
        let ctx = context(&root);
        let error = prepare(&ctx, "job-3", &root.join("missing.wav"), DEFAULT_MODEL, &CancelToken::default(), &mut |_| {}).unwrap_err();
        assert_eq!(error.code, "decode_failed");
    }
}
