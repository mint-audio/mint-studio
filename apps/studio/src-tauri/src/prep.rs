//! Track preparation (`docs/stems.md`, `docs/analysis.md`, `docs/engine-protocol.md` Mix-only decks): decode once, analyse
//! (cached by track hash) at deck priority, announce what a mix load needs so the deck plays while the stems split, then
//! split at deck priority and name the stems entry the deck swaps to.
//!
//! `emit` receives `prep.stage` (`decode`, `analyse`, `stems`, `ready`), `prep.analysed` (the mix load: `mix {path,
//! track_hash}` or null when the engine cannot decode the file's format, `beat_grid` or null for a gridless track, `gain_db`,
//! and the effective `analysis`), then the split's own `stem-event`s verbatim.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

use mint_studio_analysis::{beat_grid, AnalysisEvent, AnalysisResult, BeatGrid, Input as AnalysisInput, Job, Options, Priority as AnalysisPriority};
use mint_studio_library::{Library, LookupTrack, SetStems, Track};
use mint_studio_stems::audio::decode_track;
use mint_studio_stems::bench::{WorkerCommand, DEFAULT_TIMEOUT};
use mint_studio_stems::engine::{Engine, EngineConfig, Input, JobRequest};
use mint_studio_stems::queue::{Priority, Queue};
use mint_studio_stems::types::{AudioFormat, ErrorCode, EventKind};
use mint_studio_stems::SplitError;
use serde::Serialize;
use serde_json::{json, Value};

use crate::analysis_service::{self, AnalysisService};

pub const DEFAULT_MODEL: &str = "htdemucs";

/// File extensions the engine decodes in a mix load (`engine-command` `mix.path`).
const MIX_EXTENSIONS: [&str; 5] = ["wav", "flac", "mp3", "ogg", "m4a"];

#[derive(Clone, Debug)]
pub struct PrepContext {
    pub cache_dir: PathBuf,
    pub models_dir: PathBuf,
    pub runtime_dir: PathBuf,
}

/// The process's split queue, opened on first use (it reads the model registry).
pub struct Splitter {
    ctx: PrepContext,
    opened: Mutex<Option<Arc<(Arc<Engine>, Queue)>>>,
}

impl Splitter {
    pub fn new(ctx: PrepContext) -> Self {
        Self { ctx, opened: Mutex::new(None) }
    }

    /// The split engine and its queue.
    pub fn open(&self) -> Result<Arc<(Arc<Engine>, Queue)>, PrepError> {
        let mut opened = self.opened.lock().expect("splitter lock");
        if let Some(both) = opened.as_ref() {
            return Ok(both.clone());
        }
        let engine = Arc::new(
            Engine::new(EngineConfig {
                cache_dir: self.ctx.cache_dir.clone(),
                models_dir: self.ctx.models_dir.clone(),
                runtime_dir: self.ctx.runtime_dir.clone(),
                worker: WorkerCommand::current_exe().map_err(|e| PrepError::new(ErrorCode::ProviderLoadFailed.to_string(), e.to_string()))?,
                bench_timeout: DEFAULT_TIMEOUT,
                format: AudioFormat::Flac,
                fault: None,
            })
            .map_err(stems_error)?,
        );
        let both = Arc::new((engine.clone(), Queue::new(engine)));
        *opened = Some(both.clone());
        Ok(both)
    }

    /// The split engine, for benchmarks.
    pub fn engine(&self) -> Result<Arc<Engine>, PrepError> {
        Ok(self.open()?.0.clone())
    }
}

/// Cancels a prep job wherever it is: before a stage starts, or inside the analysis or split queue.
#[derive(Clone, Default)]
pub struct PrepCancel {
    cancelled: Arc<AtomicBool>,
    actions: Arc<Mutex<Vec<Box<dyn Fn() + Send>>>>,
}

impl PrepCancel {
    pub fn cancel(&self) {
        let actions = self.actions.lock().expect("cancel lock");
        self.cancelled.store(true, Ordering::SeqCst);
        actions.iter().for_each(|cancel| cancel());
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Runs `action` on cancel, or now when the job is already cancelled.
    fn on_cancel(&self, action: Box<dyn Fn() + Send>) {
        let mut actions = self.actions.lock().expect("cancel lock");
        if self.is_cancelled() {
            action();
        }
        actions.push(action);
    }

    fn check(&self) -> Result<(), PrepError> {
        if self.is_cancelled() {
            return Err(PrepError::new("cancelled", "the preparation was cancelled"));
        }
        Ok(())
    }
}

/// What a deck plays before its stems exist (`deck.load` `mix`).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MixRef {
    pub path: String,
    pub track_hash: String,
}

/// What the UI sends in `deck.load`, plus how the stems were made.
#[derive(Debug, Serialize, PartialEq)]
pub struct Prepared {
    pub track_hash: String,
    pub model_id: String,
    /// `None` for a gridless track (`deck.load` without `beat_grid`).
    pub beat_grid: Option<BeatGrid>,
    /// 0 to 1 from the grid fit; `None` without a grid.
    pub grid_trust: Option<f64>,
    /// The auto-gain for `deck.load` `gain_db`; `None` for a silent track.
    pub gain_db: Option<f64>,
    pub mix: Option<MixRef>,
    /// The analysis with the library's overrides applied.
    pub analysis: AnalysisResult,
    pub cached: bool,
    pub provider: String,
    pub device: String,
    pub duration_seconds: f64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct PrepError {
    /// A stem error code (`stem-error-code`), an analysis error code (`docs/analysis.md`) or `cancelled`.
    pub code: String,
    pub message: String,
}

impl PrepError {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

fn stems_error(error: SplitError) -> PrepError {
    PrepError::new(error.code.to_string(), error.message)
}

/// The services a prep job uses.
pub struct Services<'a> {
    pub analysis: &'a Arc<AnalysisService>,
    pub splitter: &'a Splitter,
    pub library: Option<&'a Library>,
}

pub struct Request<'a> {
    pub job_id: &'a str,
    pub input: &'a Path,
    /// The source track, to find it in the library (overrides, summary, stems flag).
    pub track: Option<(&'a str, &'a str)>,
    pub model_id: &'a str,
}

/// The engine decodes these in a mix load; another file can only be played once split.
fn mix_ref(input: &Path, track_hash: &str) -> Option<MixRef> {
    let ext = input.extension()?.to_str()?.to_ascii_lowercase();
    let path = input.to_str()?.to_owned();
    MIX_EXTENSIONS.contains(&ext.as_str()).then(|| MixRef { path, track_hash: track_hash.to_owned() })
}

/// Waits for the analysis of a decoded track at deck priority, or takes the cached one (stale results are used until the
/// batch re-run replaces them).
fn analyse(services: &Services, request: &Request, decoded: &Arc<mint_studio_stems::audio::DecodedTrack>, cancel: &PrepCancel) -> Result<AnalysisResult, PrepError> {
    let analyzer = services.analysis.analyzer();
    if let Some(cached) = analyzer.cache().result(&decoded.track_hash, &analyzer.installed()) {
        return Ok(cached.result);
    }
    let job_id = format!("prep:{}", request.job_id);
    let events = services.analysis.events();
    let job = Job { job_id: job_id.clone(), input: AnalysisInput::Decoded(decoded.clone()), priority: AnalysisPriority::Deck, options: Options::default(), on_decoded: None };
    services.analysis.submit(job, None).map_err(|f| PrepError::new(f.code, f.message))?;
    let (analysis, id) = (services.analysis.clone(), job_id.clone());
    cancel.on_cancel(Box::new(move || analysis.cancel(&id)));
    for event in events.iter().filter(|e| e.job_id() == job_id) {
        match event {
            AnalysisEvent::Done { track_hash, .. } => {
                return analyzer.cache().result(&track_hash, &analyzer.installed()).map(|c| c.result).ok_or_else(|| PrepError::new("cache_io_failed", format!("the analysis of {track_hash} is not readable")));
            }
            AnalysisEvent::Failed { error_code, message, .. } => return Err(PrepError::new(error_code.as_str(), message)),
            AnalysisEvent::Cancelled { .. } => return Err(PrepError::new("cancelled", "the preparation was cancelled")),
            _ => cancel.check()?,
        }
    }
    Err(PrepError::new("queue_closed", "the analysis queue stopped"))
}

/// Runs one prep job on the calling (blocking) thread.
pub fn prepare(services: &Services, request: &Request, cancel: &PrepCancel, emit: &mut dyn FnMut(Value)) -> Result<Prepared, PrepError> {
    let job_id = request.job_id;
    let stage = |name: &str| json!({"type": "prep.stage", "job_id": job_id, "stage": name});
    emit(stage("decode"));
    cancel.check()?;
    let decoded = decode_track(request.input).map_err(stems_error)?;
    let hash = decoded.track_hash.clone();

    emit(stage("analyse"));
    cancel.check()?;
    let library_track: Option<Track> = services.library.zip(request.track).and_then(|(library, (plugin_id, track_id))| library.tracks_lookup(&LookupTrack::Location { plugin_id: plugin_id.to_owned(), track_id: track_id.to_owned() }).ok());
    let uid = library_track.as_ref().map(|t| t.uid.clone());
    let analysis = analyse(services, request, &decoded, cancel)?;
    if let Some(library) = services.library {
        let known = library_track.as_ref().is_some_and(|t| t.content_hash.as_deref() == Some(hash.as_str()) && t.analysis.as_ref().is_some_and(|a| a.analyzed_at == analysis.analysed_at));
        if uid.is_some() && !known {
            analysis_service::record(library, uid.as_deref(), &analysis);
        }
    }
    let voiced = analysis.voice_model_id.is_some();
    let analysis = analysis_service::apply_override(services.library, uid.as_deref(), analysis).map_err(|f| PrepError::new(f.code, f.message))?;
    let grid = beat_grid(&analysis);
    let mix = mix_ref(request.input, &hash);
    emit(json!({"type": "prep.analysed", "job_id": job_id, "track_hash": hash, "mix": mix, "beat_grid": grid, "gain_db": analysis.loudness.gain_db, "analysis": analysis}));

    emit(stage("stems"));
    cancel.check()?;
    let both = services.splitter.open()?;
    let (engine, queue) = (&both.0, &both.1);
    let (sender, events) = channel();
    let split = JobRequest { input: Input::Decoded(decoded), model_id: request.model_id.to_owned(), hop_percent: None, provider: None };
    queue
        .submit(job_id, split, Priority::Deck, Box::new(move |event| {
            let _ = sender.send(event);
        }))
        .map_err(stems_error)?;
    let (stems_cancel, id) = (both.clone(), job_id.to_owned());
    cancel.on_cancel(Box::new(move || {
        stems_cancel.1.cancel(&id);
    }));
    let mut cached = false;
    let mut outcome = Err(PrepError::new("cancelled", "the split stopped without an outcome"));
    for event in events {
        let terminal = event.is_terminal();
        match &event.kind {
            EventKind::Done { cached: hit, .. } => {
                cached = *hit;
                outcome = Ok(());
            }
            EventKind::Failed { error_code, message } => outcome = Err(PrepError::new(error_code.to_string(), message.clone())),
            EventKind::Cancelled => outcome = Err(PrepError::new("cancelled", "the preparation was cancelled")),
            _ => {}
        }
        if let Ok(value) = serde_json::to_value(&event) {
            emit(value);
        }
        if terminal {
            break;
        }
    }
    outcome?;
    let meta = engine.cache().lookup(&hash, request.model_id).ok_or_else(|| PrepError::new(ErrorCode::CacheIoFailed.to_string(), format!("the stems of {hash} with {} are not readable", request.model_id)))?;
    if let (Some(library), Some(_)) = (services.library, &uid) {
        if let Err(e) = library.tracks_set_stems(&SetStems { content_hash: hash.clone(), has_stems: true }) {
            eprintln!("library: stems of {hash} not recorded: {e}");
        }
    }
    if !voiced {
        services.analysis.refresh_voice(format!("prep:{job_id}:voice"), request.input.to_path_buf(), &hash, request.model_id, uid);
    }
    emit(stage("ready"));
    Ok(Prepared {
        track_hash: meta.track_hash,
        model_id: meta.model_id,
        grid_trust: analysis.grid.as_ref().map(|g| g.trust),
        gain_db: analysis.loudness.gain_db,
        beat_grid: grid,
        mix,
        analysis,
        cached,
        provider: meta.provider.to_string(),
        device: meta.device,
        duration_seconds: meta.duration_seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_studio_analysis::ModelSet;
    use mint_studio_stems::types::{CacheMeta, Layout, Provider};

    const RATE: u32 = 44_100;

    /// `seconds` of a 120 bpm kick pattern, stereo.
    fn kicks(seconds: u32) -> Vec<f32> {
        (0..RATE * seconds)
            .map(|i| {
                let into = (i % (RATE / 2)) as f32;
                (-(into) / 600.0).exp() * (std::f32::consts::TAU * 60.0 * into / RATE as f32).sin() * 0.6
            })
            .collect()
    }

    fn write_wav(path: &Path, mono: &[f32]) {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for v in mono {
            let sample = (v * 30_000.0) as i16;
            writer.write_sample(sample).unwrap();
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
    }

    struct Rig {
        root: PathBuf,
        analysis: Arc<AnalysisService>,
        splitter: Splitter,
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let root = crate::testutil::scratch_dir(name);
            let models = root.join("models");
            std::fs::create_dir_all(&models).unwrap();
            std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates/stems/models/htdemucs.json"), models.join("htdemucs.json")).unwrap();
            let ctx = PrepContext { cache_dir: root.join("cache"), models_dir: models, runtime_dir: root.join("runtime") };
            let analysis = Arc::new(AnalysisService::start(&ctx.cache_dir, ModelSet::none(), 1, None, Arc::new(|_| {})));
            Self { root, analysis, splitter: Splitter::new(ctx) }
        }

        fn prepare(&self, job_id: &str, input: &Path, cancel: &PrepCancel) -> (Result<Prepared, PrepError>, Vec<Value>) {
            let services = Services { analysis: &self.analysis, splitter: &self.splitter, library: None };
            let mut events = Vec::new();
            let out = prepare(&services, &Request { job_id, input, track: None, model_id: DEFAULT_MODEL }, cancel, &mut |e| events.push(e));
            (out, events)
        }

        /// A finished split of `track` (wav stems), as if a GPU had made it.
        fn cache_stems(&self, track: &Path) -> String {
            let hash = decode_track(track).unwrap().track_hash.clone();
            let entry = self.root.join("cache").join("stems").join(&hash).join(DEFAULT_MODEL);
            std::fs::create_dir_all(&entry).unwrap();
            let files: Vec<String> = ["voice", "drums", "bass", "rest"].iter().map(|s| format!("{s}.wav")).collect();
            let quarter: Vec<f32> = kicks(20).iter().map(|v| v / 4.0).collect();
            for file in &files {
                write_wav(&entry.join(file), &quarter);
            }
            let meta = CacheMeta {
                schema_version: 1, track_hash: hash.clone(), model_id: DEFAULT_MODEL.into(), model_version: Some("1.0.0".into()),
                model_sha256: "d05c269d0178d2a72ad484b10b11dd370193fc923201c3b27a99f848745db70a".into(), layout: Layout::StereoPerStem,
                format: AudioFormat::Wav, files, decode_sample_rate: RATE, sample_rate: RATE, duration_seconds: 20.0, provider: Provider::Cuda,
                device: "Test GPU".into(), ort_version: "1.32.0".into(), hop_percent: 75, split_seconds: 1.0, rtf: 20.0, created_at: "2026-01-01T00:00:00Z".into(),
            };
            std::fs::write(entry.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
            std::fs::write(entry.join("done"), "").unwrap();
            hash
        }
    }

    fn types(events: &[Value]) -> Vec<&str> {
        events.iter().map(|e| if e["type"] == "prep.stage" { e["stage"].as_str().unwrap() } else { e["type"].as_str().unwrap() }).collect()
    }

    #[test]
    fn decodes_once_announces_the_mix_load_then_reuses_a_cached_split() {
        let rig = Rig::new("prep-cache-hit");
        let track = rig.root.join("track.wav");
        write_wav(&track, &kicks(20));
        let hash = rig.cache_stems(&track);

        let (prepared, events) = rig.prepare("job-1", &track, &PrepCancel::default());
        let prepared = prepared.unwrap();
        assert_eq!(types(&events), ["decode", "analyse", "prep.analysed", "stems", "stems.started", "stems.done", "ready"]);
        let analysed = &events[2];
        assert_eq!(analysed["mix"], json!({"path": track.to_str().unwrap(), "track_hash": hash}));
        assert!((analysed["beat_grid"]["bpm"].as_f64().unwrap() - 120.0).abs() < 0.5, "{}", analysed["beat_grid"]);
        assert_eq!(analysed["analysis"]["track_hash"], hash.as_str());
        assert!(prepared.cached);
        assert_eq!((prepared.provider.as_str(), prepared.device.as_str(), prepared.track_hash.as_str()), ("cuda", "Test GPU", hash.as_str()));
        assert!(prepared.gain_db.is_some());
        assert!(rig.root.join("cache/analysis").join(&hash).join("result.json").is_file(), "the analysis is cached by track hash");
        assert!(rig.root.join("cache/analysis").join(&hash).join("waveform-mix.v2.bin").is_file());

        // A second prepare takes the cached analysis.
        let (again, events) = rig.prepare("job-2", &track, &PrepCancel::default());
        assert_eq!(again.unwrap().analysis.analysed_at, prepared.analysis.analysed_at);
        assert_eq!(types(&events)[..3], ["decode", "analyse", "prep.analysed"]);
    }

    #[test]
    fn a_gridless_track_still_gets_a_mix_load() {
        let rig = Rig::new("prep-gridless");
        let track = rig.root.join("short.wav");
        write_wav(&track, &kicks(5));
        let (prepared, events) = rig.prepare("job-3", &track, &PrepCancel::default());
        let analysed = events.iter().find(|e| e["type"] == "prep.analysed").expect("the mix load is announced");
        assert!(analysed["beat_grid"].is_null() && analysed["mix"]["path"].is_string(), "{analysed}");
        // No weights are installed, so the split itself fails after the mix load was announced.
        assert_eq!(prepared.unwrap_err().code, "model_missing");
    }

    #[test]
    fn an_unreadable_file_fails_as_decode_failed() {
        let rig = Rig::new("prep-no-file");
        let (prepared, _) = rig.prepare("job-4", &rig.root.join("missing.wav"), &PrepCancel::default());
        assert_eq!(prepared.unwrap_err().code, "decode_failed");
    }

    #[test]
    fn a_cancelled_job_stops_before_its_next_stage() {
        let rig = Rig::new("prep-cancel");
        let track = rig.root.join("track.wav");
        write_wav(&track, &kicks(20));
        let cancel = PrepCancel::default();
        cancel.cancel();
        let (prepared, events) = rig.prepare("job-5", &track, &cancel);
        assert_eq!(prepared.unwrap_err().code, "cancelled");
        assert_eq!(types(&events), ["decode"]);
    }

    #[test]
    fn only_formats_the_engine_decodes_are_mix_loads() {
        assert!(mix_ref(Path::new("/music/a.FLAC"), "h").is_some());
        assert!(mix_ref(Path::new("/music/a.aiff"), "h").is_none());
        assert!(mix_ref(Path::new("/music/noext"), "h").is_none());
    }
}
