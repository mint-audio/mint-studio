//! ONNX Runtime sessions for other crates (e.g. beat and key analysis), from the installed runtime packs with the provider
//! order, per-device evidence and CPU floor of ADR 0004. There is one runtime per process: once a pack is loaded, every
//! session uses it.
use std::path::Path;

use ort::ep::{cuda::ConvAlgorithmSearch, CoreML, DirectML, CUDA};
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};
use ort::session::Session;

use crate::bench::BenchStore;
use crate::device::{self, cpu_threads, Device};
use crate::error::SplitError;
use crate::infer::ort_failure;
use crate::policy::os_order;
use crate::runtime::{self, Packs};
use crate::types::{BenchStatus, ErrorCode, FallbackFrom, Provider};

pub struct SessionRequest<'a> {
    /// `<app_data>/runtime`, where the provisioner installs the packs.
    pub runtime_dir: &'a Path,
    /// `<cache>/bench.json` of the stems engine: a GPU is used only after it passed a child-process benchmark there with
    /// the same driver and runtime, so a provider that crashes or hangs the device never runs in the caller's process.
    pub bench_path: &'a Path,
    pub model: &'a Path,
    /// Providers the model is verified on; CPU is always tried last whether listed or not.
    pub providers: &'a [Provider],
}

pub struct OrtSession {
    pub session: Session,
    pub provider: Provider,
    pub device: String,
    pub ort_version: String,
    /// The first GPU passed over because it failed, as in `stems.started`.
    pub fallback_from: Option<FallbackFrom>,
}

/// Opens `request.model` on the first usable provider in the OS order (Windows CUDA, DirectML; Linux CUDA; macOS CoreML),
/// then CPU. A GPU without a passing benchmark is skipped silently; one whose session fails is reported in `fallback_from`.
/// Fails only when no runtime pack is installed or CPU itself cannot open the model.
pub fn open(request: &SessionRequest) -> Result<OrtSession, SplitError> {
    let packs = Packs::new(request.runtime_dir);
    let store = BenchStore::new(request.bench_path.to_path_buf());
    let mut fallback_from = None;
    for provider in os_order().iter().copied().filter(|p| p.is_gpu() && request.providers.contains(p)) {
        let Some(library) = packs.library(provider) else { continue };
        if runtime::loaded().is_some_and(|loaded| loaded != library) {
            continue;
        }
        let Ok(ort_version) = runtime::library_version(&library) else { continue };
        let Some(device) = benchmarked_device(&store, provider, &ort_version) else { continue };
        match commit(&library, &device, request.model) {
            Ok(session) => return Ok(OrtSession { session, provider, device: device.name, ort_version, fallback_from }),
            Err(e) => {
                fallback_from.get_or_insert(FallbackFrom { provider, error_code: e.code, reason: e.message });
            }
        }
    }
    let library = packs.library(Provider::Cpu).ok_or_else(|| SplitError::new(ErrorCode::ProviderLoadFailed, format!("no ONNX Runtime pack installed in {}", request.runtime_dir.display())))?;
    let device = device::cpu_device();
    let session = commit(&library, &device, request.model)?;
    let ort_version = runtime::library_version(&library)?;
    Ok(OrtSession { session, provider: Provider::Cpu, device: device.name, ort_version, fallback_from })
}

/// The first discrete device of `provider` with a passing, current benchmark and no blacklisted one.
fn benchmarked_device(store: &BenchStore, provider: Provider, ort_version: &str) -> Option<Device> {
    let results = store.load().results;
    device::list(provider).into_iter().filter(|d| !d.integrated).find(|d| {
        let current: Vec<_> = results
            .iter()
            .filter(|r| r.provider == provider && r.device.name == d.name && r.device.index.unwrap_or(0) == d.index && r.device.driver_version == d.driver_version && r.ort_version == ort_version)
            .collect();
        current.iter().any(|r| r.status == BenchStatus::Ok) && !current.iter().any(|r| r.blacklisted == Some(true))
    })
}

fn commit(library: &Path, device: &Device, model: &Path) -> Result<Session, SplitError> {
    builder(library, device)?.commit_from_file(model).map_err(|e| ort_failure(&model.display().to_string(), e))
}

/// A session builder for `device` with the provider options of ADR 0004, after loading the process runtime from `library`.
pub(crate) fn builder(library: &Path, device: &Device) -> Result<SessionBuilder, SplitError> {
    let environment = runtime::load(library)?;
    let builder = Session::builder(&environment).map_err(|e| ort_failure("session", e))?.with_optimization_level(GraphOptimizationLevel::Level3).map_err(|e| ort_failure("session", e))?;
    Ok(match device.provider {
        Provider::Cuda => builder
            .with_execution_providers([CUDA::default().with_device_id(device.index as i32).with_conv1d_pad_to_nc1d(true).with_conv_algorithm_search(ConvAlgorithmSearch::Heuristic).build().error_on_failure()])
            .map_err(|e| ort_failure("cuda", e))?,
        Provider::Directml => builder
            .with_memory_pattern(false)
            .and_then(|b| b.with_parallel_execution(false))
            .and_then(|b| b.with_execution_providers([DirectML::default().with_device_id(device.index as i32).build().error_on_failure()]))
            .map_err(|e| ort_failure("directml", e))?,
        Provider::Coreml => builder.with_execution_providers([CoreML::default().build().error_on_failure()]).map_err(|e| ort_failure("coreml", e))?,
        Provider::Cpu => builder.with_intra_threads(cpu_threads()).map_err(|e| ort_failure("cpu", e))?,
    })
}
