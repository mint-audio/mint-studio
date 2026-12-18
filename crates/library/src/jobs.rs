//! Long jobs: the `jobs` row with its 2 s heartbeat, `busy` for a second job of the same kind and
//! scope, cancellation and throttled `library.job` events (docs/library.md, Storage and Events).

use crate::error::{err, not_found, ErrorCode, LibraryError, Result};
use crate::types::{EventError, Empty, JobCounts, JobKind, JobState, LibraryEvent};
use crate::util::{new_uid, now_ms};
use crate::Library;
use parking_lot::Mutex;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HEARTBEAT: Duration = Duration::from_secs(2);
const STALE_MS: i64 = 10_000;
const EVENT_INTERVAL: Duration = Duration::from_millis(250);

/// `{job}`: the id of a started job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobArg {
    pub job: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Progress {
    pub done: u64,
    pub total: Option<u64>,
    pub counts: Option<JobCounts>,
}

/// One running job of this process.
pub(crate) struct JobCtl {
    pub uid: String,
    pub kind: JobKind,
    pub source: Option<String>,
    cancel: AtomicBool,
    alive: Arc<AtomicBool>,
    progress: Mutex<(Progress, Option<Instant>)>,
}

impl JobCtl {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    fn event(&self, state: JobState, p: &Progress, report: Option<String>, error: Option<EventError>) -> LibraryEvent {
        LibraryEvent::Job {
            job: self.uid.clone(),
            kind: self.kind,
            state,
            source: self.source.clone(),
            done: p.done,
            total: p.total,
            counts: p.counts.clone(),
            report,
            error,
        }
    }
}

fn kind_str(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Scan => "scan",
        JobKind::Hash => "hash",
        JobKind::RekordboxImport => "rekordbox_import",
        JobKind::RekordboxExport => "rekordbox_export",
        JobKind::ClubExport => "club_export",
        JobKind::ClipImport => "clip_import",
    }
}

/// Takes the `jobs` row for `(kind, scope)` (`busy` while another holder's heartbeat is fresh; a
/// stale row is taken over), registers the job and emits `running`.
pub(crate) fn begin(lib: &Library, kind: JobKind, scope: &str, source: Option<String>) -> Result<Arc<JobCtl>> {
    let uid = new_uid();
    lib.write(|tx| {
        let fresh: Option<i64> = tx
            .conn()
            .query_row(
                "SELECT heartbeat_at FROM jobs WHERE kind = ?1 AND scope = ?2 AND state = 'running' ORDER BY heartbeat_at DESC LIMIT 1",
                params![kind_str(kind), scope],
                |r| r.get(0),
            )
            .optional()?;
        if fresh.is_some_and(|at| now_ms() - at < STALE_MS) {
            return err(ErrorCode::Busy, format!("a {} job for {scope} is already running", kind_str(kind)));
        }
        tx.conn().execute("DELETE FROM jobs WHERE kind = ?1 AND scope = ?2", params![kind_str(kind), scope])?;
        tx.conn().execute(
            "INSERT INTO jobs (uid, kind, scope, pid, state, heartbeat_at) VALUES (?1, ?2, ?3, ?4, 'running', ?5)",
            params![uid, kind_str(kind), scope, std::process::id(), now_ms()],
        )?;
        Ok(())
    })?;
    let alive = Arc::new(AtomicBool::new(true));
    let ctl = Arc::new(JobCtl { uid: uid.clone(), kind, source, cancel: AtomicBool::new(false), alive: alive.clone(), progress: Mutex::new((Progress::default(), None)) });
    lib.jobs().lock().insert(uid.clone(), ctl.clone());
    let weak = lib.downgrade();
    std::thread::Builder::new()
        .name("library-job-heartbeat".into())
        .spawn(move || {
            let mut last = Instant::now();
            while alive.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(100));
                if last.elapsed() >= HEARTBEAT && alive.load(Ordering::Acquire) {
                    last = Instant::now();
                    let Some(lib) = Library::upgrade(&weak) else { return };
                    let _ = lib.write(|tx| {
                        tx.conn().execute("UPDATE jobs SET heartbeat_at = ?2 WHERE uid = ?1", params![uid, now_ms()])?;
                        Ok(())
                    });
                }
            }
        })
        .map_err(|e| LibraryError::new(ErrorCode::IoFailed, format!("cannot start the job heartbeat: {e}")))?;
    let event = ctl.event(JobState::Running, &Progress::default(), None, None);
    lib.emit(&event);
    Ok(ctl)
}

/// Updates progress and emits a `running` event at most 4 times per second.
pub(crate) fn progress(lib: &Library, ctl: &JobCtl, update: impl FnOnce(&mut Progress)) {
    let event = {
        let mut guard = ctl.progress.lock();
        update(&mut guard.0);
        let due = guard.1.is_none_or(|t| t.elapsed() >= EVENT_INTERVAL);
        if !due {
            return;
        }
        guard.1 = Some(Instant::now());
        ctl.event(JobState::Running, &guard.0, None, None)
    };
    lib.emit(&event);
}

pub(crate) fn snapshot(ctl: &JobCtl) -> Progress {
    ctl.progress.lock().0.clone()
}

/// Ends a job: releases its row, forgets it and emits the final state.
pub(crate) fn finish(lib: &Library, ctl: &JobCtl, state: JobState, report: Option<String>, error: Option<LibraryError>) {
    ctl.alive.store(false, Ordering::Release);
    let _ = lib.write(|tx| {
        tx.conn().execute("DELETE FROM jobs WHERE uid = ?1", [&ctl.uid])?;
        Ok(())
    });
    lib.jobs().lock().remove(&ctl.uid);
    let p = snapshot(ctl);
    let error = match state {
        JobState::Failed => Some(error.map_or_else(
            || EventError { code: ErrorCode::IoFailed, message: "the job failed".into() },
            |e| EventError { code: e.code, message: e.message },
        )),
        _ => None,
    };
    let event = ctl.event(state, &p, report, error);
    lib.emit(&event);
}

/// A job of this process by id and kind.
pub(crate) fn get(lib: &Library, job: &str, kind: JobKind) -> Result<Arc<JobCtl>> {
    match lib.jobs().lock().get(job) {
        Some(ctl) if ctl.kind == kind => Ok(ctl.clone()),
        _ => not_found(format!("no running {} job {job}", kind_str(kind))),
    }
}

/// Runs a job body on its own thread and finishes it with the body's outcome: `Ok(report)` is
/// `done` (or `cancelled` if cancellation was asked for), `Err(cancelled)` is `cancelled`, any
/// other error `failed`.
pub(crate) fn spawn(lib: &Library, ctl: Arc<JobCtl>, body: impl FnOnce(&Library, &JobCtl) -> Result<Option<String>> + Send + 'static) -> Result<JobArg> {
    let job = JobArg { job: ctl.uid.clone() };
    let lib2 = lib.clone();
    let ctl2 = ctl.clone();
    let spawned = std::thread::Builder::new().name(format!("library-{}", kind_str(ctl.kind))).spawn(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&lib2, &ctl2)));
        match outcome {
            Ok(Ok(report)) => {
                let state = if ctl2.cancelled() { JobState::Cancelled } else { JobState::Done };
                finish(&lib2, &ctl2, state, report, None);
            }
            Ok(Err(e)) if e.code == ErrorCode::Cancelled => finish(&lib2, &ctl2, JobState::Cancelled, None, None),
            Ok(Err(e)) => finish(&lib2, &ctl2, JobState::Failed, None, Some(e)),
            Err(_) => finish(&lib2, &ctl2, JobState::Failed, None, Some(LibraryError::new(ErrorCode::IoFailed, "the job stopped unexpectedly"))),
        }
    });
    if let Err(e) = spawned {
        finish(lib, &ctl, JobState::Failed, None, Some(LibraryError::new(ErrorCode::IoFailed, format!("cannot start the job: {e}"))));
        return err(ErrorCode::IoFailed, format!("cannot start the job: {e}"));
    }
    Ok(job)
}

impl Library {
    /// `job_cancel`: asks a running job of this process to stop. Scans and hash jobs stop at
    /// their next page; imports between batches; club export after the current file.
    pub fn job_cancel(&self, input: &JobArg) -> Result<Empty> {
        match self.jobs().lock().get(&input.job) {
            Some(ctl) => {
                ctl.cancel.store(true, Ordering::Release);
                Ok(Empty {})
            }
            None => not_found(format!("no running job {}", input.job)),
        }
    }
}
