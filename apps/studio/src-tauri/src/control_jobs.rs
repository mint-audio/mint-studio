//! Job commands (`docs/control.md`, Jobs): each runs its owner's job on the executor's job thread, reports progress to
//! the control job, cancels through the owner when asked and answers the owner's report.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

use mint_studio_analysis::{AnalysisEvent, Input as AnalysisInput, Job, Options as AnalysisOptions, Priority};
use mint_studio_automix::{compile, Arrangement, Clock, CompileOptions, Playback};
use mint_studio_control::{BackendError, BackendResult, Call, Domain, JobHandle};
use mint_studio_library::{ClubExport, Identity, JobArg, JobState, Library, LibraryError, LibraryEvent, RekordboxExport, RekordboxImport, SetStems, Track, TrackArg, UidArg};
use mint_studio_stems::provision::{InstallOptions, DEFAULT_MODEL};
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{AssetKind, BatchEventKind, BatchItem, BatchRequest, EventKind, ProvisionEvent, ProvisionEventKind, StepState};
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

    /// `library.scan` without a source: each running source that keeps an index in turn; answers `{scans}`, one
    /// `{plugin_id, library_job, counts, report}` per source.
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
                    JobState::Done => return Ok(json!({"library_job": id, "counts": counts, "report": report})),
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

    /// `analysis.run`: every track at batch priority; the result counts how each ended.
    fn analyse(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let library = self.handle()?;
        let listed = self.listed(p)?;
        let force = p["force"].as_bool().unwrap_or(false);
        let total = listed.len() as u64;
        let events = self.analysis.events();
        let (mut done, mut failed, mut cancelled) = (0u64, 0u64, 0u64);
        let mut outstanding: HashSet<String> = HashSet::new();
        for (i, track) in listed.iter().enumerate() {
            let job_id = format!("{}:{i}", job.id());
            if job.is_cancelled() {
                outstanding.iter().for_each(|id| self.analysis.cancel(id));
                return Err(BackendError::Cancelled);
            }
            let admitted = self.analysis.admit(&job_id, Priority::Batch).map_err(|e| BackendError::owner(Domain::Analysis, e.code, e.message))?;
            match self.audio(library, track) {
                Ok(path) => {
                    let known = track.content_hash.clone().filter(|_| track.identity == Identity::Content);
                    self.analysis.enqueue(admitted, path, known, force, Some(track.uid.clone()));
                    outstanding.insert(job_id);
                }
                Err(message) => {
                    self.analysis.fail(admitted, AnalysisFailure { code: "decode_failed", message });
                    failed += 1;
                }
            }
        }
        job.progress(failed, Some(total));
        while !outstanding.is_empty() {
            match events.recv_timeout(POLL) {
                Ok(event) if event.is_terminal() && outstanding.remove(event.job_id()) => {
                    match event {
                        AnalysisEvent::Done { .. } => done += 1,
                        AnalysisEvent::Failed { .. } => failed += 1,
                        _ => cancelled += 1,
                    }
                    job.progress(done + failed + cancelled, Some(total));
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    if job.is_cancelled() {
                        outstanding.iter().for_each(|id| self.analysis.cancel(id));
                        return Err(BackendError::Cancelled);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(BackendError::owner(Domain::Analysis, "queue_closed", "the analysis queue stopped")),
            }
        }
        Ok(json!({"total": total, "done": done, "failed": failed, "cancelled": cancelled}))
    }

    /// Runs one provisioning job of the setup service for a control job; answers the asset's terminal event.
    fn provision(&self, job: &JobHandle, job_id: &str, work: impl FnOnce(&mint_studio_stems::provision::Provisioner, &CancelToken, &mut dyn FnMut(ProvisionEvent)) -> Result<(), mint_studio_stems::ProvisionError>) -> BackendResult<Value> {
        let token = CancelToken::default();
        let mut terminal = None;
        let outcome = self.setup.run_job(job_id, token.clone(), &mut |event: &ProvisionEvent| {
            if job.is_cancelled() {
                token.cancel();
            }
            if matches!(event.kind, ProvisionEventKind::Done { .. } | ProvisionEventKind::Failed { .. } | ProvisionEventKind::Cancelled { .. }) {
                terminal = Some(event.clone());
            }
        }, work);
        match terminal.map(|e| e.kind) {
            Some(ProvisionEventKind::Done { asset, already_installed }) => Ok(json!({"asset": asset, "already_installed": already_installed})),
            Some(ProvisionEventKind::Cancelled { .. }) => Err(BackendError::Cancelled),
            Some(ProvisionEventKind::Failed { error_code, message, .. }) => Err(BackendError::owner(Domain::Stems, error_code.to_string(), message)),
            _ => outcome.map_err(stems_failure).and(Err(BackendError::Internal(format!("{job_id} ended without its terminal event")))),
        }
    }

    /// `stems.setup.install`: every step of the plan, in order. A step that needs the licence accepted, or is blocked,
    /// stops the install with its reason.
    fn install(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let plan = self.setup.plan(p["model_id"].as_str(), p["analysis"].as_bool().unwrap_or(false)).map_err(stems_failure)?;
        let total = plan.steps.len() as u64;
        let mut installed = Vec::new();
        for (i, step) in plan.steps.iter().enumerate() {
            match step.state {
                StepState::NeedsConsent => return Err(BackendError::owner(Domain::Stems, "license_unverified", format!("accept the licence of {} first (stems.setup.consent)", step.asset))),
                StepState::Blocked => {
                    let code = step.blocked_code.map_or_else(|| "source_missing".to_owned(), |c| c.to_string());
                    return Err(BackendError::owner(Domain::Stems, code, format!("{} cannot be installed from its source", step.asset)));
                }
                StepState::Ready => {}
            }
            job.progress(i as u64, Some(total));
            let asset = step.asset.clone();
            let id = format!("{}:{i}", job.id());
            let options = InstallOptions { accept_unverified_license: false };
            installed.push(self.provision(job, &id, |provisioner, cancel, emit| provisioner.install(&id, &asset, options, cancel, emit))?);
        }
        job.progress(total, Some(total));
        Ok(json!({"model_id": plan.model_id, "installed": installed}))
    }

    /// `stems.setup.import`: a model's weights from a file, or a runtime pack from a folder.
    fn import(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let asset: mint_studio_stems::types::Asset = input(&p["asset"])?;
        let path = PathBuf::from(p["path"].as_str().unwrap_or_default());
        let id = job.id().to_owned();
        match asset.kind {
            AssetKind::RuntimePack => self.provision(job, &id, |provisioner, cancel, emit| provisioner.import_pack(&id, &asset.id, &path, None, cancel, emit)),
            _ => self.provision(job, &id, |provisioner, cancel, emit| provisioner.import_file(&id, &asset, &path, cancel, emit)),
        }
    }

    /// `stems.split`: one stems batch over the tracks, recording each split in the library; with `analyze`, each decoded
    /// track is analysed too, decoding once.
    fn split(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let library = self.handle()?.clone();
        let listed = self.listed(p)?;
        let model_id = p["model_id"].as_str().unwrap_or(DEFAULT_MODEL).to_owned();
        let mut items = Vec::new();
        let mut unresolved = 0u64;
        for track in &listed {
            match self.audio(&library, track) {
                Ok(path) => items.push(BatchItem { item_id: track.uid.clone(), input: path.to_string_lossy().into_owned() }),
                Err(_) => unresolved += 1,
            }
        }
        if items.is_empty() {
            return Err(BackendError::owner(Domain::Stems, "decode_failed", "none of the tracks' audio could be resolved"));
        }
        let both = self.splitter.open().map_err(|e| BackendError::owner(Domain::Stems, e.code, e.message))?;
        let request = BatchRequest { schema_version: 1, batch_id: job.id().to_owned(), model_id, hop_percent: None, items };
        let on_decoded = p["analyze"].as_bool().unwrap_or(false).then(|| {
            let (analysis, batch) = (self.analysis.clone(), job.id().to_owned());
            Box::new(move |item: &str, decoded: Arc<mint_studio_stems::audio::DecodedTrack>| {
                let analysed = Job { job_id: format!("{batch}:{item}:analysis"), input: AnalysisInput::Decoded(decoded), priority: Priority::Batch, options: AnalysisOptions::default(), on_decoded: None };
                if let Err(failure) = analysis.submit(analysed, Some(item.to_owned())) {
                    eprintln!("analysis of {item} not queued: {}", failure.message);
                }
            }) as mint_studio_stems::queue::OnDecoded
        });
        let (sender, events) = channel();
        let recorded = library.clone();
        both.1
            .submit_batch(
                &request,
                on_decoded,
                Box::new(move |event| {
                    let _ = sender.send(event);
                }),
                Box::new(move |event| {
                    if let EventKind::Done { track_hash, .. } = &event.kind {
                        if let Err(e) = recorded.tracks_set_stems(&SetStems { content_hash: track_hash.clone(), has_stems: true }) {
                            eprintln!("library: stems of {track_hash} not recorded: {e}");
                        }
                    }
                }),
            )
            .map_err(|e| BackendError::owner(Domain::Stems, "invalid_input", e.to_string()))?;
        let mut asked = false;
        loop {
            match events.recv_timeout(POLL) {
                Ok(event) => match event.kind {
                    BatchEventKind::Progress { counts, .. } => job.progress((counts.split + counts.cached + counts.failed) as u64, Some(counts.total as u64)),
                    BatchEventKind::Done { counts } => return Ok(json!({"split": counts.split, "cached": counts.cached, "failed": counts.failed as u64 + unresolved, "total": listed.len()})),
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
        }
    }

    /// Renders through the live engine's offline export into a temp file beside `path`, follows it to `export.done` and
    /// renames the file onto `path`.
    fn render(&self, job: &JobHandle, path: &str, rate: u32, bit_depth: u64, frames: u64, script: Vec<Value>) -> BackendResult<Value> {
        let written = write_beside(Path::new(path), |temp| self.render_to(job, temp, rate, bit_depth, frames, script))?;
        Ok(json!({"path": path, "frames": written}))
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

    /// `export.track`: the track, or one of its edit lists, from its stems through a fresh offline deck.
    fn export_track(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let uid = p["track"].as_str().unwrap_or_default().to_owned();
        let library = self.handle()?;
        let track = crate::tracks::by_uid(library, std::slice::from_ref(&uid)).map_err(|e| BackendError::owner(Domain::Library, "io_failed", e))?.pop().ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("no track {uid}")))?;
        let hash = track.content_hash.clone().ok_or_else(|| BackendError::owner(Domain::Analysis, "not_analysed", format!("{} has not been analysed", track.meta.title)))?;
        let stems = mint_studio_analysis::stems::newest(&self.cache_dir, &hash).ok_or_else(|| BackendError::owner(Domain::Stems, "stems_missing", format!("{} has no stems; prepare it first", track.meta.title)))?;
        let analysis = self.analysis.result(&hash, true, Some(library)).map_err(|e| BackendError::owner(Domain::Analysis, e.code, e.message))?;
        let analysis = analysis.ok_or_else(|| BackendError::owner(Domain::Analysis, "not_analysed", format!("{} has not been analysed", track.meta.title)))?;
        let grid = mint_studio_analysis::beat_grid(&analysis);
        let regions = match p["edit"].as_str() {
            Some(edit) => {
                let lists = library.edits_list(&TrackArg { track: uid.clone() }).map_err(library_error)?;
                Some(lists.edit_lists.into_iter().find(|e| e.uid == edit).ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("no edit list {edit} of this track")))?.regions)
            }
            None => None,
        };
        let (rate, bit_depth) = export_format(p, stems.meta.sample_rate);
        let seconds = match (&regions, &grid) {
            (Some(regions), Some(grid)) => regions.iter().map(|r| beat_time(&grid.beats, grid.bpm, (r.source_beat + r.beats) as f64) - beat_time(&grid.beats, grid.bpm, r.source_beat as f64)).sum(),
            (Some(_), None) => return Err(invalid("an edit list needs the track's beat grid")),
            (None, _) => analysis.duration_seconds,
        };
        let frames = (seconds * f64::from(rate)).ceil() as u64;
        let location = crate::tracks::location(&track).ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("track {uid} has no available location")))?;
        let mut load = json!({"v": 1, "seq": 0, "client": "ui", "at": {"frame": 0}, "cmd": "deck.load", "deck": 1, "track": {"plugin_id": location.plugin_id, "track_id": location.track_id}, "stems": {"track_hash": hash, "model_id": stems.model_id}, "prepare": true});
        if let Some(grid) = &grid {
            load["beat_grid"] = json_of(grid)?;
        }
        let mut script = vec![load];
        if let Some(regions) = regions {
            script.push(json!({"v": 1, "seq": 1, "client": "ui", "at": {"frame": 0}, "cmd": "deck.edit.set", "deck": 1, "regions": regions}));
        }
        script.push(json!({"v": 1, "seq": 2, "client": "ui", "at": {"frame": 0}, "cmd": "deck.play", "deck": 1}));
        self.render(job, p["path"].as_str().unwrap_or_default(), rate, bit_depth, frames, script)
    }

    /// `export.set`: the saved set compiled for export and rendered offline.
    fn export_set(&self, p: &Value, job: &JobHandle) -> BackendResult<Value> {
        let uid = p["uid"].as_str().unwrap_or_default().to_owned();
        let set = self.handle()?.sets_get(&UidArg { uid }).map_err(library_error)?;
        let arrangement: Arrangement = serde_json::from_value(set.arrangement).map_err(|e| BackendError::owner(Domain::Automix, "invalid_arrangement", e.to_string()))?;
        let tracks = self.suggester.arrangement_tracks(&arrangement).map_err(super::automix_error)?;
        let (rate, bit_depth) = export_format(p, 48_000);
        let commands = compile(&arrangement, &tracks, &CompileOptions::new(rate, Playback::Export)).map_err(|e| super::automix_error(e.into()))?;
        let script: Vec<Value> = commands.iter().enumerate().map(|(i, c)| json_of(c.wire(i as u64))).collect::<BackendResult<_>>()?;
        let frames = Clock::new(&arrangement.tempo, rate).frame(arrangement.total_beats);
        self.render(job, p["path"].as_str().unwrap_or_default(), rate, bit_depth, frames, script)
    }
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
