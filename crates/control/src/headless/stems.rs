//! Stem setup and splitting in this process (docs/stems.md, Provisioning and Batches): the provisioner over
//! `<data>/models`, `runtime`, `cache` and `consent.json`, and a split queue whose batches can feed analysis with the
//! track they decoded.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mint_studio_analysis::{Input as AnalysisInput, Job as AnalysisJob, Options as AnalysisOptions, Priority as AnalysisPriority, Queue as AnalysisQueue};
use mint_studio_library::{SetContentHash, SetStems};
use mint_studio_stems::audio::DecodedTrack;
use mint_studio_stems::bench::{WorkerCommand, DEFAULT_TIMEOUT};
use mint_studio_stems::engine::{first_run, Engine, EngineConfig};
use mint_studio_stems::provision::{DataDirs, InstallOptions, PlanRequest, Provisioner, DEFAULT_MODEL};
use mint_studio_stems::queue::{BatchError, OnDecoded, Queue};
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{
    Asset, AssetKind, AudioFormat, ModelState, PackState, BatchEvent, BatchEventKind, BatchItem, BatchRequest, ErrorCode as SplitCode, Event as StemEvent, EventKind, ProvisionErrorCode, ProvisionEvent, ProvisionEventKind, Sources,
};
use serde_json::{json, Value};

use super::facts::{self, location};
use super::jobs::await_analysis;
use super::{analysis_error, input, library_error, output, provision_error, split_error, DataPaths, HeadlessBackend};
use crate::backend::{BackendError, BackendResult};
use crate::jobs::JobHandle;
use crate::protocol::Domain;

/// How often a waiting job looks at cancellation.
const TICK: Duration = Duration::from_millis(50);

/// The split engine and its queue, opened once per process.
pub(super) struct Splitter {
    engine: Arc<Engine>,
    queue: Queue,
}

impl Splitter {
    pub fn open(paths: &DataPaths) -> BackendResult<Self> {
        let worker = WorkerCommand::current_exe().map_err(|e| BackendError::owner(Domain::Stems, "provider_load_failed", e.to_string()))?;
        let engine = Arc::new(
            Engine::new(EngineConfig {
                cache_dir: paths.cache.clone(),
                models_dir: paths.models.clone(),
                runtime_dir: paths.runtime.clone(),
                worker,
                bench_timeout: DEFAULT_TIMEOUT,
                format: AudioFormat::Flac,
                fault: None,
            })
            .map_err(|e| split_error(&e))?,
        );
        Ok(Splitter { queue: Queue::new(engine.clone()), engine })
    }
}

fn provisioner(backend: &HeadlessBackend) -> BackendResult<Provisioner> {
    backend.seed_models()?;
    let paths = backend.paths();
    let user = paths.sources.is_file().then_some(paths.sources.as_path());
    let sources = Sources::effective(user).map_err(|e| provision_error(&e))?;
    let dirs = DataDirs { models: paths.models.clone(), runtime: paths.runtime.clone(), cache: paths.cache.clone(), consent: paths.consent.clone() };
    Provisioner::new(dirs, sources).map_err(|e| provision_error(&e))
}

fn stems_refusal(code: ProvisionErrorCode, message: impl Into<String>) -> BackendError {
    BackendError::owner(Domain::Stems, super::code_name(&code), message)
}

/// `stems.status`.
pub(super) fn status(backend: &HeadlessBackend) -> BackendResult<Value> {
    output(provisioner(backend)?.status())
}

/// Whether a split can run here: the default stem model and an ONNX Runtime pack are both installed (docs/control.md,
/// Offline render). Without them `export.track` renders the full mix instead of failing on the split.
pub(super) fn can_split(backend: &HeadlessBackend) -> BackendResult<bool> {
    let status = provisioner(backend)?.status();
    let model = status.models.iter().any(|m| m.model_id == DEFAULT_MODEL && matches!(m.state, ModelState::Installed | ModelState::Unchecked));
    let runtime = status.runtime_packs.iter().any(|p| matches!(p.state, PackState::Installed | PackState::Unmanaged));
    Ok(model && runtime)
}

/// `stems.setup.plan`.
pub(super) fn plan(backend: &HeadlessBackend, p: &Value) -> BackendResult<Value> {
    let request = PlanRequest { model_id: p["model_id"].as_str(), analysis: p["analysis"].as_bool().unwrap_or(false) };
    output(provisioner(backend)?.plan(&request).map_err(|e| provision_error(&e))?)
}

/// `stems.setup.consent`: records acceptance of the licence the user was shown (`spdx`), which must still be the asset's.
pub(super) fn consent(backend: &HeadlessBackend, p: &Value) -> BackendResult<Value> {
    let asset: Asset = input(Domain::Stems, p["asset"].clone())?;
    let spdx = p["spdx"].as_str().unwrap_or_default();
    let provisioner = provisioner(backend)?;
    let status = provisioner.status();
    let current = match asset.kind {
        AssetKind::Model => status.models.iter().find(|m| m.model_id == asset.id).map(|m| m.license.spdx.clone()),
        AssetKind::AnalysisModel => status.analysis_models.iter().find(|m| m.model_id == asset.id).map(|m| m.license.spdx.clone()),
        AssetKind::RuntimePack => return Err(stems_refusal(ProvisionErrorCode::ManifestInvalid, format!("{asset} has no licence to accept"))),
    };
    let current = current.ok_or_else(|| stems_refusal(ProvisionErrorCode::SourceMissing, format!("{asset} is not in the model registry")))?;
    if current != spdx {
        return Err(stems_refusal(ProvisionErrorCode::LicenseUnverified, format!("{asset} is licensed {current}, not {spdx}; read the licence again")));
    }
    output(json!({"consents": provisioner.record_consent(&asset).map_err(|e| provision_error(&e))?}))
}

/// Runs a provisioning step, forwarding cancellation and byte progress; answers its terminal event.
fn provision_job(job: &JobHandle, work: impl FnOnce(&CancelToken, &mut dyn FnMut(ProvisionEvent)) -> Result<(), mint_studio_stems::ProvisionError> + Send) -> BackendResult<Value> {
    let cancel = CancelToken::default();
    let (done_tx, done_rx) = mpsc::channel();
    let watch = cancel.clone();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            while done_rx.recv_timeout(TICK).is_err() {
                if job.is_cancelled() {
                    watch.cancel();
                    return;
                }
            }
        });
        let mut last = Value::Null;
        let outcome = work(&cancel, &mut |event: ProvisionEvent| {
            if let ProvisionEventKind::Progress { done_bytes, total_bytes, .. } = &event.kind {
                job.progress(*done_bytes, Some(*total_bytes));
            }
            last = serde_json::to_value(&event).unwrap_or(Value::Null);
        });
        let _ = done_tx.send(());
        match outcome {
            Ok(()) => Ok(last),
            Err(e) if e.code == ProvisionErrorCode::Cancelled => Err(BackendError::Cancelled),
            Err(e) => Err(provision_error(&e)),
        }
    })
}

/// `stems.setup.install`: every `ready` step of the plan, in order; a step that needs consent or is blocked stops it.
pub(super) fn install(backend: &HeadlessBackend, p: &Value, job: &JobHandle) -> BackendResult<Value> {
    let provisioner = provisioner(backend)?;
    let request = PlanRequest { model_id: p["model_id"].as_str(), analysis: p["analysis"].as_bool().unwrap_or(false) };
    let plan = provisioner.plan(&request).map_err(|e| provision_error(&e))?;
    let mut installed = Vec::new();
    for step in &plan.steps {
        let state = super::code_name(&step.state);
        if state != "ready" {
            let code = step.blocked_code.unwrap_or(ProvisionErrorCode::LicenseUnverified);
            let message = step.blocked_reason.clone().unwrap_or_else(|| format!("{} is {state}; run stems.setup.plan and resolve it first", step.asset));
            return Err(stems_refusal(code, message));
        }
        let event = provision_job(job, |cancel, emit| provisioner.install(job.id(), &step.asset, InstallOptions::default(), cancel, emit))?;
        installed.push(json!({"asset": step.asset, "event": event}));
    }
    let splitter = backend.splitter()?;
    let model_id = plan.model_id.clone();
    let first = first_run(&splitter.engine, &model_id, &CancelToken::default()).map_err(|e| split_error(&e))?;
    Ok(json!({"model_id": model_id, "installed": installed, "first_run": output(first)?}))
}

/// `stems.setup.import`: weights from a file, or a runtime pack from a folder.
pub(super) fn import(backend: &HeadlessBackend, p: &Value, job: &JobHandle) -> BackendResult<Value> {
    let provisioner = provisioner(backend)?;
    let asset: Asset = input(Domain::Stems, p["asset"].clone())?;
    let path = super::absolute(p["path"].as_str().unwrap_or_default())?;
    let event = match asset.kind {
        AssetKind::RuntimePack => {
            let (_, sha256) = provisioner.read_pack(&asset.id, &path).map_err(|e| provision_error(&e))?;
            provision_job(job, |cancel, emit| provisioner.import_pack(job.id(), &asset.id, &path, Some(&sha256), cancel, emit))?
        }
        _ => provision_job(job, |cancel, emit| provisioner.import_file(job.id(), &asset, &path, cancel, emit))?,
    };
    Ok(json!({"asset": asset, "event": event}))
}

/// `stems.benchmark`: the first-run benchmark of a model (stored results are reused).
pub(super) fn benchmark(backend: &HeadlessBackend, p: &Value, job: &JobHandle) -> BackendResult<Value> {
    let splitter = backend.splitter()?;
    let cancel = CancelToken::default();
    let model_id = p["model_id"].as_str().unwrap_or(DEFAULT_MODEL).to_owned();
    let watch = cancel.clone();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            while done_rx.recv_timeout(TICK).is_err() {
                if job.is_cancelled() {
                    watch.cancel();
                    return;
                }
            }
        });
        let outcome = first_run(&splitter.engine, &model_id, &cancel);
        let _ = done_tx.send(());
        match outcome {
            Ok(first) => output(first),
            Err(e) if e.code == SplitCode::Cancelled => Err(BackendError::Cancelled),
            Err(e) => Err(split_error(&e)),
        }
    })
}

/// What the split items settled as, by item id.
#[derive(Default)]
struct Settled {
    hashes: HashMap<String, String>,
    failures: Vec<(String, String, String)>,
}

/// `stems.split` (and the split `export.track` asks for): a batch over the tracks' files, each finished track's hash and
/// `has_stems` recorded; with `analyze`, each track the batch decodes goes to analysis with that same decoded audio.
pub(super) fn split(backend: &HeadlessBackend, uids: &[String], model_id: Option<&str>, analyze: bool, job: &JobHandle) -> BackendResult<Value> {
    let library = backend.library_handle();
    let tracks = facts::tracks(library, uids)?;
    let mut items = Vec::new();
    let mut owners: HashMap<String, String> = HashMap::new();
    let mut failures = Vec::new();
    for (n, track) in tracks.iter().enumerate() {
        match local_file(track) {
            Some(path) => {
                let item_id = format!("i{n}");
                owners.insert(item_id.clone(), track.uid.clone());
                items.push(BatchItem { item_id, input: path });
            }
            None => failures.push(json!({"track": track.uid, "code": "source_unavailable", "message": "no local file; tracks of other sources are split in the app"})),
        }
    }
    let unsplittable = failures.len();
    let model_id = model_id.unwrap_or(DEFAULT_MODEL).to_owned();
    if items.is_empty() {
        return Ok(json!({"model_id": model_id, "total": tracks.len(), "split": 0, "cached": 0, "failed": unsplittable, "failures": failures, "analysis": null}));
    }
    let splitter = backend.splitter()?;
    let batch_id = job.id().to_owned();
    let request = BatchRequest { schema_version: 1, batch_id: batch_id.clone(), model_id: model_id.clone(), hop_percent: None, items };
    let settled = Arc::new(Mutex::new(Settled::default()));
    let analysis = analyze.then(|| Arc::new(AnalysisQueue::start(backend.analyzer().clone(), AnalysisQueue::default_workers())));
    let analysis_events = analysis.as_ref().map(|queue| queue.events());
    let submitted: Arc<Mutex<HashSet<String>>> = Arc::default();
    let on_decoded: Option<OnDecoded> = analysis.as_ref().map(|queue| {
        let (queue, submitted) = (queue.clone(), submitted.clone());
        Box::new(move |item_id: &str, track: Arc<DecodedTrack>| {
            let job = AnalysisJob { job_id: item_id.to_owned(), input: AnalysisInput::Decoded(track), priority: AnalysisPriority::Batch, options: AnalysisOptions::default(), on_decoded: None };
            if queue.submit(job).is_ok() {
                submitted.lock().unwrap_or_else(|p| p.into_inner()).insert(item_id.to_owned());
            }
        }) as OnDecoded
    });
    let jobs_settled = settled.clone();
    let emit_job = Box::new(move |event: StemEvent| {
        let Some((_, item)) = event.job_id.rsplit_once(':') else { return };
        let mut settled = jobs_settled.lock().unwrap_or_else(|p| p.into_inner());
        match &event.kind {
            EventKind::Done { track_hash, .. } => {
                settled.hashes.insert(item.to_owned(), track_hash.clone());
            }
            EventKind::Failed { error_code, message } => settled.failures.push((item.to_owned(), error_code.to_string(), message.clone())),
            _ => {}
        }
    });
    let (batch_tx, batch_rx) = mpsc::channel::<BatchEvent>();
    let emit_batch = Box::new(move |event: BatchEvent| {
        let _ = batch_tx.send(event);
    });
    splitter.queue.submit_batch(&request, on_decoded, emit_batch, emit_job).map_err(|e| match e {
        BatchError::Split(e) => split_error(&e),
        BatchError::Invalid(why) => BackendError::owner(Domain::Stems, "invalid_input", why),
    })?;
    let terminal = loop {
        match batch_rx.recv_timeout(TICK) {
            Ok(event) if event.is_terminal() => break event,
            Ok(BatchEvent { kind: BatchEventKind::Progress { counts, .. }, .. }) => job.progress((counts.split + counts.cached + counts.failed) as u64, Some(counts.total as u64)),
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if job.is_cancelled() {
                    splitter.queue.cancel(&batch_id);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(BackendError::Internal("the split queue ended without a terminal batch event".into())),
        }
    };
    let settled = std::mem::take(&mut *settled.lock().unwrap_or_else(|p| p.into_inner()));
    for (item, hash) in &settled.hashes {
        if let Some(uid) = owners.get(item) {
            library
                .tracks_set_content_hash(&SetContentHash { uid: uid.clone(), content_hash: hash.clone() })
                .and_then(|_| library.tracks_set_stems(&SetStems { content_hash: hash.clone(), has_stems: true }))
                .map_err(|e| library_error(&e))?;
        }
    }
    for (item, code, message) in &settled.failures {
        failures.push(json!({"track": owners.get(item), "code": code, "message": message}));
    }
    let counts = match terminal.kind {
        BatchEventKind::Done { counts } => counts,
        BatchEventKind::Cancelled { .. } => return Err(BackendError::Cancelled),
        BatchEventKind::Failed { error_code, message, .. } => return Err(BackendError::owner(Domain::Stems, error_code.to_string(), message)),
        _ => return Err(BackendError::Internal("a batch ended without a terminal event".into())),
    };
    let analysed = match (analysis, analysis_events) {
        (Some(queue), Some(events)) => {
            let mut pending: HashMap<String, String> = HashMap::new();
            let already = std::mem::take(&mut *submitted.lock().unwrap_or_else(|p| p.into_inner()));
            for (item, hash) in &settled.hashes {
                let Some(uid) = owners.get(item) else { continue };
                if !already.contains(item) {
                    // A cached split decodes nothing, so its track is analysed from the file.
                    let path = tracks.iter().find(|t| &t.uid == uid).and_then(local_file).unwrap_or_default();
                    let input = AnalysisInput::Path { path: path.into(), track_hash: Some(hash.clone()) };
                    queue.submit(AnalysisJob { job_id: item.clone(), input, priority: AnalysisPriority::Batch, options: AnalysisOptions::default(), on_decoded: None }).map_err(|e| analysis_error(&e))?;
                }
                pending.insert(item.clone(), uid.clone());
            }
            let report = await_analysis(backend, &queue, &events, pending, job)?;
            queue.shutdown();
            Some(report)
        }
        _ => None,
    };
    Ok(json!({
        "model_id": model_id, "total": tracks.len(), "split": counts.split, "cached": counts.cached, "failed": unsplittable + counts.failed,
        "failures": failures, "analysis": analysed,
    }))
}

/// The audio file a library track is read from in this process: a local file of its available location.
pub(super) fn local_file(track: &mint_studio_library::Track) -> Option<String> {
    let place = location(track)?;
    let path = place.file.as_ref().map(|f| f.path.clone()).or_else(|| (place.plugin_id == mint_studio_library::FILE_PLUGIN).then(|| place.track_id.clone()))?;
    Path::new(&path).is_file().then_some(path)
}
