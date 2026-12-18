//! The analysis queue (`docs/analysis.md`, Queue): `workers` jobs at a time, deck loads before batch work, a running
//! batch job suspended at its next checkpoint when a deck load finds no idle worker (giving up the entry lock while it
//! waits), joins by verified track hash and compatible options, cooperative cancel, and `analysis-event`s to every
//! subscriber.
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mint_studio_stems::audio::DecodedTrack;
use serde::{Deserialize, Serialize};

use crate::analyzer::{Analyzer, CancelToken, Control, Gate, Input, OnDecoded, Options, Stage};
use crate::error::{AnalysisError, ErrorCode};
use crate::types::{is_track_hash, Fallback};

/// Progress events of a job are at least this far apart.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    /// Batch work, after every deck job.
    Batch,
    /// A deck load, or the user asking for one track.
    Deck,
}

pub struct Job {
    pub job_id: String,
    pub input: Input,
    pub priority: Priority,
    pub options: Options,
    /// Called once with the decoded track, so a split can take the same `Arc` (`Input::Decoded`) without decoding again.
    /// A job with this callback decodes even when its result is cached; it joins only a job that has decoded the track,
    /// and is called with that job's `Arc`.
    pub on_decoded: Option<OnDecoded>,
}

/// `analysis-event`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum AnalysisEvent {
    #[serde(rename = "analysis.started")]
    Started { job_id: String, priority: Priority },
    #[serde(rename = "analysis.progress")]
    Progress { job_id: String, stage: Stage, fraction: f32 },
    #[serde(rename = "analysis.waveform")]
    Waveform { job_id: String, track_hash: String },
    #[serde(rename = "analysis.done")]
    Done {
        job_id: String,
        track_hash: String,
        cached: bool,
        seconds: f64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fallback_from: Vec<Fallback>,
    },
    #[serde(rename = "analysis.failed")]
    Failed { job_id: String, error_code: ErrorCode, message: String },
    #[serde(rename = "analysis.cancelled")]
    Cancelled { job_id: String },
}

impl AnalysisEvent {
    pub fn job_id(&self) -> &str {
        match self {
            AnalysisEvent::Started { job_id, .. }
            | AnalysisEvent::Progress { job_id, .. }
            | AnalysisEvent::Waveform { job_id, .. }
            | AnalysisEvent::Done { job_id, .. }
            | AnalysisEvent::Failed { job_id, .. }
            | AnalysisEvent::Cancelled { job_id } => job_id,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, AnalysisEvent::Done { .. } | AnalysisEvent::Failed { .. } | AnalysisEvent::Cancelled { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Queued,
    Running,
    Suspended,
}

/// One analysis and the jobs joined to it, each with its own priority.
struct Task {
    /// The track hash: the caller's until the track is decoded, then the real one.
    hash: Option<String>,
    /// Whether `hash` is the track's own (an `Input::Decoded` track, or once decoded): only then may jobs join.
    verified: bool,
    /// The decoded track, once the task has it, for a joining job's `on_decoded`.
    decoded: Option<Arc<DecodedTrack>>,
    /// What the task runs with; a job joins only when the result is what it asked for.
    options: Options,
    jobs: Vec<(String, Priority)>,
    /// Submit order: FIFO within a priority.
    seq: u64,
    phase: Phase,
    /// Start order among running tasks: the most recently started batch task is the one suspended.
    started_order: u64,
    /// Taken by the worker that runs the task.
    work: Option<(Input, Option<OnDecoded>)>,
    cancel: CancelToken,
    started: Option<Instant>,
    paused: Duration,
    holds_slot: bool,
    last_progress: Option<(Instant, f32)>,
}

impl Task {
    /// The highest priority of its jobs.
    fn priority(&self) -> Priority {
        self.jobs.iter().map(|j| j.1).max().unwrap_or(Priority::Batch)
    }

    /// Whether a job for `hash` with `options` and (`decoding`) an `on_decoded` can take this task's result. `target_lufs`
    /// may differ: it only sets `gain_db`, which every read recomputes for its own target.
    fn joinable(&self, hash: &str, options: &Options, decoding: bool) -> bool {
        self.verified
            && self.hash.as_deref() == Some(hash)
            && !self.cancel.is_cancelled()
            && self.options.voice == options.voice
            && (self.options.force || !options.force)
            && (self.decoded.is_some() || !decoding)
    }
}

#[derive(Default)]
struct State {
    tasks: BTreeMap<u64, Task>,
    /// Tasks holding one of the `workers` slots.
    active: usize,
    suspended: usize,
    next_seq: u64,
    next_start: u64,
    closed: bool,
}

impl State {
    /// The task the next free slot goes to: deck before batch, then suspended batch tasks before queued ones, then submit
    /// order.
    fn next_claimant(&self) -> Option<u64> {
        self.tasks
            .iter()
            .filter(|(_, t)| matches!(t.phase, Phase::Queued | Phase::Suspended))
            .min_by_key(|(_, t)| (std::cmp::Reverse(t.priority()), t.phase == Phase::Queued, t.seq))
            .map(|(id, _)| *id)
    }

    fn task_of(&self, job_id: &str) -> Option<u64> {
        self.tasks.iter().find(|(_, t)| t.jobs.iter().any(|j| j.0 == job_id)).map(|(id, _)| *id)
    }

    /// A running batch task suspends when a queued deck task has no slot, it is the most recently started running batch
    /// task, and fewer than `workers` tasks are suspended.
    fn should_suspend(&self, id: u64, workers: usize) -> bool {
        let Some(task) = self.tasks.get(&id) else { return false };
        let deck_waiting = self.tasks.values().filter(|t| t.phase == Phase::Queued && t.priority() == Priority::Deck).count();
        let free = workers.saturating_sub(self.active);
        let newest = self.tasks.iter().filter(|(_, t)| t.phase == Phase::Running && t.priority() == Priority::Batch).max_by_key(|(_, t)| t.started_order).map(|(id, _)| *id);
        task.phase == Phase::Running && task.priority() == Priority::Batch && deck_waiting > free && newest == Some(id) && self.suspended < workers
    }
}

struct Shared {
    analyzer: Arc<Analyzer>,
    workers: usize,
    state: Mutex<State>,
    wake: Condvar,
    subscribers: Mutex<Vec<Sender<AnalysisEvent>>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn emit(&self, event: AnalysisEvent) {
        let mut subscribers = self.subscribers.lock().unwrap_or_else(|e| e.into_inner());
        subscribers.retain(|s| s.send(event.clone()).is_ok());
    }

    /// One event per job of a task.
    fn emit_each(&self, state: &State, id: u64, make: impl Fn(String) -> AnalysisEvent) {
        if let Some(task) = state.tasks.get(&id) {
            for (job_id, _) in &task.jobs {
                self.emit(make(job_id.clone()));
            }
        }
    }

    fn progress(&self, id: u64, stage: Stage, fraction: f32) {
        let mut state = self.lock();
        let Some(task) = state.tasks.get_mut(&id) else { return };
        let now = Instant::now();
        if task.last_progress.is_some_and(|(at, last)| now - at < PROGRESS_INTERVAL || fraction <= last) {
            return;
        }
        task.last_progress = Some((now, fraction));
        self.emit_each(&state, id, |job_id| AnalysisEvent::Progress { job_id, stage, fraction });
    }

    /// A worker thread: takes the next queued task while a slot is free, until the queue is closed.
    fn work(self: &Arc<Self>) {
        loop {
            let mut state = self.lock();
            let id = loop {
                if state.closed {
                    return;
                }
                if state.active < self.workers {
                    if let Some(id) = state.next_claimant().filter(|id| state.tasks[id].phase == Phase::Queued) {
                        break id;
                    }
                }
                state = self.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            };
            state.active += 1;
            let order = state.next_start;
            state.next_start += 1;
            let task = state.tasks.get_mut(&id).expect("the claimant is a task");
            task.phase = Phase::Running;
            task.holds_slot = true;
            task.started_order = order;
            task.started = Some(Instant::now());
            let (input, on_decoded) = task.work.take().expect("a queued task has its work");
            let options = task.options.clone();
            let cancel = task.cancel.clone();
            let priority = task.priority();
            self.emit_each(&state, id, |job_id| AnalysisEvent::Started { job_id, priority });
            drop(state);

            let (progress, ready) = (Arc::clone(self), Arc::clone(self));
            let ctl = Control {
                progress: Box::new(move |stage, fraction| progress.progress(id, stage, fraction)),
                waveform_ready: Box::new(move |hash| {
                    let state = ready.lock();
                    ready.emit_each(&state, id, |job_id| AnalysisEvent::Waveform { job_id, track_hash: hash.to_owned() });
                }),
                cancel,
            };
            let gate = TaskGate { shared: Arc::clone(self), id };
            let outcome = self.analyzer.run(input, &options, &ctl, &gate, on_decoded);

            let mut state = self.lock();
            let task = state.tasks.get(&id).expect("a running task stays until it ends");
            let seconds = task.started.map_or(0.0, |at| at.elapsed().saturating_sub(task.paused).as_secs_f64());
            if task.holds_slot {
                state.active -= 1;
            }
            match outcome {
                Ok(outcome) => {
                    let hash = outcome.result.track_hash.clone();
                    self.emit_each(&state, id, |job_id| AnalysisEvent::Done { job_id, track_hash: hash.clone(), cached: outcome.cached, seconds, fallback_from: outcome.fallback_from.clone() });
                }
                Err(e) if e.code == ErrorCode::Cancelled => self.emit_each(&state, id, |job_id| AnalysisEvent::Cancelled { job_id }),
                Err(e) => self.emit_each(&state, id, |job_id| AnalysisEvent::Failed { job_id, error_code: e.code, message: e.message.clone() }),
            }
            state.tasks.remove(&id);
            self.wake.notify_all();
        }
    }
}

/// A running task's checkpoints: where a batch task gives its slot to a deck task and waits to resume.
struct TaskGate {
    shared: Arc<Shared>,
    id: u64,
}

impl Gate for TaskGate {
    fn pass(&self, release: &mut dyn FnMut()) -> bool {
        let shared = &self.shared;
        let mut state = shared.lock();
        if !state.should_suspend(self.id, shared.workers) {
            return false;
        }
        release();
        let since = Instant::now();
        state.active -= 1;
        state.suspended += 1;
        let task = state.tasks.get_mut(&self.id).expect("a suspending task exists");
        task.phase = Phase::Suspended;
        task.holds_slot = false;
        shared.wake.notify_all();
        loop {
            let task = &state.tasks[&self.id];
            if task.cancel.is_cancelled() {
                break;
            }
            if state.active < shared.workers && state.next_claimant() == Some(self.id) {
                state.active += 1;
                state.tasks.get_mut(&self.id).expect("a suspended task exists").holds_slot = true;
                break;
            }
            state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.suspended -= 1;
        let task = state.tasks.get_mut(&self.id).expect("a suspended task exists");
        task.phase = Phase::Running;
        task.paused += since.elapsed();
        shared.wake.notify_all();
        true
    }

    fn decoded(&self, track: &Arc<DecodedTrack>) {
        let mut state = self.shared.lock();
        if let Some(task) = state.tasks.get_mut(&self.id) {
            task.hash = Some(track.track_hash.clone());
            task.verified = true;
            task.decoded = Some(Arc::clone(track));
        }
    }
}

pub struct Queue {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Queue {
    /// `max(1, min(4, cores / 4))`.
    pub fn default_workers() -> usize {
        (std::thread::available_parallelism().map_or(1, usize::from) / 4).clamp(1, 4)
    }

    /// Runs up to `workers` jobs at a time (at least one); as many threads again wait for suspended jobs.
    pub fn start(analyzer: Arc<Analyzer>, workers: usize) -> Self {
        let workers = workers.max(1);
        let shared = Arc::new(Shared { analyzer, workers, state: Mutex::new(State::default()), wake: Condvar::new(), subscribers: Mutex::new(Vec::new()) });
        let threads = (0..2 * workers)
            .map(|i| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new().name(format!("analysis-{i}")).spawn(move || shared.work()).expect("spawn an analysis worker")
            })
            .collect();
        Self { shared, threads: Mutex::new(threads) }
    }

    /// Events from now on; subscribe before submitting to see every event of a job.
    pub fn events(&self) -> Receiver<AnalysisEvent> {
        let (sender, receiver) = channel();
        self.shared.subscribers.lock().unwrap_or_else(|e| e.into_inner()).push(sender);
        receiver
    }

    /// Queues a job, or joins it to a queued or running job of the same verified track hash and compatible options (the
    /// priority becomes the higher one; every joined job gets its own events). `queue_closed` after `shutdown`;
    /// `invalid_input` for an empty or active `job_id` or a malformed track hash.
    pub fn submit(&self, job: Job) -> Result<(), AnalysisError> {
        let shared = &self.shared;
        let mut state = shared.lock();
        if state.closed {
            return Err(AnalysisError::new(ErrorCode::QueueClosed, "the analysis queue is shut down"));
        }
        if job.job_id.is_empty() || state.task_of(&job.job_id).is_some() {
            return Err(AnalysisError::invalid(format!("job_id {:?} is empty or already in the queue", job.job_id)));
        }
        let (hash, decoded) = match &job.input {
            Input::Path { track_hash, .. } => (track_hash.clone(), None),
            Input::Decoded(decoded) => (Some(decoded.track_hash.clone()), Some(Arc::clone(decoded))),
        };
        if let Some(hash) = &hash {
            if !is_track_hash(hash) {
                return Err(AnalysisError::invalid(format!("{hash:?} is not a track hash")));
            }
        }
        let joined = hash.as_deref().and_then(|hash| state.tasks.iter().find(|(_, t)| t.joinable(hash, &job.options, job.on_decoded.is_some())).map(|(id, _)| *id));
        if let Some(id) = joined {
            let task = state.tasks.get_mut(&id).expect("found above");
            task.jobs.push((job.job_id.clone(), job.priority));
            let track = task.decoded.clone();
            if task.phase != Phase::Queued {
                let priority = task.priority();
                shared.emit(AnalysisEvent::Started { job_id: job.job_id, priority });
            }
            shared.wake.notify_all();
            drop(state);
            if let (Some(on_decoded), Some(track)) = (job.on_decoded, track) {
                on_decoded(track);
            }
            return Ok(());
        }
        let seq = state.next_seq;
        state.next_seq += 1;
        state.tasks.insert(
            seq,
            Task {
                verified: decoded.is_some(),
                decoded,
                hash,
                options: job.options,
                jobs: vec![(job.job_id, job.priority)],
                seq,
                phase: Phase::Queued,
                started_order: 0,
                work: Some((job.input, job.on_decoded)),
                cancel: CancelToken::default(),
                started: None,
                paused: Duration::ZERO,
                holds_slot: false,
                last_progress: None,
            },
        );
        shared.wake.notify_all();
        Ok(())
    }

    /// Changes a job's priority; a task's priority is the highest of its jobs. False when the job is not in the queue.
    pub fn set_priority(&self, job_id: &str, priority: Priority) -> bool {
        let mut state = self.shared.lock();
        let Some(id) = state.task_of(job_id) else { return false };
        let task = state.tasks.get_mut(&id).expect("found above");
        task.jobs.iter_mut().filter(|j| j.0 == job_id).for_each(|j| j.1 = priority);
        self.shared.wake.notify_all();
        true
    }

    /// Cancels a job: it gets `analysis.cancelled` (a running one at its next checkpoint, unless other jobs are joined to
    /// it, in which case it leaves them running). False when the job is not in the queue.
    pub fn cancel(&self, job_id: &str) -> bool {
        let shared = &self.shared;
        let mut state = shared.lock();
        let Some(id) = state.task_of(job_id) else { return false };
        let task = state.tasks.get_mut(&id).expect("found above");
        let alone = task.jobs.len() == 1;
        match (alone, task.phase) {
            (true, Phase::Queued) => {
                state.tasks.remove(&id);
                shared.emit(AnalysisEvent::Cancelled { job_id: job_id.to_owned() });
            }
            (true, _) => task.cancel.cancel(),
            (false, _) => {
                task.jobs.retain(|j| j.0 != job_id);
                shared.emit(AnalysisEvent::Cancelled { job_id: job_id.to_owned() });
            }
        }
        shared.wake.notify_all();
        true
    }

    /// Refuses new jobs, cancels every queued and running one (each gets `analysis.cancelled`) and waits for the workers.
    pub fn shutdown(&self) {
        let shared = &self.shared;
        {
            let mut state = shared.lock();
            state.closed = true;
            let queued: Vec<u64> = state.tasks.iter().filter(|(_, t)| t.phase == Phase::Queued).map(|(id, _)| *id).collect();
            for id in queued {
                shared.emit_each(&state, id, |job_id| AnalysisEvent::Cancelled { job_id });
                state.tasks.remove(&id);
            }
            state.tasks.values().for_each(|t| t.cancel.cancel());
            shared.wake.notify_all();
        }
        let threads = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for thread in threads {
            let _ = thread.join();
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.shutdown();
    }
}
