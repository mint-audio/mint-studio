//! Control jobs: ids, progress, cancellation and the `app.jobs` list.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

use crate::events::{Bus, ChannelEvent};

/// The `counts` of a finished library job's result: the `library.job` event's own (scans), else the ones in its report
/// file, `counts` of a rekordbox report or `totals` of an export report; null when neither has any.
pub fn library_job_counts(event_counts: Value, report: Option<&str>) -> Value {
    if !event_counts.is_null() {
        return event_counts;
    }
    let Some(text) = report.and_then(|path| std::fs::read_to_string(path).ok()) else { return Value::Null };
    let Ok(report) = serde_json::from_str::<Value>(&text) else { return Value::Null };
    ["counts", "totals"].iter().find_map(|field| report.get(*field).filter(|v| v.is_object()).cloned()).unwrap_or(Value::Null)
}

/// Finished jobs stay listed this long.
const KEEP_FINISHED: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Suspended,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn is_terminal(self) -> bool {
        matches!(self, JobState::Done | JobState::Failed | JobState::Cancelled)
    }
}

/// One row of `app.jobs` and `control-inspect` `jobs`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct JobInfo {
    pub job: String,
    pub command: String,
    pub state: JobState,
    pub done: u64,
    pub total: Option<u64>,
}

struct Record {
    info: JobInfo,
    cancel: Arc<AtomicBool>,
    finished: Option<Instant>,
}

#[derive(Clone, Default)]
pub(crate) struct Jobs {
    records: Arc<Mutex<HashMap<String, Record>>>,
}

impl Jobs {
    pub fn start(&self, namespace: &str, command: &str, bus: &Bus) -> JobHandle {
        let job = format!("{namespace}-{}", ulid::Ulid::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let info = JobInfo { job: job.clone(), command: command.to_owned(), state: JobState::Running, done: 0, total: None };
        self.records.lock().expect("jobs lock").insert(job.clone(), Record { info, cancel: cancel.clone(), finished: None });
        JobHandle { job, command: command.to_owned(), cancel, jobs: self.clone(), bus: bus.clone() }
    }

    /// Jobs running or finished in the last 10 minutes, oldest first.
    pub fn list(&self) -> Vec<JobInfo> {
        let mut records = self.records.lock().expect("jobs lock");
        records.retain(|_, r| r.finished.is_none_or(|t| t.elapsed() < KEEP_FINISHED));
        let mut list: Vec<JobInfo> = records.values().map(|r| r.info.clone()).collect();
        list.sort_by(|a, b| a.job.split_once('-').map(|x| x.1).cmp(&b.job.split_once('-').map(|x| x.1)));
        list
    }

    /// Asks a running job to stop; false when it is unknown or already finished.
    pub fn cancel(&self, job: &str) -> bool {
        let records = self.records.lock().expect("jobs lock");
        match records.get(job) {
            Some(r) if !r.info.state.is_terminal() => {
                r.cancel.store(true, Ordering::SeqCst);
                true
            }
            _ => false,
        }
    }

    fn update(&self, job: &str, f: impl FnOnce(&mut Record)) {
        if let Some(r) = self.records.lock().expect("jobs lock").get_mut(job) {
            f(r);
        }
    }
}

/// What a backend job reports through and watches.
pub struct JobHandle {
    job: String,
    command: String,
    cancel: Arc<AtomicBool>,
    jobs: Jobs,
    bus: Bus,
}

impl JobHandle {
    /// The control job id, `<namespace>-<ULID>`.
    pub fn id(&self) -> &str {
        &self.job
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    /// Whether `app.job.cancel` asked this job to stop; the backend then cancels through the owner and returns
    /// `BackendError::Cancelled`.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Reports progress; `job.progress` events go out at most 4 a second.
    pub fn progress(&self, done: u64, total: Option<u64>) {
        self.jobs.update(&self.job, |r| {
            r.info.done = done;
            r.info.total = total;
        });
        self.bus.publish(ChannelEvent::new("job.progress", json!({"job": self.job, "command": self.command, "done": done, "total": total})));
    }

    /// Marks the owner's job as waiting (queued behind others) or suspended, or running again.
    pub fn set_state(&self, state: JobState) {
        if !state.is_terminal() {
            self.jobs.update(&self.job, |r| r.info.state = state);
        }
    }

    pub(crate) fn finish(&self, state: JobState, report: &Value) {
        self.jobs.update(&self.job, |r| {
            r.info.state = state;
            r.finished = Some(Instant::now());
        });
        self.bus.publish(ChannelEvent::new("job.done", json!({"job": self.job, "command": self.command, "state": state, "result": report})));
    }
}
