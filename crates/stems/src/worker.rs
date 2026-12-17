//! Child-process side of the benchmark. A host binary calls [`run`] first thing in `main`;
//! it handles `bench-child` and `runtime-info` and returns `None` for any other command line.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bench::{self, run_watched, ChildReport, Fault, WorkerCommand, Watched};
use crate::device;
use crate::error::SplitError;
use crate::registry::Registry;
use crate::types::{ErrorCode, Provider};

const RUNTIME_INFO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize)]
struct RuntimeInfo {
    ort_version: String,
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let command = args.first()?.to_str()?;
    let option = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    match command {
        "runtime-info" => {
            let library = PathBuf::from(option("--runtime")?);
            Some(match crate::runtime::library_version(&library) {
                Ok(ort_version) => print_json(&RuntimeInfo { ort_version }),
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            })
        }
        "bench-child" => {
            let provider: Provider = option("--provider")?.to_str()?.parse().ok()?;
            let index: u32 = option("--device-index")?.to_str()?.parse().ok()?;
            let library = PathBuf::from(option("--runtime")?);
            let models_dir = PathBuf::from(option("--models-dir")?);
            let model = option("--model")?.into_string().ok()?;
            if let Some(fault) = option("--fault").and_then(|f| f.to_str()?.parse::<Fault>().ok()) {
                bench::inject(fault);
            }
            let report = match Registry::open(&models_dir) {
                Ok(registry) => {
                    let device = device::list(provider).into_iter().find(|d| d.index == index);
                    match device {
                        Some(device) => bench::run_child(&registry, &library, &device, &model),
                        None => ChildReport::Error { error_code: ErrorCode::ProviderLoadFailed, reason: format!("{provider} device {index} not found") },
                    }
                }
                Err(e) => ChildReport::Error { error_code: e.code, reason: e.message },
            };
            Some(print_json(&report))
        }
        _ => None,
    }
}

fn print_json(value: &impl Serialize) -> ExitCode {
    match serde_json::to_string(value) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}

/// Version of the runtime library, read by a child process so a broken library cannot crash the caller.
pub fn runtime_info(worker: &WorkerCommand, library: &Path) -> Result<String, SplitError> {
    let args: Vec<OsString> = vec!["runtime-info".into(), "--runtime".into(), library.into()];
    match run_watched(&worker.program, &args, RUNTIME_INFO_TIMEOUT) {
        Watched::Exited { code: Some(0), stdout, .. } => stdout
            .lines()
            .find_map(|l| serde_json::from_str::<RuntimeInfo>(l).ok())
            .map(|i| i.ort_version)
            .ok_or_else(|| SplitError::new(ErrorCode::ProviderLoadFailed, format!("{}: no version reported", library.display()))),
        Watched::Exited { stderr, code, .. } => Err(SplitError::new(ErrorCode::ProviderLoadFailed, format!("{} failed to load (exit {code:?}): {}", library.display(), stderr.trim()))),
        Watched::TimedOut => Err(SplitError::new(ErrorCode::ProviderTimeout, format!("{} did not load within {} s", library.display(), RUNTIME_INFO_TIMEOUT.as_secs()))),
        Watched::Failed(reason) => Err(SplitError::new(ErrorCode::ProviderLoadFailed, reason)),
    }
}
