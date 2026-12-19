//! The analysis crate in the app (`docs/analysis.md`): one queue per process, its `analysis-event`s for the webview, cached
//! results with the library's overrides applied, and the library's analysis summary kept in step with finished jobs.
//!
//! Library tracks reach the queue in two steps: the shell resolves a track's audio (a source plugin may fetch it), then
//! submits the file. A job is cancellable in both steps; while it resolves it is held here, not in the queue.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mint_studio_analysis::types::is_track_hash;
use mint_studio_analysis::{effective, AnalysisError, AnalysisEvent, AnalysisResult, Analyzer, ErrorCode, Input, Job, ModelSet, Options, Override, Priority, Queue, StemsRef};
use mint_studio_library::{AnalysisSummary, Library, LookupTrack, SetAnalysis, SetContentHash, UidArg};
use serde::Serialize;

/// A rejected analysis command: `code` is an `analysis-event` error code (`docs/analysis.md`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AnalysisFailure {
    pub code: &'static str,
    pub message: String,
}

impl From<AnalysisError> for AnalysisFailure {
    fn from(error: AnalysisError) -> Self {
        Self { code: error.code.as_str(), message: error.message }
    }
}

pub fn invalid(message: impl Into<String>) -> AnalysisFailure {
    AnalysisError::invalid(message).into()
}

pub type Emit = Arc<dyn Fn(&AnalysisEvent) + Send + Sync>;

/// A job whose audio is still being resolved.
struct Waiting {
    priority: Priority,
    cancelled: bool,
}

#[derive(Default)]
struct Jobs {
    waiting: HashMap<String, Waiting>,
    /// Jobs for a library track: job id to track uid, so a finished job updates that track.
    owners: HashMap<String, String>,
}

pub struct AnalysisService {
    analyzer: Arc<Analyzer>,
    queue: Queue,
    jobs: Arc<Mutex<Jobs>>,
    emit: Emit,
}

/// A job admitted by [`AnalysisService::admit`]; hand it to `enqueue` or `fail` once its audio is resolved.
pub struct Admitted {
    pub job_id: String,
}

impl AnalysisService {
    /// Starts the queue and a thread that forwards its events to `emit` and records finished library jobs in `library`.
    pub fn start(cache_dir: &std::path::Path, models: ModelSet, workers: usize, library: Option<Library>, emit: Emit) -> Self {
        let analyzer = Arc::new(Analyzer::new(cache_dir, models));
        analyzer.cache().sweep();
        let queue = Queue::start(analyzer.clone(), workers);
        let jobs = Arc::new(Mutex::new(Jobs::default()));
        let (events, owners, forward, results) = (queue.events(), jobs.clone(), emit.clone(), analyzer.clone());
        let _ = std::thread::Builder::new().name("mint-analysis-events".into()).spawn(move || {
            for event in events {
                if event.is_terminal() {
                    let owner = owners.lock().expect("analysis jobs").owners.remove(event.job_id());
                    if let (AnalysisEvent::Done { track_hash, .. }, Some(uid), Some(library)) = (&event, owner, &library) {
                        if let Some(cached) = results.cache().result(track_hash, &results.installed()) {
                            record(library, Some(&uid), &cached.result);
                        }
                    }
                }
                forward(&event);
            }
        });
        Self { analyzer, queue, jobs, emit }
    }

    pub fn analyzer(&self) -> &Arc<Analyzer> {
        &self.analyzer
    }

    /// Events of the queue from now on (subscribe before submitting).
    pub fn events(&self) -> std::sync::mpsc::Receiver<AnalysisEvent> {
        self.queue.events()
    }

    /// Submits a job whose input is at hand; `owner` is the library track it updates when done.
    pub fn submit(&self, job: Job, owner: Option<String>) -> Result<(), AnalysisFailure> {
        let job_id = job.job_id.clone();
        if let Some(uid) = &owner {
            self.jobs.lock().expect("analysis jobs").owners.insert(job_id.clone(), uid.clone());
        }
        self.queue.submit(job).map_err(|e| {
            self.jobs.lock().expect("analysis jobs").owners.remove(&job_id);
            e.into()
        })
    }

    /// Holds a job while its audio is resolved. `invalid_input` for an empty id or one already in use.
    pub fn admit(&self, job_id: &str, priority: Priority) -> Result<Admitted, AnalysisFailure> {
        if job_id.is_empty() {
            return Err(invalid("job_id is empty"));
        }
        let mut jobs = self.jobs.lock().expect("analysis jobs");
        if jobs.waiting.contains_key(job_id) || jobs.owners.contains_key(job_id) {
            return Err(invalid(format!("job {job_id:?} is already queued")));
        }
        jobs.waiting.insert(job_id.to_owned(), Waiting { priority, cancelled: false });
        Ok(Admitted { job_id: job_id.to_owned() })
    }

    /// Queues an admitted job's file, unless it was cancelled meanwhile (then it already has `analysis.cancelled`).
    pub fn enqueue(&self, admitted: Admitted, path: PathBuf, track_hash: Option<String>, force: bool, owner: Option<String>) {
        let Some(waiting) = self.jobs.lock().expect("analysis jobs").waiting.remove(&admitted.job_id) else { return };
        if waiting.cancelled {
            return;
        }
        let job = Job {
            job_id: admitted.job_id.clone(),
            input: Input::Path { path, track_hash: track_hash.filter(|h| is_track_hash(h)) },
            priority: waiting.priority,
            options: Options { force, ..Options::default() },
            on_decoded: None,
        };
        if let Err(failure) = self.submit(job, owner) {
            self.failed(admitted.job_id, failure);
        }
    }

    /// Ends an admitted job whose audio could not be resolved.
    pub fn fail(&self, admitted: Admitted, failure: AnalysisFailure) {
        let Some(waiting) = self.jobs.lock().expect("analysis jobs").waiting.remove(&admitted.job_id) else { return };
        if !waiting.cancelled {
            self.failed(admitted.job_id, failure);
        }
    }

    fn failed(&self, job_id: String, failure: AnalysisFailure) {
        let error_code = match failure.code {
            "decode_failed" => ErrorCode::DecodeFailed,
            "empty_audio" => ErrorCode::EmptyAudio,
            "cache_io_failed" => ErrorCode::CacheIoFailed,
            "queue_closed" => ErrorCode::QueueClosed,
            _ => ErrorCode::InvalidInput,
        };
        (self.emit)(&AnalysisEvent::Failed { job_id, error_code, message: failure.message });
    }

    /// Cancels a waiting or queued job; a job that already ended is left alone.
    pub fn cancel(&self, job_id: &str) {
        let mut jobs = self.jobs.lock().expect("analysis jobs");
        if let Some(waiting) = jobs.waiting.get_mut(job_id) {
            if !waiting.cancelled {
                waiting.cancelled = true;
                drop(jobs);
                (self.emit)(&AnalysisEvent::Cancelled { job_id: job_id.to_owned() });
            }
            return;
        }
        drop(jobs);
        self.queue.cancel(job_id);
    }

    pub fn set_priority(&self, job_id: &str, priority: Priority) {
        if let Some(waiting) = self.jobs.lock().expect("analysis jobs").waiting.get_mut(job_id) {
            waiting.priority = priority;
            return;
        }
        self.queue.set_priority(job_id, priority);
    }

    /// The cached result (stale ones too: they are used until a re-run replaces them), with the library's overrides when
    /// `effective` and the track is in the library.
    pub fn result(&self, track_hash: &str, effective_values: bool, library: Option<&Library>) -> Result<Option<AnalysisResult>, AnalysisFailure> {
        if !is_track_hash(track_hash) {
            return Err(invalid(format!("{track_hash:?} is not a track hash")));
        }
        let Some(cached) = self.analyzer.cache().result(track_hash, &self.analyzer.installed()) else { return Ok(None) };
        if !effective_values {
            return Ok(Some(cached.result));
        }
        let uid = library.and_then(|l| l.tracks_lookup(&LookupTrack::Hash { content_hash: track_hash.to_owned() }).ok()).map(|t| t.uid);
        Ok(Some(apply_override(library, uid.as_deref(), cached.result)?))
    }

    /// Re-analyses a track at batch priority once its stems exist, so sections learn `has_voice`. It decodes the file again
    /// rather than holding the PCM while it waits behind other batch work.
    pub fn refresh_voice(&self, job_id: String, path: PathBuf, track_hash: &str, model_id: &str, owner: Option<String>) {
        let options = Options { voice: Some(StemsRef { model_id: model_id.to_owned() }), ..Options::default() };
        let job = Job { job_id, input: Input::Path { path, track_hash: Some(track_hash.to_owned()) }, priority: Priority::Batch, options, on_decoded: None };
        if let Err(failure) = self.submit(job, owner) {
            eprintln!("analysis {}: {}", failure.code, failure.message);
        }
    }
}

/// `result` with the user's grid and key from the library applied; unchanged without a library track or override.
pub fn apply_override(library: Option<&Library>, uid: Option<&str>, result: AnalysisResult) -> Result<AnalysisResult, AnalysisFailure> {
    let (Some(library), Some(uid)) = (library, uid) else { return Ok(result) };
    let stored = library.tracks_analysis_override(&UidArg { uid: uid.to_owned() }).map_err(|e| AnalysisFailure { code: "cache_io_failed", message: format!("library: {e}") })?;
    let Some(stored) = stored else { return Ok(result) };
    let value = serde_json::to_value(&stored).map_err(|e| invalid(e.to_string()))?;
    let over: Override = serde_json::from_value(value).map_err(|e| invalid(format!("the library's override does not read as analysis-override: {e}")))?;
    Ok(effective(&result, &over)?)
}

/// The library's summary of a result (`docs/library.md`, `tracks_set_analysis`).
pub fn summary(result: &AnalysisResult) -> AnalysisSummary {
    let key = result.key.as_ref().and_then(|k| serde_json::from_value(serde_json::json!({"tonic": k.tonic, "mode": k.mode})).ok());
    AnalysisSummary {
        bpm: result.bpm,
        key_confidence: key.and(result.key.as_ref()).map(|k| k.confidence.clamp(0.0, 1.0)),
        key,
        energy: Some(result.energy),
        loudness_lufs: result.loudness.integrated_lufs,
        grid_trust: result.grid.as_ref().map(|g| g.trust),
        beats_per_bar: result.grid.as_ref().map(|g| g.beats_per_bar),
        downbeat_index: result.grid.as_ref().map(|g| g.downbeat_index),
        analyzed_at: result.analysed_at.clone(),
        analysis_version: result.analysis_version,
    }
}

/// Gives a library track its content hash (when known by uid) and stores the result's summary. The library is the DJ's
/// record, not the analysis: a failed write is logged and the analysis stands.
pub fn record(library: &Library, uid: Option<&str>, result: &AnalysisResult) {
    if let Some(uid) = uid {
        if let Err(e) = library.tracks_set_content_hash(&SetContentHash { uid: uid.to_owned(), content_hash: result.track_hash.clone() }) {
            eprintln!("library: content hash of {uid} not stored: {e}");
            return;
        }
    }
    if let Err(e) = library.tracks_set_analysis(&SetAnalysis { content_hash: result.track_hash.clone(), summary: summary(result) }) {
        eprintln!("library: analysis of {} not stored: {e}", result.track_hash);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_studio_library::{EnsureTrack, GridInput, OpenOptions, Uids};
    use serde_json::json;
    use std::path::Path;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    const RATE: u32 = 44_100;

    /// `seconds` of 120 bpm kicks.
    fn write_track(path: &Path, seconds: u32) {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..RATE * seconds {
            let into = (i % (RATE / 2)) as f32;
            let sample = ((-(into) / 600.0).exp() * (std::f32::consts::TAU * 60.0 * into / RATE as f32).sin() * 18_000.0) as i16;
            writer.write_sample(sample).unwrap();
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn service(root: &Path, library: Option<Library>) -> (AnalysisService, Receiver<AnalysisEvent>) {
        let (sender, events) = channel();
        let sender = Mutex::new(sender);
        let emit: Emit = Arc::new(move |event: &AnalysisEvent| {
            let _ = sender.lock().unwrap().send(event.clone());
        });
        (AnalysisService::start(&root.join("cache"), ModelSet::none(), 1, library, emit), events)
    }

    fn terminal(events: &Receiver<AnalysisEvent>, job_id: &str) -> AnalysisEvent {
        loop {
            let event = events.recv_timeout(Duration::from_secs(60)).expect("the job ends");
            if event.job_id() == job_id && event.is_terminal() {
                return event;
            }
        }
    }

    #[test]
    fn a_library_track_is_analysed_recorded_and_read_back_with_its_override() {
        let root = crate::testutil::scratch_dir("analysis-library");
        let library = Library::open(&OpenOptions { path: root.join("library").join("library.db"), read_only: false }).unwrap();
        let ensure: EnsureTrack = serde_json::from_value(json!({"plugin_id": "org.test.source", "track": {"id": "t1", "title": "Kicks", "artist": "Fictional"}})).unwrap();
        let uid = library.tracks_ensure(&ensure).unwrap().uid;
        let track = root.join("kicks.wav");
        write_track(&track, 20);
        let (service, events) = service(&root, Some(library.clone()));

        let job = service.admit("one", Priority::Deck).unwrap();
        assert_eq!(service.admit("one", Priority::Deck).err().map(|f| f.code), Some("invalid_input"), "a job id is used once");
        service.enqueue(job, track.clone(), None, false, Some(uid.clone()));
        let AnalysisEvent::Done { track_hash, cached: false, .. } = terminal(&events, "one") else { panic!("the analysis did not finish") };

        let stored = library.tracks_get(&Uids { uids: vec![uid.clone()] }).unwrap().tracks.remove(0);
        assert_eq!(stored.content_hash.as_deref(), Some(track_hash.as_str()));
        let summary = stored.analysis.expect("the summary is recorded");
        assert!((summary.bpm.unwrap() - 120.0).abs() < 0.5, "{summary:?}");

        let analysed = service.result(&track_hash, false, Some(&library)).unwrap().expect("cached");
        assert_eq!(analysed.grid.as_ref().unwrap().source, mint_studio_analysis::types::Source::Dsp);
        let beats: Vec<f64> = (0..40).map(|i| f64::from(i) * 0.5).collect();
        let grid: GridInput = serde_json::from_value(json!({"track": uid, "beats_per_bar": 4, "locked": false, "origin": "user", "beats": beats, "bpm": 120.0, "downbeat_index": 0})).unwrap();
        library.grid_put(&grid).unwrap();
        let user = service.result(&track_hash, true, Some(&library)).unwrap().expect("cached");
        assert_eq!(user.grid.unwrap().source, mint_studio_analysis::types::Source::User);

        assert_eq!(service.result("../etc", false, None).unwrap_err().code, "invalid_input");
        assert_eq!(service.result(&"0".repeat(64), false, None).unwrap(), None);
    }

    #[test]
    fn waiting_jobs_can_be_cancelled_or_failed_and_never_reach_the_queue() {
        let root = crate::testutil::scratch_dir("analysis-waiting");
        let track = root.join("kicks.wav");
        write_track(&track, 10);
        let (service, events) = service(&root, None);

        let job = service.admit("gone", Priority::Batch).unwrap();
        service.set_priority("gone", Priority::Deck);
        service.cancel("gone");
        service.enqueue(job, track, None, false, None);
        assert_eq!(terminal(&events, "gone"), AnalysisEvent::Cancelled { job_id: "gone".into() });

        let job = service.admit("lost", Priority::Batch).unwrap();
        service.fail(job, AnalysisFailure { code: "decode_failed", message: "the source is offline".into() });
        let AnalysisEvent::Failed { error_code, .. } = terminal(&events, "lost") else { panic!("not failed") };
        assert_eq!(error_code, ErrorCode::DecodeFailed);
        assert!(events.recv_timeout(Duration::from_millis(300)).is_err(), "nothing else was queued");
    }
}
