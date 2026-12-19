//! Job commands (`docs/control.md`, Jobs): each runs its owner's job on the executor's job thread, reports progress to
//! the control job, cancels through the owner when asked and answers the owner's report.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mint_studio_analysis::{AnalysisEvent, Input as AnalysisInput, Job, Options as AnalysisOptions, Priority};
use mint_studio_automix::{compile, Arrangement, Clock, CompileOptions, Playback};
use mint_studio_control::{library_job_counts, BackendError, BackendResult, Call, Domain, JobHandle};
use mint_studio_library::{ClubExport, Identity, JobArg, JobState, Library, LibraryError, LibraryEvent, RekordboxExport, RekordboxImport, SetStems, Track, TrackArg, UidArg};
use mint_studio_stems::provision::{InstallOptions, DEFAULT_MODEL};
use mint_studio_stems::queue::BatchError;
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{AssetKind, BatchEventKind, BatchItem, BatchRequest, EventKind, ModelState, PackState, ProvisionEvent, ProvisionEventKind, StepState};
use serde_json::{json, Value};

use super::{input, invalid, json_of, library_error, ShellBackend};
use crate::analysis_service::AnalysisFailure;
use crate::setup::SetupFailure;

const POLL: Duration = Duration::from_millis(200);

fn stems_failure(failure: SetupFailure) -> BackendError {
    if failure.code == "cancelled" {
        BackendError::Cancelled
    } else {
        BackendError::owner(Domain::Stems, failure.code, failure.message)
    }
}

fn engine_failure(failure: crate::live::EngineFailure) -> BackendError {
    match failure.code.as_str() {
        "cancelled" => BackendError::Cancelled,
        "timeout" => BackendError::Timeout(failure.message),
        _ => BackendError::owner(Domain::Engine, failure.code, failure.message),
    }
}

/// Runs `work` with a cancel token that follows the control job's cancel.
fn with_cancel<T>(job: &JobHandle, work: impl FnOnce(&CancelToken) -> T) -> T {
    let token = CancelToken::default();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::SeqCst) {
                if job.is_cancelled() {
                    token.cancel();
                    return;
                }
                std::thread::sleep(POLL);
            }
        });
        let out = work(&token);
        done.store(true, Ordering::SeqCst);
        out
    })
}

impl ShellBackend {
    pub(super) fn run_job(&self, call: &Call, job: &JobHandle) -> BackendResult<Value> {
        let p = call.params;
        match call.spec.id.as_str() {
            "library.scan" => {
                let full = p["full"].as_bool().unwrap_or(false);
                match p["plugin_id"].as_str() {
                    Some(plugin_id) => self.library_job(job, || tauri::async_runtime::block_on(self.library.scan_start(plugin_id, full))),
                    None => self.scan_every_index(full, job),
                }
            }
            "library.import_rekordbox" => {
                let request: RekordboxImport = input(p)?;
                self.library_job(job, || self.handle().map_err(unowned)?.rekordbox_import(&request))
            }
            "library.export_rekordbox" => {
                let request: RekordboxExport = input(p)?;
                self.library_job(job, || self.handle().map_err(unowned)?.rekordbox_export(&request))
            }
            "export.club" => {
                let request: ClubExport = input(p)?;
                self.library_job(job, || self.handle().map_err(unowned)?.club_export(&request))
            }
            "analysis.run" => self.analyse(p, job),
            "stems.setup.install" => self.install(p, job),
            "stems.setup.import" => self.import(p, job),
            "stems.benchmark" => {
                let model_id = p["model_id"].as_str().unwrap_or(DEFAULT_MODEL).to_owned();
                json_of(with_cancel(job, |token| self.setup.first_run(&model_id, token)).map_err(stems_failure)?)
            }
            "stems.split" => self.split(p, job),
            "export.track" => self.export_track(p, job),
            "export.set" => self.export_set(p, job),
            other => Err(BackendError::Internal(format!("{other} is a job the app does not run"))),
        }
    }

    /// `library.scan` without a source: each running source that keeps an index in turn; answers `{scans}`, one library
    /// job result with its `plugin_id` per source.
    fn scan_every_index(&self, full: bool, job: &JobHandle) -> BackendResult<Value> {
        let sources = self.library.index_sources();
        if sources.is_empty() {
            return Err(BackendError::owner(Domain::Library, "source_unavailable", "no running source keeps an index"));
        }
        let mut scans = Vec::with_capacity(sources.len());
        for plugin_id in sources {
            if job.is_cancelled() {
                return Err(BackendError::Cancelled);
            }
            let mut scanned = self.library_job(job, || tauri::async_runtime::block_on(self.library.scan_start(&plugin_id, full)))?;
            scanned["plugin_id"] = json!(plugin_id);
            scans.push(scanned);
        }
        Ok(json!({"scans": scans}))
    }

    /// Starts a library job and follows its `library.job` events to the end.
    fn library_job(&self, job: &JobHandle, start: impl FnOnce() -> Result<JobArg, LibraryError>) -> BackendResult<Value> {
        let library = self.handle()?;
        let (sender, events) = channel();
        let _subscription = library.subscribe(move |event| {
            if matches!(event, LibraryEvent::Job { .. }) {
                let _ = sender.send(event.clone());
            }
        });
        let started = start().map_err(library_error)?;
        let mut asked = false;
        loop {
            match events.recv_timeout(POLL) {
                Ok(LibraryEvent::Job { job: id, state, done, total, counts, report, error, .. }) if id == started.job => match state {
                    JobState::Running => job.progress(done, total),
                    JobState::Done => {
                        let counts = library_job_counts(json_of(counts)?, report.as_deref());
                        return Ok(json!({"job": id, "report": report, "counts": counts, "done": done, "total": total}));
                    }
                    JobState::Cancelled => return Err(BackendError::Cancelled),
                    JobState::Failed => {
                        let error = error.map_or_else(|| LibraryError::new(mint_studio_library::ErrorCode::IoFailed, "the job failed"), |e| LibraryError::new(e.code, e.message));
                        return Err(library_error(error));
                    }
                },
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    if job.is_cancelled() && !asked {
                        asked = true;
                        library.job_cancel(&started).map_err(library_error)?;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(BackendError::Internal("the library stopped reporting the job".into())),
            }
        }
    }

    /// The tracks a job names: `tracks`, a `crate`'s, or `all`.
    fn listed(&self, p: &Value) -> BackendResult<Vec<Track>> {
        let library = self.handle()?;
        let listed = match (p["tracks"].as_array(), p["crate"].as_str()) {
            (Some(uids), _) => crate::tracks::by_uid(library, &uids.iter().filter_map(|u| u.as_str().map(str::to_owned)).collect::<Vec<_>>()),
            (None, Some(uid)) => crate::tracks::all(library, Some(uid)),
            (None, None) => crate::tracks::all(library, None),
        };
        listed.map_err(|e| BackendError::owner(Domain::Library, "io_failed", e))
    }

    /// The audio file of a library track.
    fn audio(&self, library: &Library, track: &Track) -> Result<PathBuf, String> {
        let location = crate::tracks::location(track).ok_or_else(|| format!("track {} has no available location", track.uid))?;
        tauri::async_runtime::block_on(crate::tracks::resolve(&self.plugins, Some(library), &location.plugin_id, &location.track_id))
            .map_err(|e| e["message"].as_str().unwrap_or("the audio could not be resolved").to_owned())
    }

    /// `analysis.run`: every track at batch priority; answers `{total, done, cached, failed, failures: [{track, code,
    /// message}]}` (docs/control.md, Jobs), or `cancelled` when the job is cancelled.
    fn analyse(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let library = self.handle()?;
        let listed = self.listed(p)?;
        let force = p["force"].as_bool().unwrap_or(false);
        let total = listed.len() as u64;
        let events = self.analysis.events();
        let mut failures = Vec::new();
        let mut outstanding: HashMap<String, String> = HashMap::new();
        for (i, track) in listed.iter().enumerate() {
            let job_id = format!("{}:{i}", job.id());
            if job.is_cancelled() {
                outstanding.keys().for_each(|id| self.analysis.cancel(id));
                return Err(BackendError::Cancelled);
            }
            let admitted = self.analysis.admit(&job_id, Priority::Batch).map_err(|e| BackendError::owner(Domain::Analysis, e.code, e.message))?;
            match self.audio(library, track) {
                Ok(path) => {
                    let known = track.content_hash.clone().filter(|_| track.identity == Identity::Content);
                    self.analysis.enqueue(admitted, path, known, force, Some(track.uid.clone()));
                    outstanding.insert(job_id, track.uid.clone());
                }
                Err(message) => {
                    failures.push(json!({"track": track.uid, "code": "decode_failed", "message": message}));
                    self.analysis.fail(admitted, AnalysisFailure { code: "decode_failed", message });
                }
            }
        }
        job.progress(failures.len() as u64, Some(total));
        let unresolved = failures.len() as u64;
        let (done, cached) = self.await_analysis(&events, outstanding, &mut failures, job, unresolved, total)?;
        Ok(json!({"total": total, "done": done, "cached": cached, "failed": failures.len(), "failures": failures}))
    }

    /// Waits for the terminal event of every outstanding analysis job (job id to track uid) on `events`; answers how many
    /// finished and how many of those came from the cache, adding each failure to `failures`. Progress counts from
    /// `settled` of `total`. Cancelling the control job cancels the outstanding jobs and answers `cancelled`.
    fn await_analysis(&self, events: &Receiver<AnalysisEvent>, mut outstanding: HashMap<String, String>, failures: &mut Vec<Value>, job: &JobHandle, settled: u64, total: u64) -> BackendResult<(u64, u64)> {
        let (mut done, mut cached, mut cancelled) = (0u64, 0u64, false);
        let mut ended = settled;
        while !outstanding.is_empty() {
            match events.recv_timeout(POLL) {
                Ok(event) if event.is_terminal() => {
                    let Some(uid) = outstanding.remove(event.job_id()) else { continue };
                    match event {
                        AnalysisEvent::Done { cached: hit, .. } => {
                            done += 1;
                            cached += u64::from(hit);
                        }
                        AnalysisEvent::Failed { error_code, message, .. } => failures.push(json!({"track": uid, "code": error_code.as_str(), "message": message})),
                        _ => cancelled = true,
                    }
                    ended += 1;
                    job.progress(ended, Some(total));
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    if job.is_cancelled() && !cancelled {
                        cancelled = true;
                        outstanding.keys().for_each(|id| self.analysis.cancel(id));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(BackendError::owner(Domain::Analysis, "queue_closed", "the analysis queue stopped")),
            }
        }
        if cancelled {
            return Err(BackendError::Cancelled);
        }
        Ok((done, cached))
    }

    /// Runs one provisioning job of the setup service for a control job; answers its terminal `provision.done` event.
    fn provision(&self, job: &JobHandle, job_id: &str, work: impl FnOnce(&mint_studio_stems::provision::Provisioner, &CancelToken, &mut dyn FnMut(ProvisionEvent)) -> Result<(), mint_studio_stems::ProvisionError>) -> BackendResult<Value> {
        let token = CancelToken::default();
        let mut terminal = None;
        let outcome = self.setup.run_job(job_id, token.clone(), &mut |event: &ProvisionEvent| {
            if job.is_cancelled() {
                token.cancel();
            }
            if let ProvisionEventKind::Progress { done_bytes, total_bytes, .. } = &event.kind {
                job.progress(*done_bytes, Some(*total_bytes));
            }
            if matches!(event.kind, ProvisionEventKind::Done { .. } | ProvisionEventKind::Failed { .. } | ProvisionEventKind::Cancelled { .. }) {
                terminal = Some(event.clone());
            }
        }, work);
        match terminal {
            Some(event @ ProvisionEvent { kind: ProvisionEventKind::Done { .. }, .. }) => json_of(event),
            Some(ProvisionEvent { kind: ProvisionEventKind::Cancelled { .. }, .. }) => Err(BackendError::Cancelled),
            Some(ProvisionEvent { kind: ProvisionEventKind::Failed { error_code, message, .. }, .. }) => Err(BackendError::owner(Domain::Stems, error_code.to_string(), message)),
            _ => outcome.map_err(stems_failure).and(Err(BackendError::Internal(format!("{job_id} ended without its terminal event")))),
        }
    }

    /// `stems.setup.install`: every step of the plan, in order, then the model's first-run benchmark. A step that needs
    /// the licence accepted, or is blocked, stops the install with its reason. Answers `{model_id, installed: [{asset,
    /// event}], first_run}`, as headless does.
    fn install(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let plan = self.setup.plan(p["model_id"].as_str(), p["analysis"].as_bool().unwrap_or(false)).map_err(stems_failure)?;
        let mut installed = Vec::new();
        for (i, step) in plan.steps.iter().enumerate() {
            match step.state {
                StepState::NeedsConsent => return Err(BackendError::owner(Domain::Stems, "license_unverified", format!("accept the licence of {} first (stems.setup.consent)", step.asset))),
                StepState::Blocked => {
                    let code = step.blocked_code.map_or_else(|| "source_missing".to_owned(), |c| c.to_string());
                    let reason = step.blocked_reason.clone().unwrap_or_else(|| format!("{} cannot be installed from its source", step.asset));
                    return Err(BackendError::owner(Domain::Stems, code, reason));
                }
                StepState::Ready => {}
            }
            let asset = step.asset.clone();
            let id = format!("{}:{i}", job.id());
            let options = InstallOptions { accept_unverified_license: false };
            let event = self.provision(job, &id, |provisioner, cancel, emit| provisioner.install(&id, &asset, options, cancel, emit))?;
            installed.push(json!({"asset": asset, "event": event}));
        }
        let first_run = with_cancel(job, |token| self.setup.first_run(&plan.model_id, token)).map_err(stems_failure)?;
        Ok(json!({"model_id": plan.model_id, "installed": installed, "first_run": json_of(first_run)?}))
    }

    /// `stems.setup.import`: a model's weights from a file, or a runtime pack from a folder (the folder's own `pack.json`
    /// is the one confirmed, since the client named the folder). Answers `{asset, event}`, as headless does.
    fn import(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let asset: mint_studio_stems::types::Asset = input(&p["asset"])?;
        let path = PathBuf::from(p["path"].as_str().unwrap_or_default());
        let id = job.id().to_owned();
        let event = match asset.kind {
            AssetKind::RuntimePack => self.provision(job, &id, |provisioner, cancel, emit| {
                let (_, sha256) = provisioner.read_pack(&asset.id, &path)?;
                provisioner.import_pack(&id, &asset.id, &path, Some(&sha256), cancel, emit)
            }),
            _ => self.provision(job, &id, |provisioner, cancel, emit| provisioner.import_file(&id, &asset, &path, cancel, emit)),
        }?;
        Ok(json!({"asset": asset, "event": event}))
    }

    /// `stems.split`: one stems batch over the tracks, recording each split in the library; with `analyze`, each decoded
    /// track is analysed too, decoding once (a cached split decodes nothing, so its track is analysed from its file).
    /// Answers the batch summary as headless does: `{model_id, total, split, cached, failed, failures: [{track, code,
    /// message}], analysis}`, `analysis` the `analysis.run` result of the split tracks, or null without `analyze`.
    fn split(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let library = self.handle()?.clone();
        let listed = self.listed(p)?;
        let model_id = p["model_id"].as_str().unwrap_or(DEFAULT_MODEL).to_owned();
        let mut items = Vec::new();
        let mut failures = Vec::new();
        for track in &listed {
            match self.audio(&library, track) {
                Ok(path) => items.push(BatchItem { item_id: track.uid.clone(), input: path.to_string_lossy().into_owned() }),
                Err(message) => failures.push(json!({"track": track.uid, "code": "decode_failed", "message": message})),
            }
        }
        let unresolved = failures.len();
        if items.is_empty() {
            return Ok(json!({"model_id": model_id, "total": listed.len(), "split": 0, "cached": 0, "failed": unresolved, "failures": failures, "analysis": null}));
        }
        let both = self.splitter.open().map_err(|e| BackendError::owner(Domain::Stems, e.code, e.message))?;
        let request = BatchRequest { schema_version: 1, batch_id: job.id().to_owned(), model_id: model_id.clone(), hop_percent: None, items: items.clone() };
        let analyze = p["analyze"].as_bool().unwrap_or(false);
        let analysis_events = analyze.then(|| self.analysis.events());
        let analysing: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let on_decoded = analyze.then(|| {
            let (analysis, batch, analysing) = (self.analysis.clone(), job.id().to_owned(), analysing.clone());
            Box::new(move |item: &str, decoded: Arc<mint_studio_stems::audio::DecodedTrack>| {
                let job_id = format!("{batch}:{item}:analysis");
                let analysed = Job { job_id: job_id.clone(), input: AnalysisInput::Decoded(decoded), priority: Priority::Batch, options: AnalysisOptions::default(), on_decoded: None };
                match analysis.submit(analysed, Some(item.to_owned())) {
                    Ok(()) => drop(analysing.lock().unwrap_or_else(|p| p.into_inner()).insert(job_id, item.to_owned())),
                    Err(failure) => eprintln!("analysis of {item} not queued: {}", failure.message),
                }
            }) as mint_studio_stems::queue::OnDecoded
        });
        let (sender, events) = channel();
        let (recorded, split_failures) = (library.clone(), Arc::new(Mutex::new(Vec::new())));
        let failed_items = split_failures.clone();
        both.1
            .submit_batch(
                &request,
                on_decoded,
                Box::new(move |event| {
                    let _ = sender.send(event);
                }),
                Box::new(move |event| match &event.kind {
                    EventKind::Done { track_hash, .. } => {
                        if let Err(e) = recorded.tracks_set_stems(&SetStems { content_hash: track_hash.clone(), has_stems: true }) {
                            eprintln!("library: stems of {track_hash} not recorded: {e}");
                        }
                    }
                    EventKind::Failed { error_code, message } => {
                        let item = event.job_id.rsplit_once(':').map_or(event.job_id.as_str(), |(_, item)| item);
                        failed_items.lock().unwrap_or_else(|p| p.into_inner()).push(json!({"track": item, "code": error_code.to_string(), "message": message}));
                    }
                    _ => {}
                }),
            )
            .map_err(|e| match e {
                BatchError::Split(e) => BackendError::owner(Domain::Stems, e.code.to_string(), e.message),
                BatchError::Invalid(why) => BackendError::owner(Domain::Stems, "invalid_input", why),
            })?;
        let mut asked = false;
        let counts = loop {
            match events.recv_timeout(POLL) {
                Ok(event) => match event.kind {
                    BatchEventKind::Progress { counts, .. } => job.progress((counts.split + counts.cached + counts.failed) as u64, Some(counts.total as u64)),
                    BatchEventKind::Done { counts } => break counts,
                    BatchEventKind::Failed { error_code, message, .. } => return Err(BackendError::owner(Domain::Stems, error_code.to_string(), message)),
                    BatchEventKind::Cancelled { .. } => return Err(BackendError::Cancelled),
                    BatchEventKind::Started { .. } => {}
                },
                Err(RecvTimeoutError::Timeout) => {
                    if job.is_cancelled() && !asked {
                        asked = true;
                        both.1.cancel(job.id());
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(BackendError::Internal("the stems queue stopped reporting the batch".into())),
            }
        };
        let split_failures = std::mem::take(&mut *split_failures.lock().unwrap_or_else(|p| p.into_inner()));
        let analysis = match analysis_events {
            Some(events) => {
                let mut pending = std::mem::take(&mut *analysing.lock().unwrap_or_else(|p| p.into_inner()));
                let failed: Vec<&str> = split_failures.iter().filter_map(|f| f["track"].as_str()).collect();
                let decoded: Vec<String> = pending.values().cloned().collect();
                for item in items.iter().filter(|i| !failed.contains(&i.item_id.as_str()) && !decoded.contains(&i.item_id)) {
                    let job_id = format!("{}:{}:analysis", job.id(), item.item_id);
                    let analysed = Job { job_id: job_id.clone(), input: AnalysisInput::Path { path: PathBuf::from(&item.input), track_hash: None }, priority: Priority::Batch, options: AnalysisOptions::default(), on_decoded: None };
                    self.analysis.submit(analysed, Some(item.item_id.clone())).map_err(|e| BackendError::owner(Domain::Analysis, e.code, e.message))?;
                    pending.insert(job_id, item.item_id.clone());
                }
                let total = pending.len() as u64;
                let mut analysis_failures = Vec::new();
                let (done, cached) = self.await_analysis(&events, pending, &mut analysis_failures, job, 0, total)?;
                json!({"total": total, "done": done, "cached": cached, "failed": analysis_failures.len(), "failures": analysis_failures})
            }
            None => Value::Null,
        };
        failures.extend(split_failures);
        Ok(json!({
            "model_id": model_id, "total": listed.len(), "split": counts.split, "cached": counts.cached, "failed": unresolved + counts.failed as usize,
            "failures": failures, "analysis": analysis,
        }))
    }

    /// Renders through the live engine's offline export into a temp file beside `path`, follows it to `export.done` and
    /// renames the file onto `path`. Answers `{path, frames, sample_rate, bit_depth, seconds}` (docs/control.md, Jobs).
    fn render(&self, job: &JobHandle, path: &str, rate: u32, bit_depth: u64, frames: u64, script: Vec<Value>) -> BackendResult<Value> {
        let written = write_beside(Path::new(path), |temp| self.render_to(job, temp, rate, bit_depth, frames, script))?;
        let seconds = written.as_u64().map_or(0.0, |frames| frames as f64 / f64::from(rate));
        Ok(json!({"path": path, "frames": written, "sample_rate": rate, "bit_depth": bit_depth, "seconds": seconds}))
    }

    /// Whether a split can run here: the default stem model and an ONNX Runtime pack are both installed (docs/control.md,
    /// Offline render), as headless decides it.
    fn can_split(&self) -> BackendResult<bool> {
        let status = self.setup.status().map_err(stems_failure)?;
        let model = status.models.iter().any(|m| m.model_id == DEFAULT_MODEL && matches!(m.state, ModelState::Installed | ModelState::Unchecked));
        let runtime = status.runtime_packs.iter().any(|p| matches!(p.state, PackState::Installed | PackState::Unmanaged));
        Ok(model && runtime)
    }

    /// Runs `export.start` writing `path`; answers the frames `export.done` reports.
    fn render_to(&self, job: &JobHandle, path: &Path, rate: u32, bit_depth: u64, frames: u64, script: Vec<Value>) -> BackendResult<Value> {
        let command = json!({
            "cmd": "export.start", "export_id": job.id(), "path": path.to_string_lossy(), "format": "wav", "sample_rate": rate, "bit_depth": bit_depth,
            "duration_frames": frames, "script": script,
        });
        const STEPS: u64 = 1000;
        let (sender, fractions) = channel::<f64>();
        let progress = Box::new(move |fraction: f64| {
            let _ = sender.send(fraction);
        });
        // The engine reports progress on its own thread; the job reports it here until the export's waiter is gone.
        let done = std::thread::scope(|scope| {
            let running = scope.spawn(|| self.live.export(command, progress, &|| job.is_cancelled()));
            for fraction in fractions.iter() {
                job.progress((fraction.clamp(0.0, 1.0) * STEPS as f64) as u64, Some(STEPS));
            }
            running.join().unwrap_or_else(|_| Err(crate::live::EngineFailure { code: "internal".into(), message: "the export wait panicked".into() }))
        })
        .map_err(engine_failure)?;
        Ok(done["frames"].clone())
    }

    /// The stems a render of a track without any splits first (docs/control.md, Offline render: missing stems are split
    /// as part of the job); a split that leaves none answers its failure.
    fn split_for_render(&self, uid: &str, hash: &str, job: &JobHandle) -> BackendResult<mint_studio_analysis::stems::Entry> {
        let summary = self.split(&json!({"tracks": [uid]}), job)?;
        if let Some(entry) = mint_studio_analysis::stems::newest(&self.cache_dir, hash) {
            return Ok(entry);
        }
        let failure = &summary["failures"][0];
        let code = failure["code"].as_str().unwrap_or("cache_io_failed").to_owned();
        let message = failure["message"].as_str().map_or_else(|| format!("track {uid} has no finished stems after the split"), str::to_owned);
        Err(BackendError::owner(Domain::Stems, code, message))
    }

    /// `export.track`: the track, or one of its edit lists, through a fresh offline deck: from its stems (split first when
    /// missing), or from its decoded full mix when it has none and no stem model or runtime is installed to make them.
    /// Adds `stems` to the render result, false for the full mix.
    fn export_track(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let uid = p["track"].as_str().unwrap_or_default().to_owned();
        let library = self.handle()?;
        let track = crate::tracks::by_uid(library, std::slice::from_ref(&uid)).map_err(|e| BackendError::owner(Domain::Library, "io_failed", e))?.pop().ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("no track {uid}")))?;
        let hash = track.content_hash.clone().ok_or_else(|| BackendError::owner(Domain::Analysis, "not_analysed", format!("{} has not been analysed", track.meta.title)))?;
        let stems = match mint_studio_analysis::stems::newest(&self.cache_dir, &hash) {
            Some(stems) => Some(stems),
            None if self.can_split()? => Some(self.split_for_render(&uid, &hash, job)?),
            None => None,
        };
        let analysis = self.analysis.result(&hash, true, Some(library)).map_err(|e| BackendError::owner(Domain::Analysis, e.code, e.message))?;
        let analysis = analysis.ok_or_else(|| match stems {
            Some(_) => BackendError::owner(Domain::Analysis, "not_analysed", format!("{} has not been analysed", track.meta.title)),
            None => BackendError::owner(Domain::Analysis, "invalid_input", format!("{} has no stems, none can be made here, and it has not been analysed; analyse it first to render its full mix", track.meta.title)),
        })?;
        let grid = mint_studio_analysis::beat_grid(&analysis);
        let regions = match p["edit"].as_str() {
            Some(edit) => {
                let lists = library.edits_list(&TrackArg { track: uid.clone() }).map_err(library_error)?;
                Some(lists.edit_lists.into_iter().find(|e| e.uid == edit).ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("no edit list {edit} of this track")))?.regions)
            }
            None => None,
        };
        let (rate, bit_depth) = export_format(p, stems.as_ref().map_or(analysis.decode_sample_rate, |s| s.meta.sample_rate));
        let seconds = match (&regions, &grid) {
            (Some(regions), Some(grid)) => timeline_seconds(&grid.beats, grid.bpm, regions),
            (Some(_), None) => return Err(invalid("an edit list needs the track's beat grid")),
            (None, _) => analysis.duration_seconds,
        };
        let frames = (seconds * f64::from(rate)).ceil() as u64;
        let location = crate::tracks::location(&track).ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("track {uid} has no available location")))?;
        let material = match &stems {
            Some(stems) => Material::Stems(stems.model_id.clone()),
            None => Material::Mix(self.audio(library, &track).map_err(|message| BackendError::owner(Domain::Library, "source_unavailable", message))?),
        };
        let grid = grid.as_ref().map(json_of).transpose()?;
        let script = track_script(json!({"plugin_id": location.plugin_id, "track_id": location.track_id}), &hash, &material, grid, regions.as_deref());
        let mut rendered = self.render(job, p["path"].as_str().unwrap_or_default(), rate, bit_depth, frames, script)?;
        rendered["stems"] = json!(stems.is_some());
        Ok(rendered)
    }

    /// `export.set`: the saved set compiled for export and rendered offline.
    fn export_set(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let uid = p["uid"].as_str().unwrap_or_default().to_owned();
        let set = self.handle()?.sets_get(&UidArg { uid }).map_err(library_error)?;
        let arrangement: Arrangement = serde_json::from_value(set.arrangement).map_err(|e| BackendError::owner(Domain::Automix, "invalid_arrangement", e.to_string()))?;
        let tracks = self.suggester.arrangement_tracks(&arrangement).map_err(super::automix_error)?;
        let (rate, bit_depth) = export_format(p, 48_000);
        let options = CompileOptions { mix_files: self.suggester.mix_files(&arrangement).map_err(super::automix_error)?, ..CompileOptions::new(rate, Playback::Export) };
        let commands = compile(&arrangement, &tracks, &options).map_err(|e| super::automix_error(e.into()))?;
        let script: Vec<Value> = commands.iter().enumerate().map(|(i, c)| json_of(c.wire(i as u64))).collect::<BackendResult<_>>()?;
        let frames = Clock::new(&arrangement.tempo, rate).frame(arrangement.total_beats);
        self.render(job, p["path"].as_str().unwrap_or_default(), rate, bit_depth, frames, script)
    }
}

/// What a one-track render plays: the track's stems of a model, or the full mix of its decoded file (a mix-only deck).
pub(crate) enum Material {
    Stems(String),
    Mix(PathBuf),
}

/// The `export.start` script that plays one track from frame 0 on deck 1: its load (with `grid` when known), its edit list's regions
/// when given, and play. Shared by `export.track` and the club export's edit renders.
pub(crate) fn track_script(track: Value, hash: &str, material: &Material, grid: Option<Value>, regions: Option<&[mint_studio_library::Region]>) -> Vec<Value> {
    let mut load = json!({"v": 1, "seq": 0, "client": "ui", "at": {"frame": 0}, "cmd": "deck.load", "deck": 1, "track": track, "prepare": true});
    match material {
        Material::Stems(model_id) => load["stems"] = json!({"track_hash": hash, "model_id": model_id}),
        Material::Mix(file) => load["mix"] = json!({"path": file.to_string_lossy(), "track_hash": hash}),
    }
    if let Some(grid) = grid {
        load["beat_grid"] = grid;
    }
    let mut script = vec![load];
    if let Some(regions) = regions {
        script.push(json!({"v": 1, "seq": 1, "client": "ui", "at": {"frame": 0}, "cmd": "deck.edit.set", "deck": 1, "regions": regions}));
    }
    script.push(json!({"v": 1, "seq": 2, "client": "ui", "at": {"frame": 0}, "cmd": "deck.play", "deck": 1}));
    script
}

/// The seconds an edit list's timeline lasts on a grid of `beats` at `bpm`.
pub(crate) fn timeline_seconds(beats: &[f64], bpm: f64, regions: &[mint_studio_library::Region]) -> f64 {
    regions.iter().map(|r| beat_time(beats, bpm, (r.source_beat + r.beats) as f64) - beat_time(beats, bpm, r.source_beat as f64)).sum()
}

/// The render format of `export.track` and `export.set` (docs/control.md, Offline render): the asked rate, else `own` (the track's
/// stems rate, 48 kHz for a set) when it is 44.1 or 48 kHz, else 48 kHz; the asked bit depth, else 24. Never the live output's rate.
fn export_format(p: &Value, own: u32) -> (u32, u64) {
    let rate = p["sample_rate"].as_u64().map_or(if own == 44_100 || own == 48_000 { own } else { 48_000 }, |r| r as u32);
    (rate, p["bit_depth"].as_u64().unwrap_or(24))
}

/// Runs `write` on a new temp file beside `path`, then renames it onto `path`: a link already at `path` is replaced,
/// never followed, so the file written is the one the client's grants were checked against. The folder must exist;
/// the temp file is removed when `write` or the rename fails.
fn write_beside<T>(path: &Path, write: impl FnOnce(&Path) -> BackendResult<T>) -> BackendResult<T> {
    let io_error = |message: String| BackendError::owner(Domain::Engine, "io_error", message);
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io_error(format!("{} names no file", path.display())));
    };
    if !folder.is_dir() {
        return Err(io_error(format!("the folder of {} does not exist", path.display())));
    }
    let temp = folder.join(format!(".{}.{}.part", name.to_string_lossy(), ulid::Ulid::new()));
    let written = write(&temp).and_then(|value| std::fs::rename(&temp, path).map(|()| value).map_err(|e| io_error(format!("{}: {e}", path.display()))));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// The time of a (fractional) beat on a grid, extended at `bpm` past its ends.
fn beat_time(beats: &[f64], bpm: f64, beat: f64) -> f64 {
    let period = 60.0 / bpm.max(1.0);
    let (Some(first), Some(last)) = (beats.first(), beats.last()) else { return beat * period };
    if beat <= 0.0 {
        return first + beat * period;
    }
    let index = beat.floor() as usize;
    if index + 1 >= beats.len() {
        return last + (beat - (beats.len() - 1) as f64) * period;
    }
    beats[index] + (beat - index as f64) * (beats[index + 1] - beats[index])
}

/// A library error a start closure met before the job existed.
fn unowned(error: BackendError) -> LibraryError {
    match error {
        BackendError::Owner { message, .. } => LibraryError::new(mint_studio_library::ErrorCode::IoFailed, message),
        other => LibraryError::new(mint_studio_library::ErrorCode::IoFailed, other.to_error().message),
    }
}

#[cfg(test)]
mod tests {
    use super::{beat_time, export_format, write_beside, BackendError};
    use serde_json::json;

    #[test]
    fn a_render_defaults_to_24_bit_at_the_track_s_own_rate_or_48_khz() {
        assert_eq!(export_format(&json!({}), 44_100), (44_100, 24));
        assert_eq!(export_format(&json!({}), 48_000), (48_000, 24));
        assert_eq!(export_format(&json!({}), 96_000), (48_000, 24));
        assert_eq!(export_format(&json!({"sample_rate": 96_000, "bit_depth": 16}), 44_100), (96_000, 16));
    }

    #[test]
    fn a_render_lands_by_rename_and_leaves_nothing_behind_when_it_fails() {
        let root = crate::testutil::scratch_dir("control-write-beside");
        let target = root.join("mix.wav");
        std::fs::write(&target, b"old").unwrap();
        write_beside(&target, |temp| {
            assert_eq!(temp.parent(), target.parent(), "the temp file is beside the target");
            assert_ne!(temp, target.as_path());
            std::fs::write(temp, b"new").map_err(|e| BackendError::Internal(e.to_string()))
        })
        .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new", "an existing output is replaced");

        let failed = write_beside(&target, |temp| -> Result<(), BackendError> {
            std::fs::write(temp, b"partial").unwrap();
            Err(BackendError::Cancelled)
        });
        assert!(matches!(failed, Err(BackendError::Cancelled)));
        assert_eq!(std::fs::read(&target).unwrap(), b"new", "a failed render leaves the target alone");
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, [std::ffi::OsString::from("mix.wav")], "no temp file is left");

        let missing = write_beside(&root.join("nowhere/mix.wav"), |_| -> Result<(), BackendError> { unreachable!("nothing is written into a missing folder") });
        assert!(matches!(missing, Err(BackendError::Owner { code, .. }) if code == "io_error"));
    }

    #[test]
    fn beat_times_follow_the_grid_and_extend_at_its_tempo() {
        let beats = [0.5, 1.0, 1.5, 2.0];
        assert_eq!(beat_time(&beats, 120.0, 0.0), 0.5);
        assert_eq!(beat_time(&beats, 120.0, 1.5), 1.25);
        assert_eq!(beat_time(&beats, 120.0, 5.0), 3.0);
    }
}
