use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use mint_studio_stems::bench::{Fault, WorkerCommand, DEFAULT_TIMEOUT};
use mint_studio_stems::engine::{benchmark_all, first_run, Engine, EngineConfig, Input, JobRequest};
use mint_studio_stems::provision::{DataDirs, InstallOptions, PlanRequest, Provisioner};
use mint_studio_stems::queue::Queue;
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{Asset, AudioFormat, BatchEventKind, BatchItem, BatchRequest, BenchStatus, Event, EventKind, Provider, ProvisionEvent, ProvisionEventKind, Sources, StepState};

#[derive(Parser)]
#[command(name = "stems-cli", about = "Split a track into stems, or benchmark the execution providers")]
struct Cli {
    /// App data directory: defaults --cache, --models-dir and --runtime-dir to <data>/cache, <data>/models and <data>/runtime.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// A stem-sources file with the locations of model weights and runtime packs, merged over the built-in sources.
    #[arg(long, global = true)]
    sources: Option<PathBuf>,
    /// Cache directory (stems/, bench.json, GPU locks); defaults to <data>/cache.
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
    /// Split many files in one batch below deck priority, reusing loaded sessions across items.
    Batch {
        files: Vec<PathBuf>,
        #[arg(long, default_value = "htdemucs")]
        model: String,
        #[arg(long)]
        hop: Option<u8>,
        /// A stem-batch-request file instead of files on the command line.
        #[arg(long, conflicts_with = "files")]
        request: Option<PathBuf>,
    },
    /// What is installed and missing, as stem-provision-status JSON.
    Status,
    /// What setup recommends on this machine, as stem-setup-plan JSON.
    Plan {
        #[arg(long)]
        model: Option<String>,
        /// Include the beat and key analysis models.
        #[arg(long)]
        analysis: bool,
    },
    /// Follows the setup plan: installs every step in order (weights, runtime pack, analysis models with --analysis).
    Setup {
        #[arg(long, default_value = "htdemucs")]
        model: String,
        /// Also install the beat and key analysis models.
        #[arg(long)]
        analysis: bool,
        /// The user accepts models whose license is not verified; recorded in <data>/consent.json.
        #[arg(long)]
        accept_unverified_license: bool,
        /// Cancel each install after this many seconds.
        #[arg(long)]
        cancel_after: Option<f64>,
    },
    /// Shows the stored licence consent of an asset, or records it with --accept.
    Consent {
        #[command(flatten)]
        asset: AssetArg,
        #[arg(long)]
        accept: bool,
    },
    /// Places weights chosen by hand after checking them against the pinned sha256.
    ImportFile {
        #[command(flatten)]
        asset: AssetArg,
        file: PathBuf,
    },
    /// Installs a runtime pack folder chosen by hand; without --confirm it prints the pack.json sha256 to confirm.
    ImportPack {
        /// Pack id, e.g. cuda-windows.
        #[arg(long)]
        pack: String,
        dir: PathBuf,
        /// The sha256 of the folder's pack.json, as printed without --confirm.
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Deletes the resumable downloads of an asset.
    Discard {
        #[command(flatten)]
        asset: AssetArg,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct AssetArg {
    /// A stem model id.
    #[arg(long = "model")]
    model: Option<String>,
    /// An analysis model id.
    #[arg(long = "analysis-model")]
    analysis_model: Option<String>,
    /// A runtime pack id.
    #[arg(long = "pack")]
    pack: Option<String>,
}

impl AssetArg {
    fn asset(&self) -> Asset {
        match (&self.model, &self.analysis_model, &self.pack) {
            (Some(id), _, _) => Asset::model(id),
            (_, Some(id), _) => Asset::analysis_model(id),
            (_, _, Some(id)) => Asset::runtime_pack(id),
            (None, None, None) => unreachable!("clap requires one of --model, --analysis-model, --pack"),
        }
    }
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
    let base = DataDirs::under(cli.data_dir.as_deref().unwrap_or(&exe_dir));
    let dirs = DataDirs { models: cli.models_dir.clone().unwrap_or(base.models), runtime: cli.runtime_dir.clone().unwrap_or(base.runtime), cache: cli.cache.clone().unwrap_or(base.cache), consent: base.consent };
    let provisioner = || -> Result<Provisioner, String> {
        let sources = Sources::effective(cli.sources.as_deref()).map_err(|e| e.to_string())?;
        Provisioner::new(dirs.clone(), sources).map_err(|e| e.to_string())
    };
    match &cli.command {
        Command::Status => return json(&provisioner()?.status()),
        Command::Plan { model, analysis } => return json(&provisioner()?.plan(&PlanRequest { model_id: model.as_deref(), analysis: *analysis }).map_err(|e| e.to_string())?),
        Command::Setup { model, analysis, accept_unverified_license, cancel_after } => return setup(&provisioner()?, model, *analysis, *accept_unverified_license, *cancel_after),
        Command::Consent { asset, accept } => {
            let p = provisioner()?;
            let entries = if *accept { p.record_consent(&asset.asset()) } else { p.consent(&asset.asset()) }.map_err(|e| e.to_string())?;
            return json(&entries);
        }
        Command::ImportFile { asset, file } => {
            let asset = asset.asset();
            let result = provisioner()?.import_file("cli", &asset, file, &CancelToken::default(), &mut print_provision(Instant::now()));
            return Ok(if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
        }
        Command::ImportPack { pack, dir, confirm } => {
            let p = provisioner()?;
            let Some(confirm) = confirm else {
                let (manifest, sha) = p.read_pack(pack, dir).map_err(|e| e.to_string())?;
                println!("{pack}: ONNX Runtime {} for {} on {}, pack.json sha256 {sha}", manifest.ort_version, manifest.provider, manifest.os);
                for f in &manifest.files {
                    println!("  {:<48} {:>12} bytes  {}", f.name, f.size_bytes, f.sha256);
                }
                println!("install with: --confirm {sha}");
                return Ok(ExitCode::SUCCESS);
            };
            let result = p.import_pack("cli", pack, dir, Some(confirm), &CancelToken::default(), &mut print_provision(Instant::now()));
            return Ok(if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
        }
        Command::Discard { asset } => {
            provisioner()?.discard(&asset.asset()).map_err(|e| e.to_string())?;
            println!("{}: resumable downloads deleted", asset.asset());
            return Ok(ExitCode::SUCCESS);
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
        cache_dir: dirs.cache.clone(),
        models_dir: dirs.models.clone(),
        runtime_dir: dirs.runtime.clone(),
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
            json(&first_run(&engine, &model, &CancelToken::default()).map_err(|e| e.to_string())?)
        }
        Command::Batch { files, model, hop, request } => batch(engine, files, model, hop, request.as_deref()),
        Command::Status | Command::Plan { .. } | Command::Setup { .. } | Command::Consent { .. } | Command::ImportFile { .. } | Command::ImportPack { .. } | Command::Discard { .. } => {
            unreachable!("handled before the engine starts")
        }
        Command::Split { file, model, hop, provider, cancel_after, .. } => {
            let cancel = cancel_later(cancel_after);
            let handler = cancel.clone();
            ctrlc::set_handler(move || handler.cancel()).map_err(|e| e.to_string())?;
            let started = Instant::now();
            let mut last_stage = None;
            let result = engine.run("cli", &JobRequest { input: Input::Path(file), model_id: model, hop_percent: hop, provider }, &cancel, &mut |event| match event.kind {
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
                EventKind::Suspended { .. } | EventKind::Resumed => {}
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

fn json(value: &impl serde::Serialize) -> Result<ExitCode, String> {
    println!("{}", serde_json::to_string_pretty(value).map_err(|e| e.to_string())?);
    Ok(ExitCode::SUCCESS)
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

/// What the UI does on first use: plan, then each step in order (consent first where needed), stopping at the first failure.
fn setup(provisioner: &Provisioner, model: &str, analysis: bool, accept_unverified_license: bool, cancel_after: Option<f64>) -> Result<ExitCode, String> {
    let plan = provisioner.plan(&PlanRequest { model_id: Some(model), analysis }).map_err(|e| e.to_string())?;
    println!("{}: expected on {} / {}: {}", plan.model_id, plan.expected.provider, plan.expected.device, plan.reason);
    if plan.steps.is_empty() {
        println!("{model}: nothing to install");
    }
    for step in &plan.steps {
        match step.state {
            StepState::Blocked => {
                let code = step.blocked_code.map(|c| c.to_string()).unwrap_or_default();
                println!("{}: blocked ({code}): give a sources file with --sources, or import the file with import-file / import-pack", step.asset);
                return Ok(ExitCode::FAILURE);
            }
            StepState::NeedsConsent if !accept_unverified_license => {
                let license = step.license.as_ref().map(|l| format!("{}{}", l.spdx, l.url.as_ref().map(|u| format!(" ({u})")).unwrap_or_default())).unwrap_or_default();
                println!("{}: licence {license} is not verified by Mint Studio; accept it with --accept-unverified-license", step.asset);
                return Ok(ExitCode::FAILURE);
            }
            StepState::NeedsConsent => {
                provisioner.record_consent(&step.asset).map_err(|e| e.to_string())?;
            }
            StepState::Ready => {}
        }
        let cancel = cancel_later(cancel_after);
        let result = provisioner.install("cli", &step.asset, InstallOptions::default(), &cancel, &mut print_provision(Instant::now()));
        if result.is_err() {
            return Ok(ExitCode::FAILURE);
        }
    }
    if plan.benchmark_needed {
        println!("next: first-run --model {} (benchmarks the providers)", plan.model_id);
    }
    Ok(ExitCode::SUCCESS)
}

fn print_provision(started: Instant) -> impl FnMut(ProvisionEvent) {
    let mut last_tenth = None;
    move |event| match event.kind {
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
    }
}

enum Report {
    Job(Event),
    Batch(BatchEventKind),
}

/// Splits files through the queue as one batch and prints each item's time; items after the first reuse the loaded session.
fn batch(engine: Engine, files: Vec<PathBuf>, model: String, hop: Option<u8>, request: Option<&Path>) -> Result<ExitCode, String> {
    let request = match request {
        Some(path) => serde_json::from_str::<BatchRequest>(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?).map_err(|e| format!("{}: {e}", path.display()))?,
        None => {
            if files.is_empty() {
                return Err("give files to split or --request <stem-batch-request file>".into());
            }
            let items = files.iter().enumerate().map(|(i, f)| BatchItem { item_id: format!("{}", i + 1), input: f.to_string_lossy().into_owned() }).collect();
            BatchRequest { schema_version: 1, batch_id: "cli".into(), model_id: model, hop_percent: hop, items }
        }
    };
    let queue = Queue::new(Arc::new(engine));
    let (tx, rx) = mpsc::channel();
    let jobs = tx.clone();
    queue
        .submit_batch(&request, None, Box::new(move |e| drop(tx.send(Report::Batch(e.kind)))), Box::new(move |e| drop(jobs.send(Report::Job(e)))))
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut item_started = Instant::now();
    for report in rx {
        match report {
            Report::Job(Event { job_id, kind: EventKind::Started { provider, device, .. } }) => {
                item_started = Instant::now();
                println!("{job_id}: on {provider} / {device}");
            }
            Report::Job(Event { job_id, kind: EventKind::Done { cached, rtf, .. } }) => {
                println!("{job_id}: {} in {:.1}s{}", if cached { "cached" } else { "split" }, item_started.elapsed().as_secs_f64(), rtf.map(|r| format!(" ({r:.1}x real time)")).unwrap_or_default());
            }
            Report::Job(Event { job_id, kind: EventKind::Failed { error_code, message } }) => println!("{job_id}: failed: {error_code}: {message}"),
            Report::Job(_) => {}
            Report::Batch(kind) => {
                let (name, counts, failure) = match &kind {
                    BatchEventKind::Done { counts } => ("done", counts, None),
                    BatchEventKind::Failed { counts, error_code, message } => ("failed", counts, Some(format!("{error_code}: {message}"))),
                    BatchEventKind::Cancelled { counts } => ("cancelled", counts, None),
                    BatchEventKind::Started { .. } | BatchEventKind::Progress { .. } => continue,
                };
                println!(
                    "batch {name}: {} split, {} cached, {} failed of {} in {:.1}s{}",
                    counts.split,
                    counts.cached,
                    counts.failed,
                    counts.total,
                    started.elapsed().as_secs_f64(),
                    failure.map(|f| format!(" ({f})")).unwrap_or_default()
                );
                return Ok(if name == "done" && counts.failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
        }
    }
    Err("the queue stopped without a terminal batch event".into())
}
