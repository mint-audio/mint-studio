//! Provider selection (ADR 0004): per-OS order, benchmark in a child process, per-device blacklist, CPU last and never blacklisted.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::bench::{BenchStore, Benchmarker, Fault, WorkerCommand};
use crate::device::{self, Device};
use crate::error::SplitError;
use crate::registry::Registry;
use crate::runtime::Packs;
use crate::types::{BenchResult, BenchStatus, ErrorCode, FallbackFrom, ModelMeta, Provider};

/// Model sessions a caller keeps loaded on devices (a queue's session pool): their VRAM counts as free for its next job,
/// and they are dropped before a benchmark child process needs the device.
pub trait Holding {
    fn held_mb(&self, device: &Device) -> u64;
    fn release(&self, device: &Device);
}

/// A caller that holds no sessions.
pub struct HoldsNothing;

impl Holding for HoldsNothing {
    fn held_mb(&self, _: &Device) -> u64 {
        0
    }

    fn release(&self, _: &Device) {}
}

/// What the machine offers; replaceable so the policy can be exercised without GPUs.
pub trait Probe: Send + Sync {
    fn devices(&self, provider: Provider) -> Vec<Device>;
    fn ort_version(&self, library: &std::path::Path) -> Result<String, SplitError>;
}

/// Real devices; the runtime version comes from a short child process so a broken runtime cannot take the app down.
pub struct SystemProbe {
    pub worker: WorkerCommand,
    versions: Mutex<Vec<(PathBuf, String)>>,
}

impl SystemProbe {
    pub fn new(worker: WorkerCommand) -> Self {
        Self { worker, versions: Mutex::new(Vec::new()) }
    }
}

impl Probe for SystemProbe {
    fn devices(&self, provider: Provider) -> Vec<Device> {
        device::list(provider)
    }

    fn ort_version(&self, library: &std::path::Path) -> Result<String, SplitError> {
        let mut known = self.versions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, version)) = known.iter().find(|(p, _)| p == library) {
            return Ok(version.clone());
        }
        let version = crate::worker::runtime_info(&self.worker, library)?;
        known.push((library.to_path_buf(), version.clone()));
        Ok(version)
    }
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub provider: Provider,
    pub device: Device,
    pub library: PathBuf,
    pub ort_version: String,
    /// Benchmark projection for this model, absent for CPU when not measured.
    pub projected_rtf: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Skip {
    pub provider: Provider,
    pub device: Option<String>,
    /// Absent when nothing failed (provider not verified for the model, or slower than CPU).
    pub code: Option<ErrorCode>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub candidates: Vec<Candidate>,
    pub skipped: Vec<Skip>,
}

impl Plan {
    /// The first GPU provider passed over because it failed (a provider the model never supports is not a failure); reported as `fallback_from` in `stems.started`.
    pub fn first_failure(&self) -> Option<FallbackFrom> {
        self.skipped.iter().find_map(|s| s.code.filter(|code| s.provider.is_gpu() && *code != ErrorCode::ModelIncompatible).map(|code| FallbackFrom { provider: s.provider, error_code: code, reason: s.reason.clone() }))
    }
}

pub struct Policy {
    pub registry: Arc<Registry>,
    pub packs: Packs,
    pub store: BenchStore,
    pub probe: Box<dyn Probe>,
    pub worker: WorkerCommand,
    pub models_dir: PathBuf,
    pub timeout: Duration,
    pub fault: Option<(Provider, Fault)>,
}

enum Verdict {
    Usable(Candidate),
    Skipped(Skip),
}

pub fn os_order() -> &'static [Provider] {
    if cfg!(windows) {
        &[Provider::Cuda, Provider::Directml, Provider::Cpu]
    } else if cfg!(target_os = "macos") {
        &[Provider::Coreml, Provider::Cpu]
    } else {
        &[Provider::Cuda, Provider::Cpu]
    }
}

impl Policy {
    /// Ordered candidates for a model; CPU is last unless `requested` names one provider only.
    pub fn plan(&self, model_id: &str, requested: Option<Provider>, cancelled: &dyn Fn() -> bool) -> Result<Plan, SplitError> {
        self.plan_holding(model_id, requested, &HoldsNothing, cancelled)
    }

    /// [`Policy::plan`] for a caller that keeps sessions loaded: their VRAM counts as free, and they are released before a
    /// device is benchmarked.
    pub fn plan_holding(&self, model_id: &str, requested: Option<Provider>, holding: &dyn Holding, cancelled: &dyn Fn() -> bool) -> Result<Plan, SplitError> {
        let stages = self.registry.stages(model_id)?;
        let allowed = self.registry.providers(model_id)?;
        let order: Vec<Provider> = match requested {
            Some(p) => vec![p],
            None => os_order().to_vec(),
        };
        let mut plan = Plan { candidates: Vec::new(), skipped: Vec::new() };
        for provider in order {
            if cancelled() {
                return Err(SplitError::cancelled());
            }
            if !allowed.contains(&provider) {
                plan.skipped.push(Skip { provider, device: None, code: Some(ErrorCode::ModelIncompatible), reason: format!("{model_id} is not verified on {provider}") });
                continue;
            }
            match self.evaluate(provider, model_id, &stages, holding)? {
                Ok(candidate) => plan.candidates.push(candidate),
                Err(skips) => plan.skipped.extend(skips),
            }
        }
        if plan.candidates.is_empty() {
            let why = plan.skipped.iter().map(|s| format!("{}: {}", s.provider, s.reason)).collect::<Vec<_>>().join("; ");
            let code = plan.skipped.iter().find_map(|s| s.code).unwrap_or(ErrorCode::ProviderLoadFailed);
            return Err(SplitError::new(code, format!("no usable provider ({why})")));
        }
        Ok(plan)
    }

    fn evaluate(&self, provider: Provider, model_id: &str, stages: &[&ModelMeta], holding: &dyn Holding) -> Result<Result<Candidate, Vec<Skip>>, SplitError> {
        let skip = |device: Option<&Device>, code, reason: String| Skip { provider, device: device.map(|d| d.name.clone()), code, reason };
        let Some(library) = self.packs.library(provider) else {
            return Ok(Err(vec![skip(None, Some(ErrorCode::ProviderLoadFailed), "no ONNX Runtime pack installed".into())]));
        };
        let ort_version = match self.probe.ort_version(&library) {
            Ok(v) => v,
            Err(e) => return Ok(Err(vec![skip(None, Some(e.code), e.message)])),
        };
        let devices = self.probe.devices(provider);
        if devices.is_empty() {
            return Ok(Err(vec![skip(None, Some(ErrorCode::ProviderLoadFailed), "no device".into())]));
        }
        let mut skips = Vec::new();
        let mut tried_discrete = false;
        for device in devices.iter() {
            let usable_unbenchmarked = provider == Provider::Cpu || (!device.integrated && !tried_discrete);
            if provider.is_gpu() && !device.integrated {
                tried_discrete = true;
            }
            if !usable_unbenchmarked && !self.has_ok(device, stages, &ort_version) {
                skips.push(skip(Some(device), None, "not the default GPU and no passing benchmark".into()));
                continue;
            }
            let needed = stages.iter().filter_map(|m| m.min_vram_mb).max().unwrap_or(0);
            if let Some(available) = device.vram_free_mb.map(|free| free + holding.held_mb(device)).or(device.vram_total_mb).filter(|_| provider.is_gpu()) {
                if available < needed {
                    skips.push(skip(Some(device), Some(ErrorCode::OutOfMemory), format!("{available} MB VRAM available, {model_id} needs {needed} MB")));
                    continue;
                }
            }
            if provider == Provider::Cpu {
                // CPU always works: it is the floor, never benchmarked as a precondition and never blacklisted.
                let projected_rtf = self.cpu_rtf_from_store(device, stages, &ort_version);
                return Ok(Ok(Candidate { provider, device: device.clone(), library, ort_version, projected_rtf }));
            }
            match self.verdict(device, stages, &library, &ort_version, holding)? {
                Verdict::Usable(candidate) => return Ok(Ok(candidate)),
                Verdict::Skipped(s) => skips.push(s),
            }
        }
        Ok(Err(skips))
    }

    fn has_ok(&self, device: &Device, stages: &[&ModelMeta], ort_version: &str) -> bool {
        stages.iter().all(|m| self.stored(device, m, ort_version).is_some_and(|r| r.status == BenchStatus::Ok))
    }

    fn stored(&self, device: &Device, meta: &ModelMeta, ort_version: &str) -> Option<BenchResult> {
        self.store.find(device, &meta.id, ort_version, &self.sha(meta))
    }

    fn sha(&self, meta: &ModelMeta) -> String {
        meta.file.as_ref().map(|f| f.sha256.clone()).unwrap_or_default()
    }

    /// Benchmarks (once) every stage on the device; CPU is measured too so a GPU slower than CPU is skipped.
    fn verdict(&self, device: &Device, stages: &[&ModelMeta], library: &std::path::Path, ort_version: &str, holding: &dyn Holding) -> Result<Verdict, SplitError> {
        let provider = device.provider;
        let mut rtfs = Vec::new();
        for meta in stages {
            if self.stored(device, meta, ort_version).is_none() {
                // The benchmark child needs the device's memory to itself.
                holding.release(device);
            }
            let result = self.benchmark(device, meta, library, ort_version, false)?;
            if result.status != BenchStatus::Ok {
                let code = result.error_code;
                let reason = result.reason.unwrap_or_default();
                let blacklisted = if result.blacklisted == Some(true) { "blacklisted: " } else { "" };
                let status = format!("{:?}", result.status).to_lowercase();
                return Ok(Verdict::Skipped(Skip { provider, device: Some(device.name.clone()), code, reason: format!("{blacklisted}{} {status}: {reason}", meta.id) }));
            }
            rtfs.push(result.projected_rtf.unwrap_or(0.0));
        }
        let projected_rtf = 1.0 / rtfs.iter().map(|r| 1.0 / r.max(f64::MIN_POSITIVE)).sum::<f64>();
        if provider.is_gpu() {
            if let Some(cpu_rtf) = self.cpu_rtf(stages)? {
                if projected_rtf <= cpu_rtf {
                    return Ok(Verdict::Skipped(Skip { provider, device: Some(device.name.clone()), code: None, reason: format!("projected {projected_rtf:.1}x is not faster than CPU {cpu_rtf:.1}x") }));
                }
            }
        }
        Ok(Verdict::Usable(Candidate { provider, device: device.clone(), library: library.to_path_buf(), ort_version: ort_version.to_owned(), projected_rtf: Some(projected_rtf) }))
    }

    fn cpu_rtf_from_store(&self, device: &Device, stages: &[&ModelMeta], ort_version: &str) -> Option<f64> {
        let rtfs: Option<Vec<f64>> = stages.iter().map(|m| self.stored(device, m, ort_version).and_then(|r| r.projected_rtf)).collect();
        rtfs.map(|r| 1.0 / r.iter().map(|x| 1.0 / x).sum::<f64>())
    }

    fn cpu_rtf(&self, stages: &[&ModelMeta]) -> Result<Option<f64>, SplitError> {
        let Some(library) = self.packs.library(Provider::Cpu) else { return Ok(None) };
        let Some(device) = self.probe.devices(Provider::Cpu).into_iter().next() else { return Ok(None) };
        let Ok(version) = self.probe.ort_version(&library) else { return Ok(None) };
        let mut rtfs = Vec::new();
        for meta in stages {
            match self.benchmark(&device, meta, &library, &version, false)? {
                BenchResult { status: BenchStatus::Ok, projected_rtf: Some(rtf), .. } => rtfs.push(rtf),
                _ => return Ok(None),
            }
        }
        Ok(Some(1.0 / rtfs.iter().map(|r| 1.0 / r).sum::<f64>()))
    }

    /// The stored result, or a fresh child-process benchmark when none is valid (or `force`). Verifies the weights first,
    /// because a corrupt file must not blacklist a healthy device.
    pub fn benchmark(&self, device: &Device, meta: &ModelMeta, library: &std::path::Path, ort_version: &str, force: bool) -> Result<BenchResult, SplitError> {
        if !force {
            if let Some(found) = self.stored(device, meta, ort_version) {
                return Ok(found);
            }
        }
        self.registry.verify(&meta.id)?;
        let fault = self.fault.filter(|(p, _)| *p == device.provider).map(|(_, f)| f);
        let bencher = Benchmarker { worker: self.worker.clone(), runtime_library: library.to_path_buf(), models_dir: self.models_dir.clone(), timeout: self.timeout, fault };
        let result = bencher.run(device, meta, ort_version, &self.sha(meta));
        // The schema has no failed CPU result: CPU is never blacklisted, so nothing is stored for it.
        if result.status == BenchStatus::Ok || device.provider != Provider::Cpu {
            self.store.put(result.clone())?;
        }
        Ok(result)
    }

    /// Forgets a stored result so the next request benchmarks again (a real split ran far below the projection).
    pub fn invalidate(&self, candidate: &Candidate, model_id: &str) -> Result<(), SplitError> {
        self.store.remove(&candidate.device, model_id)
    }
}
