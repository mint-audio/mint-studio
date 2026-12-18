//! A split job end to end: decode, content hash, cache, provider plan, GPU lock, split, encode, `done` marker last.
use std::cell::RefCell;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::audio::{self, DecodedTrack, PcmBuffer, Stereo};
use crate::bench::{Fault, WorkerCommand};
use crate::cache::{Begun, Cache};
use crate::device::Device;
use crate::error::SplitError;
use crate::policy::{Candidate, Holding, HoldsNothing, Policy, Probe, SystemProbe};
use crate::registry::Registry;
use crate::runtime::Packs;
use crate::splitter::{CancelToken, Chunker, Host, Loader, OrtLoader, OrtSplitter, SplitControl, Stems};
use crate::types::{AudioFormat, BenchStatus, CacheMeta, ErrorCode, Event, EventKind, FallbackFrom, FirstRun, Layout, ModelMeta, Provider, Selected, Stage, SuspendReason};

pub struct EngineConfig {
    pub cache_dir: PathBuf,
    pub models_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub worker: WorkerCommand,
    pub bench_timeout: Duration,
    pub format: AudioFormat,
    /// Simulated provider misbehaviour in benchmarks.
    pub fault: Option<(Provider, Fault)>,
}

/// What a job splits: a file it decodes and hashes itself, or a track decoded once by [`audio::decode_track`].
#[derive(Debug, Clone)]
pub enum Input {
    Path(PathBuf),
    Decoded(Arc<DecodedTrack>),
}

pub struct JobRequest {
    pub input: Input,
    pub model_id: String,
    /// `None` uses the model's default hop.
    pub hop_percent: Option<u8>,
    /// `None` lets the policy choose.
    pub provider: Option<Provider>,
}

pub struct Engine {
    registry: Arc<Registry>,
    policy: Arc<Policy>,
    loader: Arc<dyn Loader>,
    cache: Cache,
    format: AudioFormat,
}

/// The job a pause point belongs to.
pub(crate) struct Current<'a> {
    pub track_hash: &'a str,
    pub model_id: &'a str,
    pub provider: Provider,
    pub device_index: u32,
    /// VRAM of the session the job holds at the pause point (0 between stages), which is not in the host's pool.
    pub session_mb: u64,
}

/// Where a job gets its model sessions, and whether it pauses for deck loads (queue jobs of the batch class).
pub(crate) trait JobHost {
    /// A session for the stage, reused when possible, and the seconds spent loading it.
    fn acquire(&mut self, loader: &dyn Loader, candidate: &Candidate, meta: &ModelMeta, weights: &Path) -> Result<(Box<dyn Chunker>, f64), SplitError>;
    fn release(&mut self, candidate: &Candidate, meta: &ModelMeta, session: Box<dyn Chunker>);
    /// The sessions this host keeps loaded, for the provider policy.
    fn holding(&self) -> &dyn Holding;
    /// Deck jobs this job must pause for, as `Some(session_kept)`.
    fn waiting(&mut self, current: &Current) -> Option<bool>;
    /// Runs the waiting deck jobs. With `kept`, the paused job's session is parked in the pool, where a deck job of the same
    /// model and provider uses it; otherwise every pooled session was dropped first.
    fn run_waiting(&mut self, current: &Current, park: Option<(&Candidate, &ModelMeta, Box<dyn Chunker>)>, kept: bool);
    /// The parked session back, if it is still loaded.
    fn unpark(&mut self, candidate: &Candidate, meta: &ModelMeta) -> Option<Box<dyn Chunker>>;
}

/// A job outside a queue: fresh sessions, no pauses.
struct Direct;

impl JobHost for Direct {
    fn acquire(&mut self, loader: &dyn Loader, candidate: &Candidate, meta: &ModelMeta, weights: &Path) -> Result<(Box<dyn Chunker>, f64), SplitError> {
        crate::splitter::Fresh { loader }.acquire(candidate, meta, weights)
    }

    fn release(&mut self, _: &Candidate, _: &ModelMeta, session: Box<dyn Chunker>) {
        drop(session);
    }

    fn holding(&self) -> &dyn Holding {
        &HoldsNothing
    }

    fn waiting(&mut self, _: &Current) -> Option<bool> {
        None
    }

    fn run_waiting(&mut self, _: &Current, _: Option<(&Candidate, &ModelMeta, Box<dyn Chunker>)>, _: bool) {}

    fn unpark(&mut self, _: &Candidate, _: &ModelMeta) -> Option<Box<dyn Chunker>> {
        None
    }
}

/// Adapts a [`JobHost`] to the splitter: at a pause point with deck jobs waiting it emits `stems.suspended`, releases the GPU
/// lock, lets the deck jobs run, takes the lock again and emits `stems.resumed`.
struct Pausing<'a> {
    host: &'a mut dyn JobHost,
    loader: &'a dyn Loader,
    send: &'a dyn Fn(EventKind),
    gpu: &'a mut Option<GpuLock>,
    cache: &'a Cache,
    cancel: &'a CancelToken,
    track_hash: &'a str,
    model_id: &'a str,
}

impl Host for Pausing<'_> {
    fn acquire(&mut self, candidate: &Candidate, meta: &ModelMeta, weights: &Path) -> Result<(Box<dyn Chunker>, f64), SplitError> {
        self.host.acquire(self.loader, candidate, meta, weights)
    }

    fn release(&mut self, candidate: &Candidate, meta: &ModelMeta, session: Box<dyn Chunker>) {
        self.host.release(candidate, meta, session);
    }

    fn boundary(&mut self, candidate: &Candidate, meta: &ModelMeta, session: &mut Option<Box<dyn Chunker>>) -> Result<(), SplitError> {
        let session_mb = if session.is_some() { meta.min_vram_mb.unwrap_or(0) } else { 0 };
        let current = Current { track_hash: self.track_hash, model_id: self.model_id, provider: candidate.provider, device_index: candidate.device.index, session_mb };
        let Some(kept) = self.host.waiting(&current) else { return Ok(()) };
        (self.send)(EventKind::Suspended { reason: SuspendReason::DeckLoad, session_kept: kept });
        self.gpu.take();
        let parked = session.take().filter(|_| kept).map(|s| (candidate, meta, s));
        let had_session = parked.is_some();
        self.host.run_waiting(&current, parked, kept);
        let cancelled = || self.cancel.is_cancelled();
        *self.gpu = GpuLock::acquire(self.cache, candidate, &cancelled)?;
        if had_session {
            *session = self.host.unpark(candidate, meta);
        }
        (self.send)(EventKind::Resumed);
        if cancelled() {
            return Err(SplitError::cancelled());
        }
        Ok(())
    }
}

struct JobIdentity<'a> {
    track_hash: &'a str,
    model_id: &'a str,
    sha: &'a str,
    hop: u8,
}

/// Re-benchmark when a real split runs this many times slower than projected (the GPU is shared with other apps).
const SLOWDOWN_LIMIT: f64 = 2.0;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

impl Engine {
    pub fn new(config: EngineConfig) -> Result<Self, SplitError> {
        let probe = Box::new(SystemProbe::new(config.worker.clone()));
        Self::with_backend(config, probe, Arc::new(OrtLoader))
    }

    /// An engine with another view of the machine's devices and another session loader (e.g. a machine without GPUs or
    /// ONNX Runtime in tests).
    pub fn with_backend(config: EngineConfig, probe: Box<dyn Probe>, loader: Arc<dyn Loader>) -> Result<Self, SplitError> {
        let registry = Arc::new(Registry::open(&config.models_dir)?);
        let cache = Cache::new(&config.cache_dir);
        cache.sweep();
        let policy = Arc::new(Policy {
            registry: registry.clone(),
            packs: Packs::new(&config.runtime_dir),
            store: crate::bench::BenchStore::new(cache.bench_path()),
            probe,
            worker: config.worker,
            models_dir: config.models_dir,
            timeout: config.bench_timeout,
            fault: config.fault,
        });
        Ok(Self { registry, policy, loader, cache, format: config.format })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// Runs one job and emits events, ending with exactly one of done, failed or cancelled.
    pub fn run(&self, job_id: &str, request: &JobRequest, cancel: &CancelToken, emit: &mut dyn FnMut(Event)) -> Result<CacheMeta, SplitError> {
        self.run_job(job_id, request, cancel, emit, &mut Direct).map(|(meta, _)| meta)
    }

    /// [`Engine::run`] with sessions and pause points from `host`; also says whether the entry was already cached.
    pub(crate) fn run_job(&self, job_id: &str, request: &JobRequest, cancel: &CancelToken, emit: &mut dyn FnMut(Event), host: &mut dyn JobHost) -> Result<(CacheMeta, bool), SplitError> {
        let sink = RefCell::new(emit);
        let send = |kind: EventKind| (sink.borrow_mut())(Event { job_id: job_id.to_owned(), kind });
        let result = self.run_inner(request, cancel, &send, host);
        match &result {
            Ok((meta, cached)) => send(EventKind::Done { track_hash: meta.track_hash.clone(), model_id: meta.model_id.clone(), cached: *cached, rtf: (!cached).then_some(meta.rtf) }),
            Err(e) if e.code == ErrorCode::Cancelled => send(EventKind::Cancelled),
            Err(e) => send(EventKind::Failed { error_code: e.code, message: e.message.clone() }),
        }
        result
    }

    fn run_inner(&self, request: &JobRequest, cancel: &CancelToken, send: &dyn Fn(EventKind), host: &mut dyn JobHost) -> Result<(CacheMeta, bool), SplitError> {
        let cancelled = || cancel.is_cancelled();
        let check = || if cancelled() { Err(SplitError::cancelled()) } else { Ok(()) };
        let splitter = OrtSplitter::new(self.registry.clone(), self.policy.clone(), self.loader.clone(), &request.model_id)?;
        let sha = self.registry.sha256(&request.model_id)?;
        let hop = request.hop_percent.unwrap_or(splitter.default_hop_percent()?);
        if !matches!(hop, 50 | 75 | 100) {
            return Err(SplitError::new(ErrorCode::ModelIncompatible, "hop must be 50, 75 or 100"));
        }

        let decoded = match &request.input {
            Input::Path(path) => audio::decode_track(path)?,
            Input::Decoded(decoded) => decoded.clone(),
        };
        let (pcm, track_hash) = (&decoded.pcm, &decoded.track_hash);
        check()?;
        let started_cached = |meta: &CacheMeta| {
            send(EventKind::Started { track_hash: meta.track_hash.clone(), model_id: meta.model_id.clone(), provider: meta.provider, device: meta.device.clone(), fallback_from: None });
        };
        if let Some(meta) = self.cache.lookup(track_hash, &request.model_id) {
            started_cached(&meta);
            return Ok((meta, true));
        }

        self.registry.verify(&request.model_id)?;
        let entry = match self.cache.begin(track_hash, &request.model_id, &cancelled)? {
            Begun::Done(meta) => {
                started_cached(&meta);
                return Ok((meta, true));
            }
            Begun::Fresh(entry) => entry,
        };
        let plan = self.policy.plan_holding(&request.model_id, request.provider, host.holding(), &cancelled)?;
        let mut fallback = plan.first_failure();

        let progress = Throttle::new(send);
        let control = SplitControl { progress: Box::new(|stage, fraction| progress.emit(stage, f64::from(fraction), None)), cancel: cancel.clone() };
        let mut last_error = None;
        for candidate in &plan.candidates {
            check()?;
            send(EventKind::Started { track_hash: track_hash.clone(), model_id: request.model_id.clone(), provider: candidate.provider, device: candidate.device.name.clone(), fallback_from: fallback.clone() });
            let mut gpu = GpuLock::acquire(&self.cache, candidate, &cancelled)?;
            let mut pausing = Pausing { host: &mut *host, loader: self.loader.as_ref(), send, gpu: &mut gpu, cache: &self.cache, cancel, track_hash, model_id: &request.model_id };
            let outcome = splitter.run_candidate(candidate, pcm, hop, &control, &mut pausing);
            match outcome {
                Ok(stems) => {
                    // Encoding is CPU work: the GPU is free for the next split, and waiting deck jobs run before it.
                    drop(gpu);
                    self.check_projection(candidate, &request.model_id, pcm.duration_seconds(), stems.info.split_seconds);
                    let current = Current { track_hash, model_id: &request.model_id, provider: candidate.provider, device_index: candidate.device.index, session_mb: 0 };
                    if let Some(kept) = host.waiting(&current) {
                        send(EventKind::Suspended { reason: SuspendReason::DeckLoad, session_kept: kept });
                        host.run_waiting(&current, None, kept);
                        send(EventKind::Resumed);
                        check()?;
                    }
                    let meta = self.write(&entry, &stems, pcm, &JobIdentity { track_hash, model_id: &request.model_id, sha: &sha, hop }, &progress)?;
                    entry.finish(&meta)?;
                    return Ok((meta, false));
                }
                Err(e) if e.code == ErrorCode::Cancelled => return Err(e),
                Err(e) => {
                    if candidate.provider.is_gpu() {
                        fallback = Some(FallbackFrom { provider: candidate.provider, error_code: e.code, reason: e.message.clone() });
                    }
                    last_error = Some(e);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| SplitError::new(ErrorCode::ProviderLoadFailed, "no provider")))
    }

    fn check_projection(&self, candidate: &Candidate, model_id: &str, duration: f64, split_seconds: f64) {
        let Some(projected) = candidate.projected_rtf else { return };
        if candidate.provider.is_gpu() && duration / split_seconds * SLOWDOWN_LIMIT < projected {
            if let Ok(stages) = self.registry.stages(model_id) {
                for meta in stages {
                    // Best effort: a stale result only costs a re-benchmark that did not happen.
                    let _ = self.policy.invalidate(candidate, &meta.id);
                }
            }
        }
    }

    fn write(&self, entry: &crate::cache::Entry, stems: &Stems, pcm: &PcmBuffer, job: &JobIdentity, progress: &Throttle) -> Result<CacheMeta, SplitError> {
        let extension = self.format.extension();
        let parts: [(&str, &Stereo); 4] = [("voice", &stems.voice), ("drums", &stems.drums), ("bass", &stems.bass), ("rest", &stems.rest)];
        progress.emit(Stage::Encode, 0.0, None);
        std::thread::scope(|scope| {
            let jobs: Vec<_> = parts
                .iter()
                .map(|(name, audio)| {
                    let path = entry.dir().join(format!("{name}.{extension}"));
                    scope.spawn(move || audio::write_stereo(&path, audio, stems.sample_rate, self.format))
                })
                .collect();
            jobs.into_iter().try_for_each(|job| job.join().unwrap_or_else(|_| Err(SplitError::cache_io("encode", "encoder panicked"))))
        })?;
        progress.emit(Stage::Encode, 1.0, None);
        let duration = pcm.duration_seconds();
        Ok(CacheMeta {
            schema_version: 1,
            track_hash: job.track_hash.to_owned(),
            model_id: job.model_id.to_owned(),
            model_version: self.registry.get(job.model_id).ok().map(|m| m.version.clone()),
            model_sha256: job.sha.to_owned(),
            layout: Layout::StereoPerStem,
            format: self.format,
            files: parts.iter().map(|(name, _)| format!("{name}.{extension}")).collect(),
            decode_sample_rate: pcm.sample_rate,
            sample_rate: stems.sample_rate,
            duration_seconds: duration,
            provider: stems.info.provider,
            device: stems.info.device.clone(),
            ort_version: stems.info.ort_version.clone(),
            hop_percent: job.hop,
            split_seconds: stems.info.split_seconds,
            rtf: duration / stems.info.split_seconds,
            created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        })
    }
}

/// At most 10 progress events a second, monotonic within a stage, with an ETA from the elapsed time.
struct Throttle<'a> {
    send: &'a dyn Fn(EventKind),
    state: RefCell<ThrottleState>,
}

struct ThrottleState {
    started: Instant,
    last: Option<(Instant, Stage, f64)>,
}

impl<'a> Throttle<'a> {
    fn new(send: &'a dyn Fn(EventKind)) -> Self {
        Self { send, state: RefCell::new(ThrottleState { started: Instant::now(), last: None }) }
    }

    fn emit(&self, stage: Stage, fraction: f64, eta: Option<f64>) {
        let mut state = self.state.borrow_mut();
        let fraction = fraction.clamp(0.0, 1.0);
        let now = Instant::now();
        if let Some((at, last_stage, last_fraction)) = state.last {
            let edge = fraction >= 1.0 || fraction == 0.0;
            if last_stage == stage && (fraction < last_fraction || (!edge && now.duration_since(at) < PROGRESS_INTERVAL)) {
                return;
            }
        }
        if stage == Stage::Split && state.last.is_none_or(|(_, s, _)| s != Stage::Split) {
            state.started = now;
        }
        let eta = eta.or_else(|| (stage == Stage::Split && fraction > 0.0).then(|| now.duration_since(state.started).as_secs_f64() * (1.0 - fraction) / fraction));
        state.last = Some((now, stage, fraction));
        drop(state);
        (self.send)(EventKind::Progress { stage, fraction, eta_seconds: eta });
    }
}

/// `<cache>/gpu-<index>.lock`, held for the whole job so one split runs per GPU, also across processes. `None` on CPU.
struct GpuLock {
    _held: File,
}

impl GpuLock {
    fn acquire(cache: &Cache, candidate: &Candidate, cancelled: &dyn Fn() -> bool) -> Result<Option<Self>, SplitError> {
        if !candidate.provider.is_gpu() {
            return Ok(None);
        }
        let path = cache.gpu_lock_path(candidate.device.index);
        let io = |e: &dyn std::fmt::Display| SplitError::cache_io(&path.display().to_string(), e);
        fs::create_dir_all(cache.root()).map_err(|e| io(&e))?;
        let file = File::options().create(true).write(true).truncate(false).open(&path).map_err(|e| io(&e))?;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(Self { _held: file })),
                Err(TryLockError::WouldBlock) => {
                    if cancelled() {
                        return Err(SplitError::cancelled());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(TryLockError::Error(e)) => return Err(io(&e)),
            }
        }
    }
}

pub fn describe(device: &Device) -> String {
    format!("{} ({})", device.name, device.provider)
}

/// Benchmarks a model on every provider of this OS (or only `provider`) that has a runtime pack; stored results are reused unless `force`.
pub fn benchmark_all(engine: &Engine, model_id: &str, provider: Option<Provider>, force: bool, cancelled: &dyn Fn() -> bool) -> Result<Vec<(crate::types::BenchResult, String)>, SplitError> {
    let policy = engine.policy();
    let stages = engine.registry().stages(model_id)?;
    let mut out = Vec::new();
    for p in provider.map_or_else(|| crate::policy::os_order().to_vec(), |p| vec![p]) {
        let Some(library) = policy.packs.library(p) else { continue };
        let version = policy.probe.ort_version(&library)?;
        let allowed = engine.registry().providers(model_id)?;
        if !allowed.contains(&p) {
            continue;
        }
        for device in policy.probe.devices(p).into_iter().filter(|d| p == Provider::Cpu || !d.integrated || provider.is_some()) {
            for meta in &stages {
                if cancelled() {
                    return Err(SplitError::cancelled());
                }
                let result = policy.benchmark(&device, meta, &library, &version, force)?;
                let ok = result.status == BenchStatus::Ok;
                out.push((result, describe(&device)));
                if !ok {
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// First-run benchmark for the UI: benchmarks the model on every provider of this OS (stored results are reused), then returns
/// the provider and device a split would use, why a GPU was passed over, and every measurement. Needs the model installed.
pub fn first_run(engine: &Engine, model_id: &str, cancel: &CancelToken) -> Result<FirstRun, SplitError> {
    let started = Instant::now();
    let cancelled = || cancel.is_cancelled();
    engine.registry().verify(model_id)?;
    let results = benchmark_all(engine, model_id, None, false, &cancelled)?.into_iter().map(|(result, _)| result).collect();
    let plan = engine.policy().plan(model_id, None, &cancelled)?;
    let chosen = plan.candidates.first().ok_or_else(|| SplitError::new(ErrorCode::ProviderLoadFailed, "no usable provider"))?;
    Ok(FirstRun {
        schema_version: 1,
        model_id: model_id.to_owned(),
        selected: Selected { provider: chosen.provider, device: chosen.device.name.clone(), projected_rtf: chosen.projected_rtf },
        fallback_from: plan.first_failure(),
        results,
        seconds: started.elapsed().as_secs_f64(),
    })
}
