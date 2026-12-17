//! First-run benchmark (ADR 0004): every (provider, device, model) runs in a child process under a watchdog,
//! and any result other than `ok` blacklists that device until driver, runtime or weights change.
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::device::{self, Device};
use crate::error::SplitError;
use crate::infer::Model;
use crate::registry::Registry;
use crate::types::{BenchFile, BenchResult, BenchStatus, ErrorCode, ModelMeta, Provider};

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// How to start the worker: a host binary that dispatches `bench-child` and `runtime-info` to [`crate::worker::run`].
#[derive(Debug, Clone)]
pub struct WorkerCommand {
    pub program: PathBuf,
}

impl WorkerCommand {
    pub fn current_exe() -> std::io::Result<Self> {
        Ok(Self { program: std::env::current_exe()? })
    }
}

/// Simulated provider misbehaviour for exercising the watchdog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Crash,
    Hang,
}

impl Fault {
    pub fn as_str(self) -> &'static str {
        match self {
            Fault::Crash => "crash",
            Fault::Hang => "hang",
        }
    }
}

impl std::str::FromStr for Fault {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        [Fault::Crash, Fault::Hang].into_iter().find(|f| f.as_str() == s).ok_or_else(|| format!("unknown fault '{s}' (crash or hang)"))
    }
}

/// `<cache>/bench.json`.
pub struct BenchStore {
    path: PathBuf,
}

impl BenchStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> BenchFile {
        fs::read_to_string(&self.path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// The stored result for this device and model, only while driver, runtime and weights are unchanged.
    pub fn find(&self, device: &Device, model_id: &str, ort_version: &str, model_sha256: &str) -> Option<BenchResult> {
        self.load().results.into_iter().find(|r| matches(r, device, model_id) && r.ort_version == ort_version && r.model_sha256 == model_sha256 && r.device.driver_version == device.driver_version)
    }

    pub fn put(&self, result: BenchResult) -> Result<(), SplitError> {
        let mut file = self.load();
        file.results.retain(|r| !(matches(r, &device_of(&result), &result.model_id)));
        file.results.push(result);
        self.write(&file)
    }

    pub fn remove(&self, device: &Device, model_id: &str) -> Result<(), SplitError> {
        let mut file = self.load();
        file.results.retain(|r| !matches(r, device, model_id));
        self.write(&file)
    }

    fn write(&self, file: &BenchFile) -> Result<(), SplitError> {
        let io = |e: &dyn std::fmt::Display| SplitError::cache_io(&self.path.display().to_string(), e);
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| io(&e))?;
        }
        let text = serde_json::to_string_pretty(file).map_err(|e| io(&e))?;
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, text).map_err(|e| io(&e))?;
        fs::rename(&temporary, &self.path).map_err(|e| io(&e))
    }
}

fn device_of(result: &BenchResult) -> Device {
    Device {
        provider: result.provider,
        index: result.device.index.unwrap_or(0),
        name: result.device.name.clone(),
        driver_version: result.device.driver_version.clone(),
        vram_total_mb: result.device.vram_total_mb,
        vram_free_mb: None,
        integrated: result.device.integrated.unwrap_or(false),
    }
}

fn matches(result: &BenchResult, device: &Device, model_id: &str) -> bool {
    result.provider == device.provider && result.device.name == device.name && result.device.index.unwrap_or(0) == device.index && result.model_id == model_id
}

/// What the child prints as its last stdout line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildReport {
    Ok { first_chunk_seconds: f64, steady_chunk_seconds: f64 },
    Error { error_code: ErrorCode, reason: String },
}

pub struct Benchmarker {
    pub worker: WorkerCommand,
    pub runtime_library: PathBuf,
    pub models_dir: PathBuf,
    pub timeout: Duration,
    pub fault: Option<Fault>,
}

impl Benchmarker {
    /// Runs the benchmark of one single model in a child process. Never panics or hangs the caller; failures become results.
    pub fn run(&self, device: &Device, meta: &ModelMeta, ort_version: &str, sha256: &str) -> BenchResult {
        let timeout_seconds = self.timeout.as_secs().max(1);
        let hop = f64::from(meta.default_hop_percent.unwrap_or(75)) / 100.0;
        let step_seconds = meta.chunk_samples.unwrap_or(0) as f64 * hop / f64::from(meta.sample_rate.unwrap_or(44_100));
        let mut result = BenchResult {
            provider: device.provider,
            device: device.bench_device(),
            ort_version: ort_version.to_owned(),
            model_id: meta.id.clone(),
            model_sha256: sha256.to_owned(),
            status: BenchStatus::Ok,
            error_code: None,
            reason: None,
            timeout_seconds,
            first_chunk_seconds: None,
            steady_chunk_seconds: None,
            projected_rtf: None,
            peak_vram_mb: None,
            blacklisted: Some(false),
            measured_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        };
        let watch = (device.provider == Provider::Cuda).then(|| VramWatch::start(device.index));
        let outcome = self.child(device, meta);
        let peak = watch.map(VramWatch::stop);
        match outcome {
            Outcome::Report(ChildReport::Ok { first_chunk_seconds, steady_chunk_seconds }) => {
                result.first_chunk_seconds = Some(first_chunk_seconds);
                result.steady_chunk_seconds = Some(steady_chunk_seconds);
                result.projected_rtf = Some(step_seconds / steady_chunk_seconds);
                result.peak_vram_mb = peak.filter(|p| *p > 0);
            }
            Outcome::Report(ChildReport::Error { error_code, reason }) => fail(&mut result, BenchStatus::Failed, error_code, reason),
            Outcome::Timeout => fail(&mut result, BenchStatus::Timeout, ErrorCode::ProviderTimeout, format!("no result after {timeout_seconds} s; process tree killed")),
            Outcome::Crashed(reason) => fail(&mut result, BenchStatus::Crashed, ErrorCode::ProviderCrashed, reason),
        }
        result
    }

    fn child(&self, device: &Device, meta: &ModelMeta) -> Outcome {
        let mut args: Vec<OsString> = vec!["bench-child".into(), "--provider".into(), device.provider.as_str().into(), "--device-index".into(), device.index.to_string().into()];
        args.extend(["--runtime".into(), self.runtime_library.clone().into(), "--models-dir".into(), self.models_dir.clone().into(), "--model".into(), meta.id.clone().into()]);
        if let Some(fault) = self.fault {
            args.extend(["--fault".into(), fault.as_str().into()]);
        }
        let output = run_watched(&self.worker.program, &args, self.timeout);
        match output {
            Watched::TimedOut => Outcome::Timeout,
            Watched::Failed(reason) => Outcome::Crashed(reason),
            Watched::Exited { code, stdout, stderr } => match stdout.lines().rev().find_map(|l| serde_json::from_str::<ChildReport>(l).ok()) {
                Some(report) if code == Some(0) || matches!(report, ChildReport::Error { .. }) => Outcome::Report(report),
                _ => Outcome::Crashed(match code {
                    Some(code) => format!("worker exited with code {code}{}", tail(&stderr)),
                    None => format!("worker killed by a signal{}", tail(&stderr)),
                }),
            },
        }
    }
}

/// CPU is never blacklisted: its failure is reported but must not be stored.
fn fail(result: &mut BenchResult, status: BenchStatus, code: ErrorCode, reason: String) {
    result.status = status;
    result.error_code = Some(code);
    result.reason = Some(reason);
    result.blacklisted = Some(result.provider != Provider::Cpu);
}

fn tail(stderr: &str) -> String {
    let text = stderr.trim();
    if text.is_empty() {
        return String::new();
    }
    let cut = text.char_indices().rev().nth(199).map_or(0, |(i, _)| i);
    format!(": {}", &text[cut..])
}

enum Outcome {
    Report(ChildReport),
    Timeout,
    Crashed(String),
}

pub(crate) enum Watched {
    Exited { code: Option<i32>, stdout: String, stderr: String },
    TimedOut,
    Failed(String),
}

pub(crate) fn run_watched(program: &Path, args: &[OsString], timeout: Duration) -> Watched {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Watched::Failed(format!("cannot start worker {}: {e}", program.display())),
    };
    let pump = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut stream) = stream {
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes);
                text = String::from_utf8_lossy(&bytes).into_owned();
            }
            text
        })
    };
    let out = pump(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = pump(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= timeout => break None,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Watched::Failed(format!("waiting for worker: {e}")),
        }
    };
    let Some(status) = status else {
        kill_tree(&mut child);
        let _ = child.wait();
        let _ = (out.join(), err.join());
        return Watched::TimedOut;
    };
    Watched::Exited { code: status.code(), stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() }
}

/// Kills the child and everything it started (GPU drivers and helper processes included).
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    #[cfg(unix)]
    {
        // The child leads its own process group, so the negative pid reaches its descendants.
        unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    }
    let _ = child.kill();
}

/// Peak whole-GPU memory growth while a benchmark runs (per-process VRAM is not available on WDDM).
struct VramWatch {
    stop: Arc<AtomicBool>,
    peak: Arc<AtomicU64>,
    base: u64,
    thread: std::thread::JoinHandle<()>,
}

impl VramWatch {
    fn start(index: u32) -> Self {
        let base = device::nvidia_used_mb(index).unwrap_or(0);
        let (stop, peak) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(base)));
        let thread = {
            let (stop, peak) = (stop.clone(), peak.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Some(used) = device::nvidia_used_mb(index) {
                        peak.fetch_max(used, Ordering::Relaxed);
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            })
        };
        Self { stop, peak, base, thread }
    }

    fn stop(self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.thread.join();
        self.peak.load(Ordering::Relaxed).saturating_sub(self.base)
    }
}

/// Makes the `bench-child` worker crash or hang, for the watchdog tests. Runs before anything else in the child, so the
/// outcome does not depend on the machine having the device.
pub fn inject(fault: Fault) -> ! {
    match fault {
        Fault::Crash => std::process::abort(),
        Fault::Hang => loop {
            std::thread::sleep(Duration::from_secs(3600));
        },
    }
}

/// Body of the `bench-child` worker: loads the model and times two chunks. Runs in the child process only.
pub fn run_child(registry: &Registry, runtime_library: &Path, device: &Device, model_id: &str) -> ChildReport {
    let measure = || -> Result<(f64, f64), SplitError> {
        let meta = registry.get(model_id)?;
        let mut model = Model::load(runtime_library, device, meta, &registry.weights_path(meta)?)?;
        let size = model.chunk_samples();
        // Deterministic broadband signal, so no model output is a degenerate silent case.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut noise = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.2
        };
        let piece = [0, 1].map(|_| (0..size).map(|_| noise()).collect::<Vec<f32>>());
        let first = Instant::now();
        model.run_chunk(&piece)?;
        let first = first.elapsed().as_secs_f64();
        let steady = Instant::now();
        model.run_chunk(&piece)?;
        Ok((first, steady.elapsed().as_secs_f64()))
    };
    match measure() {
        Ok((first_chunk_seconds, steady_chunk_seconds)) => ChildReport::Ok { first_chunk_seconds, steady_chunk_seconds },
        Err(e) => ChildReport::Error { error_code: e.code, reason: e.message },
    }
}
