use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use mint_studio_stems::bench::{Fault, WorkerCommand, DEFAULT_TIMEOUT};
use mint_studio_stems::engine::{benchmark_all, first_run, Engine, EngineConfig, JobRequest};
use mint_studio_stems::provision::{read_sources, DataDirs, InstallOptions, Provisioner};
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{AudioFormat, BenchStatus, EventKind, Provider, ProvisionEventKind};

#[derive(Parser)]
#[command(name = "stems-cli", about = "Split a track into stems, or benchmark the execution providers")]
struct Cli {
    /// App data directory: defaults --cache, --models-dir and --runtime-dir to <data>/cache, <data>/models and <data>/runtime.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// A stem-sources file with the locations of model weights and runtime packs.
    #[arg(long, global = true)]
    sources: Option<PathBuf>,
    /// Cache directory (stems/, bench.json, GPU locks).
    #[arg(long, global = true)]
    cache: Option<PathBuf>,
    /// Directory with the model weights and optional model plugin JSON files.
    #[arg(long, global = true)]
    models_dir: Option<PathBuf>,
    /// Directory with one ONNX Runtime pack per provider: cuda/, directml/, coreml/, cpu/.
    #[arg(long, global = true)]
    runtime_dir: Option<PathBuf>,
    /// Benchmark timeout in seconds.
    #[arg(long, global = true, default_value_t = DEFAULT_TIMEOUT.as_secs())]
    bench_timeout: u64,
    /// Simulate a provider fault in its benchmark child: <provider>=<crash|hang>.
    #[arg(long, global = true, value_parser = parse_fault)]
    fault: Option<(Provider, Fault)>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Split a file into voice, drums, bass and rest.
    Split {
        file: PathBuf,
        #[arg(long, default_value = "htdemucs")]
        model: String,
        /// Overlap hop: 50 (best), 75 (default), 100 (fast).
        #[arg(long)]
        hop: Option<u8>,
        /// Force one provider instead of the policy.
        #[arg(long)]
        provider: Option<Provider>,
        #[arg(long, default_value = "flac")]
        format: String,
        /// Cancel the job after this many seconds.
        #[arg(long)]
        cancel_after: Option<f64>,
    },
    /// Benchmark every provider for a model (results are stored in <cache>/bench.json).
    Bench {
        #[arg(long, default_value = "htdemucs")]
        model: String,
        #[arg(long)]
        provider: Option<Provider>,
        /// Ignore stored results, blacklist included.
        #[arg(long)]
        force: bool,
    },
    /// First-run benchmark: what a split of the model would use, as stem-first-run JSON.
    FirstRun {
        #[arg(long, default_value = "htdemucs")]
        model: String,
    },
    /// What is installed and missing, as stem-provision-status JSON.
    Status,
    /// Installs what the model needs on this machine (weights and a runtime pack).
    Setup {
        #[arg(long, default_value = "htdemucs")]
        model: String,
        /// Also install the beat and key analysis models.
        #[arg(long)]
        analysis: bool,
        /// The user accepts models whose license is not verified.
        #[arg(long)]
        accept_unverified_license: bool,
        /// Cancel each install after this many seconds.
        #[arg(long)]
        cancel_after: Option<f64>,
    },
}

fn parse_fault(text: &str) -> Result<(Provider, Fault), String> {
    let (provider, fault) = text.split_once('=').ok_or("expected <provider>=<crash|hang>")?;
    Ok((provider.parse()?, fault.parse()?))
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Some(code) = mint_studio_stems::worker::run(&args) {
        return code;
    }
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default();
    let data = cli.data_dir.as_ref().map(|d| DataDirs::under(d));
    let models_dir = cli.models_dir.or_else(|| data.as_ref().map(|d| d.models.clone())).unwrap_or_else(|| exe_dir.join("models"));
    let runtime_dir = cli.runtime_dir.or_else(|| data.as_ref().map(|d| d.runtime.clone())).unwrap_or_else(|| exe_dir.join("runtime"));
    let sources = cli.sources.as_deref().map(read_sources).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
    match &cli.command {
        Command::Status => {
            let provisioner = Provisioner::new(DataDirs { models: models_dir, runtime: runtime_dir }, sources).map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&provisioner.status()).map_err(|e| e.to_string())?);
            return Ok(ExitCode::SUCCESS);
        }
        Command::Setup { model, analysis, accept_unverified_license, cancel_after } => {
            let provisioner = Provisioner::new(DataDirs { models: models_dir, runtime: runtime_dir }, sources).map_err(|e| e.to_string())?;
            return setup(&provisioner, model, *analysis, InstallOptions { accept_unverified_license: *accept_unverified_license }, *cancel_after);
        }
        _ => {}
    }
    let format = match &cli.command {
        Command::Split { format, .. } => match format.as_str() {
            "flac" => AudioFormat::Flac,
            "wav" => AudioFormat::Wav,
            other => return Err(format!("unknown format '{other}' (flac or wav)")),
        },
        _ => AudioFormat::Flac,
    };
    let engine = Engine::new(EngineConfig {
        cache_dir: cli.cache.or_else(|| cli.data_dir.map(|d| d.join("cache"))).ok_or("--cache <dir> or --data-dir <dir> is required")?,
        models_dir,
        runtime_dir,
        worker: WorkerCommand::current_exe().map_err(|e| e.to_string())?,
        bench_timeout: Duration::from_secs(cli.bench_timeout),
        format,
        fault: cli.fault,
    })
    .map_err(|e| e.to_string())?;

    match cli.command {
        Command::Bench { model, provider, force } => {
            let results = benchmark_all(&engine, &model, provider, force, &|| false).map_err(|e| e.to_string())?;
            if results.is_empty() {
                return Err("no runtime pack found for any provider".into());
            }
            for (r, device) in &results {
                match r.status {
                    BenchStatus::Ok => println!(
                        "{:<9} {:<30} {:<18} ok       first {:.2}s steady {:.2}s projected {:.1}x real time{}",
                        r.provider,
                        device,
                        r.model_id,
                        r.first_chunk_seconds.unwrap_or(0.0),
                        r.steady_chunk_seconds.unwrap_or(0.0),
                        r.projected_rtf.unwrap_or(0.0),
                        r.peak_vram_mb.map(|v| format!(", {v} MB VRAM")).unwrap_or_default()
                    ),
                    status => println!("{:<9} {:<30} {:<18} {:<8} {}: {}{}", r.provider, device, r.model_id, format!("{status:?}").to_lowercase(), r.error_code.map(|c| c.to_string()).unwrap_or_default(), r.reason.clone().unwrap_or_default(), if r.blacklisted == Some(true) { " [blacklisted]" } else { "" }),
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::FirstRun { model } => {
            let result = first_run(&engine, &model, &CancelToken::default()).map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
        Command::Status | Command::Setup { .. } => unreachable!("handled before the engine starts"),
        Command::Split { file, model, hop, provider, cancel_after, .. } => {
            let cancel = cancel_later(cancel_after);
            let handler = cancel.clone();
            ctrlc::set_handler(move || handler.cancel()).map_err(|e| e.to_string())?;
            let started = Instant::now();
            let mut last_stage = None;
            let result = engine.run("cli", &JobRequest { input: file, model_id: model, hop_percent: hop, provider }, &cancel, &mut |event| match event.kind {
                EventKind::Started { provider, device, fallback_from, .. } => {
                    println!("accelerating on {provider} / {device}");
                    if let Some(f) = fallback_from {
                        println!("  fell back from {}: {} ({})", f.provider, f.reason, f.error_code);
                    }
                }
                EventKind::Progress { stage, fraction, eta_seconds } => {
                    if last_stage != Some(stage) || fraction >= 1.0 || (fraction * 20.0).floor() != ((fraction - 0.01) * 20.0).floor() {
                        println!("  {stage:?} {:>3.0}%{}", fraction * 100.0, eta_seconds.map(|e| format!(" (eta {e:.1}s)")).unwrap_or_default());
                    }
                    last_stage = Some(stage);
                }
                EventKind::Done { cached, .. } => println!("done{}", if cached { " (cache hit)" } else { "" }),
                EventKind::Failed { error_code, message } => println!("failed: {error_code}: {message}"),
                EventKind::Cancelled => println!("cancelled"),
            });
            let wall = started.elapsed().as_secs_f64();
            match result {
                Ok(meta) => {
                    println!(
                        "stems: {}/stems/{}/{}  provider {} device {} ort {} | {:.0} s audio, split {:.1}s ({:.1}x real time), total {:.1}s",
                        engine.cache().root().display(),
                        meta.track_hash,
                        meta.model_id,
                        meta.provider,
                        meta.device,
                        meta.ort_version,
                        meta.duration_seconds,
                        meta.split_seconds,
                        meta.rtf,
                        wall
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(_) => Ok(ExitCode::FAILURE),
            }
        }
    }
}

fn cancel_later(seconds: Option<f64>) -> CancelToken {
    let cancel = CancelToken::default();
    if let Some(seconds) = seconds {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(seconds));
            cancel.cancel();
        });
    }
    cancel
}

/// What the UI does on first use: ask what the model (and, with `analysis`, beat and key analysis) needs here, then install each asset.
fn setup(provisioner: &Provisioner, model: &str, analysis: bool, options: InstallOptions, cancel_after: Option<f64>) -> Result<ExitCode, String> {
    let mut required = provisioner.required(model).map_err(|e| e.to_string())?;
    if analysis {
        for asset in provisioner.required_analysis() {
            if !required.contains(&asset) {
                required.push(asset);
            }
        }
    }
    if required.is_empty() {
        println!("{model}: nothing to install");
    }
    for asset in required {
        let cancel = cancel_later(cancel_after);
        let started = Instant::now();
        let mut last_tenth = None;
        let result = provisioner.install("cli", &asset, options, &cancel, &mut |event| match event.kind {
            ProvisionEventKind::Started { asset, total_bytes, resumed_bytes } => println!("{asset}: {:.1} MB, {:.1} MB already downloaded", total_bytes as f64 / 1e6, resumed_bytes as f64 / 1e6),
            ProvisionEventKind::Progress { stage, fraction, .. } => {
                let tenth = (fraction * 10.0).floor() as u32;
                if last_tenth != Some((stage, tenth)) {
                    println!("  {stage:?} {:>3.0}%", fraction * 100.0);
                    last_tenth = Some((stage, tenth));
                }
            }
            ProvisionEventKind::Done { asset, already_installed } => println!("{asset}: {} in {:.1}s", if already_installed { "already installed" } else { "installed" }, started.elapsed().as_secs_f64()),
            ProvisionEventKind::Failed { asset, error_code, message } => println!("{asset}: failed: {error_code}: {message}"),
            ProvisionEventKind::Cancelled { asset } => println!("{asset}: cancelled"),
        });
        if result.is_err() {
            return Ok(ExitCode::FAILURE);
        }
    }
    Ok(ExitCode::SUCCESS)
}
