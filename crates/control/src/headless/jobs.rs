//! `job` commands headless: library jobs waited on through `library.job` events, analysis batches on this process's
//! queue, stem setup and splits, and offline renders. Each blocks to its terminal state, reports progress and honours
//! `app.job.cancel` through the owner's own cancel.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use mint_studio_analysis::{AnalysisEvent, AnalysisResult, Input, Job, Options, Priority, Queue};
use mint_studio_library::{AnalysisSummary, ClubExport, JobArg, JobState as LibraryJobState, Library, LibraryEvent, RekordboxExport, RekordboxImport, SetAnalysis, SetContentHash};
use serde_json::{json, Value};

use super::library::query_uids;
use super::stems::local_file;
use super::{absolute, analysis_error, facts, input, library_error, output, render, stems, HeadlessBackend};
use crate::backend::{BackendError, BackendResult, Call};
use crate::jobs::{library_job_counts, JobHandle};
use crate::protocol::Domain;

/// How often a waiting job looks at cancellation.
const TICK: Duration = Duration::from_millis(50);

pub(super) fn run(backend: &HeadlessBackend, call: &Call, job: &JobHandle) -> BackendResult<Value> {
    let p = call.params;
    let library = backend.library_handle();
    match call.spec.id.as_str() {
        "library.scan" => {
            let what = p["plugin_id"].as_str().map_or_else(|| "Index sources are source plugins".to_owned(), |id| format!("{id} is a source plugin"));
            Err(BackendError::owner(
                Domain::Library,
                "source_unavailable",
                format!("{what}, and source plugins run in the app; start Mint Studio to scan, or add files with `mint analyze <folder>`"),
            ))
        }
        "library.import_rekordbox" => {
            let mut arg: RekordboxImport = input(Domain::Library, p.clone())?;
            arg.path = absolute(&arg.path)?.to_string_lossy().into_owned();
            library_job(library, job, |l| l.rekordbox_import(&arg))
        }
        "library.export_rekordbox" => {
            let mut arg: RekordboxExport = input(Domain::Library, p.clone())?;
            arg.path = absolute(&arg.path)?.to_string_lossy().into_owned();
            library_job(library, job, |l| l.rekordbox_export(&arg))
        }
        "export.club" => {
            let mut arg: ClubExport = input(Domain::Library, p.clone())?;
            arg.target = absolute(&arg.target)?.to_string_lossy().into_owned();
            library_job(library, job, |l| l.club_export(&arg))
        }
        "analysis.run" => analyse(backend, p, job),
        "stems.setup.install" => stems::install(backend, p, job),
        "stems.setup.import" => stems::import(backend, p, job),
        "stems.benchmark" => stems::benchmark(backend, p, job),
        "stems.split" => {
            let uids = match p["tracks"].as_array() {
                Some(list) => list.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect(),
                None => query_uids(library, json!({"scope": {"crate": p["crate"]}}))?,
            };
            stems::split(backend, &uids, p["model_id"].as_str(), p["analyze"].as_bool().unwrap_or(false), job)
        }
        "export.track" => render::export_track(backend, library, p, job),
        "export.set" => render::export_set(backend, library, p, job),
        other => Err(BackendError::Internal(format!("{other} has no headless job binding"))),
    }
}

/// Starts a library job and waits for its terminal `library.job`; the result is the report path and counts.
fn library_job(library: &Library, job: &JobHandle, start: impl FnOnce(&Library) -> mint_studio_library::Result<JobArg>) -> BackendResult<Value> {
    let (tx, rx) = mpsc::channel::<LibraryEvent>();
    let _subscription = library.subscribe(move |event| {
        if matches!(event, LibraryEvent::Job { .. }) {
            let _ = tx.send(event.clone());
        }
    });
    let started = start(library).map_err(|e| library_error(&e))?;
    let mut cancel_sent = false;
    loop {
        match rx.recv_timeout(TICK) {
            Ok(LibraryEvent::Job { job: id, state, done, total, counts, report, error, .. }) if id == started.job => match state {
                LibraryJobState::Running => job.progress(done, total),
                LibraryJobState::Done => {
                    let counts = library_job_counts(output(counts)?, report.as_deref());
                    return Ok(json!({"job": id, "report": report, "counts": counts, "done": done, "total": total}));
                }
                LibraryJobState::Cancelled => return Err(BackendError::Cancelled),
                LibraryJobState::Failed => {
                    let (code, message) = error.map_or(("io_failed".to_owned(), "the library job failed".to_owned()), |e| (super::code_name(&e.code), e.message));
                    return Err(BackendError::owner(Domain::Library, code, message));
                }
            },
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if job.is_cancelled() && !cancel_sent {
                    cancel_sent = true;
                    library.job_cancel(&started).map_err(|e| library_error(&e))?;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(BackendError::Internal("the library stopped sending job events".into())),
        }
    }
}

/// The library's summary of an analysis result (docs/library.md, `tracks_set_analysis`).
fn summary(result: &AnalysisResult) -> BackendResult<AnalysisSummary> {
    let key = result.key.as_ref().map(|k| json!({"tonic": k.tonic, "mode": k.mode}));
    input(
        Domain::Library,
        json!({
            "bpm": result.bpm,
            "key": key,
            "key_confidence": result.key.as_ref().map(|k| k.confidence.clamp(0.0, 1.0)),
            "energy": result.energy,
            "loudness_lufs": result.loudness.integrated_lufs,
            "grid_trust": result.grid.as_ref().map(|g| g.trust),
            "beats_per_bar": result.grid.as_ref().map(|g| g.beats_per_bar),
            "downbeat_index": result.grid.as_ref().map(|g| g.downbeat_index),
            "analyzed_at": result.analysed_at,
            "analysis_version": result.analysis_version,
        }),
    )
}

/// Gives track `uid` the result's content hash and stores the result's summary.
pub(super) fn record_analysis(library: &Library, uid: &str, result: &AnalysisResult) -> BackendResult<()> {
    library.tracks_set_content_hash(&SetContentHash { uid: uid.to_owned(), content_hash: result.track_hash.clone() }).map_err(|e| library_error(&e))?;
    library.tracks_set_analysis(&SetAnalysis { content_hash: result.track_hash.clone(), summary: summary(result)? }).map_err(|e| library_error(&e))?;
    Ok(())
}

/// Waits for the terminal event of every pending analysis job (job id → track uid), records each finished result in
/// the library and answers the counts. Cancelling the control job cancels every pending analysis job.
pub(super) fn await_analysis(backend: &HeadlessBackend, queue: &Queue, events: &Receiver<AnalysisEvent>, mut pending: HashMap<String, String>, job: &JobHandle) -> BackendResult<Value> {
    let total = pending.len() as u64;
    let (mut analysed, mut cached, mut cancelled) = (0u64, 0u64, false);
    let mut failures = Vec::new();
    let analyzer = backend.analyzer();
    while !pending.is_empty() {
        match events.recv_timeout(TICK) {
            Ok(event) if event.is_terminal() => {
                let Some(uid) = pending.remove(event.job_id()) else { continue };
                match event {
                    AnalysisEvent::Done { track_hash, cached: hit, .. } => match analyzer.cache().result(&track_hash, &analyzer.installed()) {
                        Some(found) => match record_analysis(backend.library_handle(), &uid, &found.result) {
                            Ok(()) => {
                                analysed += 1;
                                cached += u64::from(hit);
                            }
                            Err(e) => failures.push(json!({"track": uid, "code": "library", "message": e.to_error().message})),
                        },
                        None => failures.push(json!({"track": uid, "code": "cache_io_failed", "message": "the result is not in the cache"})),
                    },
                    AnalysisEvent::Failed { error_code, message, .. } => failures.push(json!({"track": uid, "code": error_code.as_str(), "message": message})),
                    _ => cancelled = true,
                }
                job.progress(total - pending.len() as u64, Some(total));
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if job.is_cancelled() && !cancelled {
                    cancelled = true;
                    for id in pending.keys() {
                        queue.cancel(id);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(BackendError::Internal("the analysis queue stopped".into())),
        }
    }
    if cancelled {
        return Err(BackendError::Cancelled);
    }
    Ok(json!({"total": total, "done": analysed, "cached": cached, "failed": failures.len(), "failures": failures}))
}

/// `analysis.run`: the listed tracks, a crate's or every track, analysed on a queue of `jobs` workers.
fn analyse(backend: &HeadlessBackend, p: &Value, job: &JobHandle) -> BackendResult<Value> {
    let library = backend.library_handle();
    let uids: Vec<String> = if let Some(list) = p["tracks"].as_array() {
        list.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect()
    } else if let Some(crate_uid) = p["crate"].as_str() {
        query_uids(library, json!({"scope": {"crate": crate_uid}}))?
    } else {
        query_uids(library, json!({}))?
    };
    let tracks = facts::tracks(library, &uids)?;
    let workers = p["jobs"].as_u64().map_or_else(Queue::default_workers, |n| n as usize);
    let queue = Queue::start(backend.analyzer().clone(), workers);
    let events = queue.events();
    let force = p["force"].as_bool().unwrap_or(false);
    let mut pending = HashMap::new();
    let mut unreadable = Vec::new();
    for (n, track) in tracks.iter().enumerate() {
        let Some(path) = local_file(track) else {
            unreadable.push(json!({"track": track.uid, "code": "source_unavailable", "message": "no local file; tracks of other sources are analysed in the app"}));
            continue;
        };
        let job_id = format!("{}-{n}", job.id());
        let request = Job { job_id: job_id.clone(), input: Input::Path { path: path.into(), track_hash: track.content_hash.clone() }, priority: Priority::Batch, options: Options { force, ..Options::default() }, on_decoded: None };
        queue.submit(request).map_err(|e| analysis_error(&e))?;
        pending.insert(job_id, track.uid.clone());
    }
    let outcome = await_analysis(backend, &queue, &events, pending, job);
    queue.shutdown();
    let mut report = outcome?;
    report["total"] = json!(tracks.len());
    report["failed"] = json!(report["failed"].as_u64().unwrap_or(0) + unreadable.len() as u64);
    if let Some(failures) = report["failures"].as_array_mut() {
        failures.extend(unreadable);
    }
    Ok(report)
}
