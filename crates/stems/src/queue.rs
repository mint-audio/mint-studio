//! The split queue (`docs/stems.md`, Batches): deck jobs before everything else, one job at a time, batch-class jobs
//! pausing at chunk boundaries for deck loads, and one loaded session per (stage model, provider, device) reused across the
//! items of a batch.
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio::{self, DecodedTrack};
use crate::device::Device;
use crate::engine::{Current, Engine, Input, JobHost, JobRequest};
use crate::error::SplitError;
use crate::policy::{Candidate, Holding};
use crate::splitter::{CancelToken, Chunker, Loader};
use crate::types::{BatchCounts, BatchEvent, BatchEventKind, BatchRequest, ErrorCode, Event, EventKind, ModelMeta, Provider};

/// A pooled session unused this long is dropped.
pub const POOL_IDLE: Duration = Duration::from_secs(60);
pub const MAX_BATCH_ITEMS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// A deck load: runs before any batch work and pauses a running batch job at its next chunk boundary.
    Deck,
    /// Background work: runs after deck jobs, in order, and pauses for them.
    Batch,
}

/// Why a batch was refused at submit; nothing was queued and no event was emitted.
#[derive(Debug, Clone, PartialEq)]
pub enum BatchError {
    /// Not a valid `stem-batch-request`, a duplicate `item_id`, or a `batch_id` already queued or running.
    Invalid(String),
    /// The model is unknown (`model_missing`) or cannot take the request (`model_incompatible`).
    Split(SplitError),
}

impl fmt::Display for BatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BatchError::Invalid(why) => write!(f, "invalid batch: {why}"),
            BatchError::Split(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for BatchError {}

pub type EmitJob = Box<dyn FnMut(Event) + Send>;
pub type EmitBatch = Box<dyn FnMut(BatchEvent) + Send>;
/// Receives each batch item's decoded track (`item_id`, track) before it is split, e.g. for the analysis queue.
pub type OnDecoded = Box<dyn Fn(&str, Arc<DecodedTrack>) + Send>;

struct DeckJob {
    job_id: String,
    request: JobRequest,
    emit: EmitJob,
    cancel: CancelToken,
    /// Set when the queue decoded the input ahead of the job (to know its track) and that failed.
    decode_error: Option<SplitError>,
}

struct BatchJob {
    request: BatchRequest,
    on_decoded: Option<OnDecoded>,
    emit_batch: EmitBatch,
    emit_job: EmitJob,
    cancel: CancelToken,
}

enum Background {
    Single(DeckJob),
    Batch(BatchJob),
}

#[derive(Default)]
struct State {
    deck: VecDeque<DeckJob>,
    background: VecDeque<Background>,
    /// Ids of running jobs and batches with their cancel tokens; batch items run as `<batch_id>:<item_id>`.
    running: Vec<(String, CancelToken)>,
    /// Batches queued or running.
    batch_ids: HashSet<String>,
    shutdown: bool,
}

impl State {
    /// Takes the deck job at `at` and registers it as running in the same critical section, so a cancel never misses it and
    /// a dropped queue starts nothing new. `None` once the queue is shutting down (queued jobs are cancelled by the worker).
    fn start_deck(&mut self, at: usize) -> Option<DeckJob> {
        if self.shutdown {
            return None;
        }
        let job = self.deck.remove(at)?;
        self.running.push((job.job_id.clone(), job.cancel.clone()));
        Some(job)
    }

    /// Takes the next background job or batch and registers it as running, as [`State::start_deck`].
    fn start_background(&mut self) -> Option<Background> {
        let next = self.background.pop_front()?;
        let (id, token) = match &next {
            Background::Single(job) => (&job.job_id, &job.cancel),
            Background::Batch(batch) => (&batch.request.batch_id, &batch.cancel),
        };
        self.running.push((id.clone(), token.clone()));
        Some(next)
    }
}

struct Shared {
    engine: Arc<Engine>,
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn register(&self, id: &str, cancel: &CancelToken) {
        self.lock().running.push((id.to_owned(), cancel.clone()));
    }

    fn unregister(&self, id: &str) {
        let mut state = self.lock();
        if let Some(at) = state.running.iter().position(|(r, _)| r == id) {
            state.running.remove(at);
        }
    }
}

/// One per process: owns the scheduling of split jobs on this machine's devices.
pub struct Queue {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Queue {
    pub fn new(engine: Arc<Engine>) -> Self {
        let shared = Arc::new(Shared { engine, state: Mutex::new(State::default()), wake: Condvar::new() });
        let worker = {
            let shared = shared.clone();
            std::thread::Builder::new().name("stems-queue".into()).spawn(move || work(&shared)).ok()
        };
        Self { shared, worker }
    }

    /// Queues one split job; its `stem-event` stream goes to `emit` and ends with exactly one terminal event.
    pub fn submit(&self, job_id: &str, request: JobRequest, priority: Priority, emit: EmitJob) -> Result<(), SplitError> {
        check_model(&self.shared.engine, &request.model_id, request.hop_percent)?;
        let job = DeckJob { job_id: job_id.to_owned(), request, emit, cancel: CancelToken::default(), decode_error: None };
        let mut state = self.shared.lock();
        match priority {
            Priority::Deck => state.deck.push_back(job),
            Priority::Batch => state.background.push_back(Background::Single(job)),
        }
        drop(state);
        self.shared.wake.notify_all();
        Ok(())
    }

    /// Queues a batch behind any running one. Refused requests return an error and emit nothing.
    pub fn submit_batch(&self, request: &BatchRequest, on_decoded: Option<OnDecoded>, emit_batch: EmitBatch, emit_job: EmitJob) -> Result<(), BatchError> {
        validate_batch(request)?;
        check_model(&self.shared.engine, &request.model_id, request.hop_percent).map_err(BatchError::Split)?;
        let mut state = self.shared.lock();
        if !state.batch_ids.insert(request.batch_id.clone()) {
            return Err(BatchError::Invalid(format!("batch {} is already queued", request.batch_id)));
        }
        state.background.push_back(Background::Batch(BatchJob { request: request.clone(), on_decoded, emit_batch, emit_job, cancel: CancelToken::default() }));
        drop(state);
        self.shared.wake.notify_all();
        Ok(())
    }

    /// Cancels a job (`job_id`, also `<batch_id>:<item_id>` of a running item) or a whole batch (`batch_id`): a queued one is
    /// dropped with its terminal event, a running one stops at its next chunk. Returns whether anything matched.
    pub fn cancel(&self, id: &str) -> bool {
        let prefix = format!("{id}:");
        let mut dropped = Vec::new();
        let mut state = self.shared.lock();
        let mut found = false;
        for (running, token) in &state.running {
            if running == id || running.starts_with(&prefix) {
                token.cancel();
                found = true;
            }
        }
        if let Some(at) = state.deck.iter().position(|j| j.job_id == id) {
            dropped.extend(state.deck.remove(at).map(Background::Single));
        }
        let matches = |b: &Background| match b {
            Background::Single(job) => job.job_id == id,
            Background::Batch(batch) => batch.request.batch_id == id,
        };
        if let Some(at) = state.background.iter().position(matches) {
            if let Some(Background::Batch(batch)) = state.background.get(at) {
                let batch_id = batch.request.batch_id.clone();
                state.batch_ids.remove(&batch_id);
            }
            dropped.extend(state.background.remove(at));
        }
        drop(state);
        found |= !dropped.is_empty();
        dropped.into_iter().for_each(cancel_queued);
        found
    }
}

impl Drop for Queue {
    /// Cancels the running job and every queued one (each still gets its terminal event), then waits for the worker.
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.shutdown = true;
        state.running.iter().for_each(|(_, token)| token.cancel());
        drop(state);
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.take() {
            // A panicking worker has nothing left to report.
            let _ = worker.join();
        }
    }
}

fn check_model(engine: &Engine, model_id: &str, hop: Option<u8>) -> Result<(), SplitError> {
    engine.registry().get(model_id)?;
    if hop.is_some_and(|h| !matches!(h, 50 | 75 | 100)) {
        return Err(SplitError::new(ErrorCode::ModelIncompatible, "hop must be 50, 75 or 100"));
    }
    Ok(())
}

fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn validate_batch(request: &BatchRequest) -> Result<(), BatchError> {
    let invalid = |why: String| Err(BatchError::Invalid(why));
    if request.schema_version != 1 {
        return invalid("unsupported schema_version".into());
    }
    if !id_ok(&request.batch_id) {
        return invalid(format!("batch_id '{}' must match [A-Za-z0-9._-]{{1,64}}", request.batch_id));
    }
    if request.items.is_empty() || request.items.len() > MAX_BATCH_ITEMS {
        return invalid(format!("{} items; a batch has 1 to {MAX_BATCH_ITEMS}", request.items.len()));
    }
    let mut seen = HashSet::new();
    for item in &request.items {
        if !id_ok(&item.item_id) {
            return invalid(format!("item_id '{}' must match [A-Za-z0-9._-]{{1,64}}", item.item_id));
        }
        if !seen.insert(item.item_id.as_str()) {
            return invalid(format!("duplicate item_id '{}'", item.item_id));
        }
        if item.input.is_empty() {
            return invalid(format!("item {} has no input", item.item_id));
        }
    }
    Ok(())
}

fn cancel_queued(job: Background) {
    match job {
        Background::Single(mut job) => (job.emit)(Event { job_id: job.job_id, kind: EventKind::Cancelled }),
        Background::Batch(mut batch) => {
            let counts = BatchCounts { total: batch.request.items.len(), ..BatchCounts::default() };
            (batch.emit_batch)(BatchEvent { batch_id: batch.request.batch_id, kind: BatchEventKind::Cancelled { counts } });
        }
    }
}

enum Next {
    Deck(DeckJob),
    Background(Background),
}

fn work(shared: &Shared) {
    let pool = RefCell::new(SessionPool::default());
    loop {
        let next = {
            let mut state = shared.lock();
            loop {
                if state.shutdown {
                    break None;
                }
                if let Some(job) = state.start_deck(0) {
                    break Some(Next::Deck(job));
                }
                if let Some(job) = state.start_background() {
                    break Some(Next::Background(job));
                }
                state = match pool.borrow().next_expiry() {
                    Some(expiry) => shared.wake.wait_timeout(state, expiry.saturating_duration_since(Instant::now())).unwrap_or_else(|e| e.into_inner()).0,
                    None => shared.wake.wait(state).unwrap_or_else(|e| e.into_inner()),
                };
                pool.borrow_mut().evict_idle();
            }
        };
        match next {
            None => {
                let rest: Vec<Background> = {
                    let mut guard = shared.lock();
                    let state = &mut *guard;
                    state.batch_ids.clear();
                    state.deck.drain(..).map(Background::Single).chain(state.background.drain(..)).collect()
                };
                rest.into_iter().for_each(cancel_queued);
                return;
            }
            Some(Next::Deck(job)) => run_deck(shared, job, &pool),
            Some(Next::Background(Background::Single(job))) => {
                run_background_single(shared, job, &pool);
                pool.borrow_mut().clear();
            }
            Some(Next::Background(Background::Batch(batch))) => {
                run_batch(shared, batch, &pool);
                pool.borrow_mut().clear();
            }
        }
    }
}

/// A deck job, already registered by [`State::start_deck`]: reuses a pooled session of the same model and provider, never pauses.
fn run_deck(shared: &Shared, mut job: DeckJob, pool: &RefCell<SessionPool>) {
    match job.decode_error.take() {
        Some(e) => (job.emit)(Event { job_id: job.job_id.clone(), kind: EventKind::Failed { error_code: e.code, message: e.message } }),
        None => {
            let mut host = PoolHost { shared, pool, keep_new: false, pauses: false, from_pool: HashSet::new() };
            // The outcome is in the job's terminal event.
            let _ = shared.engine.run_job(&job.job_id, &job.request, &job.cancel, &mut job.emit, &mut host);
        }
    }
    shared.unregister(&job.job_id);
}

fn run_background_single(shared: &Shared, mut job: DeckJob, pool: &RefCell<SessionPool>) {
    let mut host = PoolHost { shared, pool, keep_new: true, pauses: true, from_pool: HashSet::new() };
    // The outcome is in the job's terminal event.
    let _ = shared.engine.run_job(&job.job_id, &job.request, &job.cancel, &mut job.emit, &mut host);
    shared.unregister(&job.job_id);
}

/// Errors that end only their item; every other error (model, runtime, every provider failing) ends the batch.
fn item_only(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::DecodeFailed | ErrorCode::OutOfMemory | ErrorCode::CacheIoFailed)
}

fn run_batch(shared: &Shared, mut batch: BatchJob, pool: &RefCell<SessionPool>) {
    let batch_id = batch.request.batch_id.clone();
    let mut counts = BatchCounts { total: batch.request.items.len(), ..BatchCounts::default() };
    let mut emit_batch = |kind: BatchEventKind| (batch.emit_batch)(BatchEvent { batch_id: batch_id.clone(), kind });
    emit_batch(BatchEventKind::Started { model_id: batch.request.model_id.clone(), total: counts.total });
    let mut outcome = None;
    for item in &batch.request.items {
        drain_deck(shared, pool);
        let job_id = format!("{batch_id}:{}", item.item_id);
        let cancel = CancelToken::default();
        shared.register(&job_id, &cancel);
        // Checked after registering: a cancel (or a dropped queue) either sees the item or has already cancelled the batch.
        if batch.cancel.is_cancelled() {
            shared.unregister(&job_id);
            break;
        }
        let result = match audio::decode_track(Path::new(&item.input)) {
            Ok(decoded) => {
                if let Some(on_decoded) = &batch.on_decoded {
                    on_decoded(&item.item_id, decoded.clone());
                }
                let request = JobRequest { input: Input::Decoded(decoded), model_id: batch.request.model_id.clone(), hop_percent: batch.request.hop_percent, provider: None };
                let mut host = PoolHost { shared, pool, keep_new: true, pauses: true, from_pool: HashSet::new() };
                shared.engine.run_job(&job_id, &request, &cancel, &mut batch.emit_job, &mut host)
            }
            Err(e) => {
                (batch.emit_job)(Event { job_id: job_id.clone(), kind: EventKind::Failed { error_code: e.code, message: e.message.clone() } });
                Err(e)
            }
        };
        shared.unregister(&job_id);
        match result {
            Ok((_, true)) => counts.cached += 1,
            Ok((_, false)) => counts.split += 1,
            Err(_) if batch.cancel.is_cancelled() => break,
            Err(e) if e.code == ErrorCode::Cancelled || item_only(e.code) => counts.failed += 1,
            Err(e) => {
                counts.failed += 1;
                outcome = Some(e);
                break;
            }
        }
        emit_batch(BatchEventKind::Progress { item_id: item.item_id.clone(), counts });
    }
    let terminal = match outcome {
        Some(e) => BatchEventKind::Failed { counts, error_code: e.code, message: e.message },
        None if batch.cancel.is_cancelled() => BatchEventKind::Cancelled { counts },
        None => BatchEventKind::Done { counts },
    };
    shared.unregister(&batch_id);
    shared.lock().batch_ids.remove(&batch_id);
    emit_batch(terminal);
}

/// Runs every queued deck job before the next batch item; none once the queue is shutting down.
fn drain_deck(shared: &Shared, pool: &RefCell<SessionPool>) {
    loop {
        let Some(job) = shared.lock().start_deck(0) else { return };
        run_deck(shared, job, pool);
    }
}

type Key = (String, Provider, u32);

fn key(candidate: &Candidate, meta: &ModelMeta) -> Key {
    (meta.id.clone(), candidate.provider, candidate.device.index)
}

struct Pooled {
    key: Key,
    session: Box<dyn Chunker>,
    vram_mb: u64,
    last_used: Instant,
}

/// Loaded sessions kept between the jobs of a batch, at most one per (stage model, provider, device). Never shared by two
/// jobs at once: a job takes a session out and puts it back when done.
#[derive(Default)]
struct SessionPool {
    entries: Vec<Pooled>,
}

impl SessionPool {
    fn take(&mut self, key: &Key) -> Option<Box<dyn Chunker>> {
        self.evict_idle();
        let at = self.entries.iter().position(|e| &e.key == key)?;
        Some(self.entries.remove(at).session)
    }

    fn put(&mut self, key: Key, session: Box<dyn Chunker>, vram_mb: u64) {
        self.entries.retain(|e| e.key != key);
        self.entries.push(Pooled { key, session, vram_mb, last_used: Instant::now() });
    }

    /// Drops sessions on the same device that are not `stage`, or (`others_only` false) only as many as needed to fit `needed_mb`.
    fn make_room(&mut self, candidate: &Candidate, stage: &str, needed_mb: u64, others_only: bool) {
        let same_device = |e: &Pooled| e.key.1 == candidate.provider && e.key.2 == candidate.device.index;
        if others_only {
            self.entries.retain(|e| !same_device(e) || e.key.0 == stage);
            return;
        }
        let (Some(total), true) = (candidate.device.vram_total_mb, candidate.provider.is_gpu()) else { return };
        while self.entries.iter().filter(|e| same_device(e)).map(|e| e.vram_mb).sum::<u64>() + needed_mb > total {
            let Some(oldest) = self.entries.iter().enumerate().filter(|(_, e)| same_device(e)).min_by_key(|(_, e)| e.last_used).map(|(at, _)| at) else { return };
            self.entries.remove(oldest);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    fn drop_device(&mut self, device: &Device) {
        self.entries.retain(|e| !(e.key.1 == device.provider && e.key.2 == device.index));
    }

    fn held_mb(&self, device: &Device) -> u64 {
        self.entries.iter().filter(|e| e.key.1 == device.provider && e.key.2 == device.index).map(|e| e.vram_mb).sum()
    }

    fn evict_idle(&mut self) {
        self.entries.retain(|e| e.last_used.elapsed() < POOL_IDLE);
    }

    fn next_expiry(&self) -> Option<Instant> {
        self.entries.iter().map(|e| e.last_used + POOL_IDLE).min()
    }
}

/// Sessions from the pool for a queue job; batch-class jobs (`pauses`) also yield to waiting deck jobs.
struct PoolHost<'a> {
    shared: &'a Shared,
    pool: &'a RefCell<SessionPool>,
    /// Keep sessions this job loads (batch-class jobs); a deck job only returns the sessions it took from the pool.
    keep_new: bool,
    pauses: bool,
    from_pool: HashSet<Key>,
}

impl PoolHost<'_> {
    /// Decodes waiting deck jobs with a file path in queue order until the first one that may run during the pause is known,
    /// so the next deck load waits for its own decode only; a failure is kept for the job to report.
    fn decode_waiting(&self, current: &Current) {
        loop {
            let next: Option<(String, PathBuf)> = {
                let state = self.shared.lock();
                let mut next = None;
                for job in &state.deck {
                    match &job.request.input {
                        Input::Path(path) if job.decode_error.is_none() => {
                            next = Some((job.job_id.clone(), path.clone()));
                            break;
                        }
                        _ if runnable(job, current) => return,
                        _ => {}
                    }
                }
                next
            };
            let Some((job_id, path)) = next else { return };
            let decoded = audio::decode_track(&path);
            let mut state = self.shared.lock();
            if let Some(job) = state.deck.iter_mut().find(|j| j.job_id == job_id && matches!(j.request.input, Input::Path(_))) {
                match decoded {
                    Ok(decoded) => job.request.input = Input::Decoded(decoded),
                    Err(e) => job.decode_error = Some(e),
                }
            }
        }
    }
}

impl Holding for PoolHost<'_> {
    fn held_mb(&self, device: &Device) -> u64 {
        self.pool.borrow().held_mb(device)
    }

    fn release(&self, device: &Device) {
        self.pool.borrow_mut().drop_device(device);
    }
}

/// The pool plus the paused job's own session, which is not in the pool yet when the pause is decided.
struct WithPaused<'a, 'b> {
    host: &'a PoolHost<'b>,
    current: &'a Current<'a>,
}

impl Holding for WithPaused<'_, '_> {
    fn held_mb(&self, device: &Device) -> u64 {
        let own = device.provider == self.current.provider && device.index == self.current.device_index;
        self.host.held_mb(device) + if own { self.current.session_mb } else { 0 }
    }

    fn release(&self, device: &Device) {
        self.host.release(device);
    }
}

/// A deck job may run while `current` is paused: its decode failed (it only reports that), or it needs another cache entry
/// (one for the same entry waits for the paused job, which is making it, instead of waiting on its lock).
fn runnable(job: &DeckJob, current: &Current) -> bool {
    job.decode_error.is_some() || matches!(&job.request.input, Input::Decoded(d) if !(d.track_hash == current.track_hash && job.request.model_id == current.model_id))
}

impl JobHost for PoolHost<'_> {
    fn acquire(&mut self, loader: &dyn Loader, candidate: &Candidate, meta: &ModelMeta, weights: &Path) -> Result<(Box<dyn Chunker>, f64), SplitError> {
        let key = key(candidate, meta);
        if let Some(session) = self.pool.borrow_mut().take(&key) {
            self.from_pool.insert(key);
            return Ok((session, 0.0));
        }
        // A deck job needing this device for another model drops the pooled sessions there; a batch only makes room.
        self.pool.borrow_mut().make_room(candidate, &meta.id, meta.min_vram_mb.unwrap_or(0), !self.keep_new);
        let started = Instant::now();
        let session = loader.load(candidate, meta, weights)?;
        Ok((session, started.elapsed().as_secs_f64()))
    }

    fn release(&mut self, candidate: &Candidate, meta: &ModelMeta, session: Box<dyn Chunker>) {
        let key = key(candidate, meta);
        if self.keep_new || self.from_pool.contains(&key) {
            self.pool.borrow_mut().put(key, session, meta.min_vram_mb.unwrap_or(0));
        }
    }

    fn holding(&self) -> &dyn Holding {
        self
    }

    fn waiting(&mut self, current: &Current) -> Option<bool> {
        let idle = |state: &State| state.shutdown || state.deck.is_empty();
        if !self.pauses || idle(&self.shared.lock()) {
            return None;
        }
        self.decode_waiting(current);
        let (any, wanted): (bool, Vec<(String, Option<Provider>)>) = {
            let state = self.shared.lock();
            if idle(&state) {
                return None;
            }
            // Jobs still to decode may turn out runnable, so they count for the session decision.
            let ready: Vec<&DeckJob> = state.deck.iter().filter(|j| runnable(j, current) || (j.decode_error.is_none() && matches!(j.request.input, Input::Path(_)))).collect();
            (state.deck.iter().any(|j| runnable(j, current)), ready.iter().filter(|j| j.decode_error.is_none()).map(|j| (j.request.model_id.clone(), j.request.provider)).collect())
        };
        if !any {
            return None;
        }
        // The paused session is kept only when every waiting deck job that splits would run the same model on the same
        // provider and device (one whose decode failed only reports that). The paused session's VRAM counts as free: it is
        // what the deck job would use.
        let policy = self.shared.engine.policy();
        let holding = WithPaused { host: self, current };
        let kept = wanted.iter().all(|(model_id, provider)| {
            model_id == current.model_id
                && policy.plan_holding(model_id, *provider, &holding, &|| false).ok().and_then(|plan| plan.candidates.into_iter().next()).is_some_and(|c| c.provider == current.provider && c.device.index == current.device_index)
        });
        Some(kept)
    }

    fn run_waiting(&mut self, current: &Current, park: Option<(&Candidate, &ModelMeta, Box<dyn Chunker>)>, kept: bool) {
        if let Some((candidate, meta, session)) = park {
            self.pool.borrow_mut().put(key(candidate, meta), session, meta.min_vram_mb.unwrap_or(0));
        }
        if !kept {
            self.pool.borrow_mut().clear();
        }
        loop {
            self.decode_waiting(current);
            let job = {
                let mut state = self.shared.lock();
                let at = state.deck.iter().position(|j| runnable(j, current));
                at.and_then(|at| state.start_deck(at))
            };
            let Some(job) = job else { return };
            run_deck(self.shared, job, self.pool);
        }
    }

    fn unpark(&mut self, candidate: &Candidate, meta: &ModelMeta) -> Option<Box<dyn Chunker>> {
        let key = key(candidate, meta);
        let session = self.pool.borrow_mut().take(&key)?;
        self.from_pool.insert(key);
        Some(session)
    }
}
