//! Cache protocol, decoding, the benchmark watchdog and provider policy, without any GPU or model weights.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_stems::audio::{decode_file, resample, write_stereo, PcmBuffer};
use mint_studio_stems::bench::{BenchStore, Benchmarker, Fault, WorkerCommand};
use mint_studio_stems::cache::{Begun, Cache, DONE};
use mint_studio_stems::device::Device;
use mint_studio_stems::engine::{Engine, EngineConfig, JobRequest};
use mint_studio_stems::error::SplitError;
use mint_studio_stems::policy::{Policy, Probe};
use mint_studio_stems::registry::{hash_file, Registry};
use mint_studio_stems::runtime::Packs;
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{AudioFormat, BenchStatus, CacheMeta, ErrorCode, EventKind, Layout, Provider};

const HASH: &str = "00000000000000000000000000000000000000000000000000000000000000aa";

fn meta(track_hash: &str, model_id: &str) -> CacheMeta {
    CacheMeta {
        schema_version: 1,
        track_hash: track_hash.into(),
        model_id: model_id.into(),
        model_version: None,
        model_sha256: HASH.into(),
        layout: Layout::StereoPerStem,
        format: AudioFormat::Flac,
        files: ["voice", "drums", "bass", "rest"].map(|n| format!("{n}.flac")).to_vec(),
        decode_sample_rate: 44100,
        sample_rate: 44100,
        duration_seconds: 1.0,
        provider: Provider::Cuda,
        device: "Test GPU".into(),
        ort_version: "1.32.0".into(),
        hop_percent: 75,
        split_seconds: 0.5,
        rtf: 2.0,
        created_at: "2026-12-16T12:00:00Z".into(),
    }
}

fn never() -> bool {
    false
}

fn tone(rate: u32, seconds: f32) -> PcmBuffer {
    let n = (rate as f32 * seconds) as usize;
    let wave: Vec<f32> = (0..n).map(|i| 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / rate as f32).sin()).collect();
    PcmBuffer { sample_rate: rate, channels: [wave.clone(), wave.iter().map(|v| v * 0.5).collect()] }
}

// ---- cache ----

#[test]
fn cache_entry_is_invisible_until_done_and_cancel_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path());
    let Begun::Fresh(entry) = cache.begin(HASH, "htdemucs", &never).unwrap() else { panic!("fresh") };
    fs::write(entry.dir().join("voice.flac"), b"partial").unwrap();
    assert!(cache.lookup(HASH, "htdemucs").is_none());
    drop(entry);
    assert!(!dir.path().join("stems").join(HASH).exists(), "a dropped (cancelled) entry must delete its directory");

    let Begun::Fresh(entry) = cache.begin(HASH, "htdemucs", &never).unwrap() else { panic!("fresh") };
    let path = entry.dir().to_path_buf();
    entry.finish(&meta(HASH, "htdemucs")).unwrap();
    assert!(path.join(DONE).exists() && path.join("meta.json").exists());
    assert_eq!(cache.lookup(HASH, "htdemucs").unwrap(), meta(HASH, "htdemucs"));
    assert!(matches!(cache.begin(HASH, "htdemucs", &never).unwrap(), Begun::Done(_)));
    assert!(cache.lookup(HASH, "roformer").is_none(), "another model is another entry");
}

#[test]
fn second_job_waits_for_the_first_and_sweep_spares_running_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Arc::new(Cache::new(dir.path()));
    let Begun::Fresh(entry) = cache.begin(HASH, "htdemucs", &never).unwrap() else { panic!("fresh") };
    assert_eq!(cache.sweep(), 0, "a held entry belongs to a running job");

    let waiter = {
        let cache = cache.clone();
        std::thread::spawn(move || matches!(cache.begin(HASH, "htdemucs", &never).unwrap(), Begun::Done(_)))
    };
    std::thread::sleep(Duration::from_millis(300));
    entry.finish(&meta(HASH, "htdemucs")).unwrap();
    assert!(waiter.join().unwrap(), "the waiting job reuses the finished entry");

    let orphan = cache.entry_dir("bb", "htdemucs");
    fs::create_dir_all(&orphan).unwrap();
    fs::write(orphan.join("voice.flac"), b"left by a crash").unwrap();
    assert_eq!(cache.sweep(), 1);
    assert!(!orphan.exists());
    assert!(cache.lookup(HASH, "htdemucs").is_some());
}

#[test]
fn waiting_for_a_busy_entry_can_be_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path());
    let Begun::Fresh(_held) = cache.begin(HASH, "htdemucs", &never).unwrap() else { panic!("fresh") };
    let error = cache.begin(HASH, "htdemucs", &|| true).err().unwrap();
    assert_eq!(error.code, ErrorCode::Cancelled);
}

// ---- decoding ----

#[test]
fn same_audio_in_wav_and_flac_shares_one_hash() {
    let dir = tempfile::tempdir().unwrap();
    let audio = tone(44100, 1.0).channels;
    let (wav, flac) = (dir.path().join("a.wav"), dir.path().join("b.flac"));
    write_stereo(&wav, &audio, 44100, AudioFormat::Wav).unwrap();
    write_stereo(&flac, &audio, 44100, AudioFormat::Flac).unwrap();
    let (a, b) = (decode_file(&wav).unwrap(), decode_file(&flac).unwrap());
    assert_eq!((a.sample_rate, a.frames()), (44100, 44100));
    assert_eq!(a.frames(), b.frames());
    let worst = a.channels[0].iter().zip(&b.channels[0]).fold(0f32, |m, (x, y)| m.max((x - y).abs()));
    assert_eq!(worst, 0.0);
    assert_eq!(a.content_hash(), b.content_hash());
    assert_eq!(a.content_hash().len(), 64);
}

#[test]
fn decode_keeps_the_source_rate_and_resampling_keeps_the_duration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.wav");
    write_stereo(&path, &tone(48000, 2.0).channels, 48000, AudioFormat::Wav).unwrap();
    let decoded = decode_file(&path).unwrap();
    assert_eq!(decoded.sample_rate, 48000);
    let resampled = resample(&decoded, 44100).unwrap();
    assert_eq!(resampled.frames(), 88200);
    let peak = resampled.channels[0][20000..60000].iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!((peak - 0.5).abs() < 0.02, "tone survives resampling, peak {peak}");
    assert_eq!(decode_file(&dir.path().join("missing.wav")).err().unwrap().code, ErrorCode::DecodeFailed);
}

// ---- benchmark watchdog and policy ----

fn worker() -> WorkerCommand {
    WorkerCommand { program: PathBuf::from(env!("CARGO_BIN_EXE_stems-cli")) }
}

/// A one-file model plugin so no real weights are needed.
fn tiny_models(dir: &Path) {
    fs::write(dir.join("tiny.onnx"), b"not a real model").unwrap();
    let sha = hash_file(&dir.join("tiny.onnx")).unwrap();
    let json = format!(
        r#"{{ "schema_version": 1, "id": "tiny", "version": "1.0.0", "name": "Tiny", "license": {{ "spdx": "MIT", "verified": false }},
        "stems": ["voice"], "rest_derived": true, "file": {{ "name": "tiny.onnx", "sha256": "{sha}", "size_bytes": 16 }},
        "sample_rate": 44100, "chunk_samples": 44100, "default_hop_percent": 75, "providers": ["cuda", "cpu"], "min_vram_mb": 100, "min_ram_mb": 100 }}"#
    );
    fs::write(dir.join("tiny.json"), json).unwrap();
}

fn gpu(provider: Provider) -> Device {
    Device { provider, index: 0, name: "Test GPU".into(), driver_version: "1.0".into(), vram_total_mb: Some(12288), vram_free_mb: Some(10000), integrated: false }
}

struct FakeProbe {
    cuda: Mutex<Device>,
}

impl Probe for FakeProbe {
    fn devices(&self, provider: Provider) -> Vec<Device> {
        match provider {
            Provider::Cuda => vec![self.cuda.lock().unwrap().clone()],
            Provider::Cpu => vec![mint_studio_stems::device::cpu_device()],
            _ => Vec::new(),
        }
    }

    fn ort_version(&self, _: &Path) -> Result<String, SplitError> {
        Ok("1.32.0".into())
    }
}

fn fake_packs(dir: &Path) {
    let library = if cfg!(windows) { "onnxruntime.dll" } else if cfg!(target_os = "macos") { "libonnxruntime.dylib" } else { "libonnxruntime.so" };
    for provider in ["cuda", "cpu"] {
        fs::create_dir_all(dir.join(provider)).unwrap();
        fs::write(dir.join(provider).join(library), b"x").unwrap();
    }
}

fn policy(models: &Path, runtime: &Path, cache: &Path, fault: Option<(Provider, Fault)>, timeout: Duration, probe: FakeProbe) -> Policy {
    Policy {
        registry: Arc::new(Registry::open(models).unwrap()),
        packs: Packs::new(runtime),
        store: BenchStore::new(Cache::new(cache).bench_path()),
        probe: Box::new(probe),
        worker: worker(),
        models_dir: models.to_path_buf(),
        timeout,
        fault,
    }
}

#[test]
fn crashing_provider_is_blacklisted_and_cpu_takes_over() {
    let (models, runtime, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    tiny_models(models.path());
    fake_packs(runtime.path());
    let probe = || FakeProbe { cuda: Mutex::new(gpu(Provider::Cuda)) };
    let first = policy(models.path(), runtime.path(), cache.path(), Some((Provider::Cuda, Fault::Crash)), Duration::from_secs(20), probe());
    let plan = first.plan("tiny", None, &never).unwrap();
    assert_eq!(plan.candidates.iter().map(|c| c.provider).collect::<Vec<_>>(), [Provider::Cpu]);
    let fallback = plan.first_failure().unwrap();
    assert_eq!((fallback.provider, fallback.error_code), (Provider::Cuda, ErrorCode::ProviderCrashed));

    let stored = BenchStore::new(Cache::new(cache.path()).bench_path()).load().results;
    assert_eq!(stored.len(), 1, "nothing is stored for CPU");
    assert_eq!((stored[0].status, stored[0].blacklisted), (BenchStatus::Crashed, Some(true)));

    // A blacklisted device is never benchmarked again, even though a healthy worker would now pass.
    let second = policy(models.path(), runtime.path(), cache.path(), None, Duration::from_secs(20), probe());
    let started = Instant::now();
    let plan = second.plan("tiny", None, &never).unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(plan.candidates.len(), 1);
    assert!(plan.skipped[0].reason.contains("blacklisted"), "{}", plan.skipped[0].reason);

    // A new driver version re-benchmarks the device: the healthy worker now fails to load the fake runtime instead.
    let updated = FakeProbe { cuda: Mutex::new(Device { driver_version: "2.0".into(), ..gpu(Provider::Cuda) }) };
    let third = policy(models.path(), runtime.path(), cache.path(), None, Duration::from_secs(20), updated);
    let plan = third.plan("tiny", None, &never).unwrap();
    assert_eq!(plan.skipped[0].code, Some(ErrorCode::ProviderLoadFailed));
    assert!(!plan.skipped[0].reason.contains("blacklisted: tiny crashed"));
}

#[test]
fn hanging_provider_times_out_and_its_process_is_killed() {
    let (models, runtime, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    tiny_models(models.path());
    fake_packs(runtime.path());
    let policy = policy(models.path(), runtime.path(), cache.path(), Some((Provider::Cuda, Fault::Hang)), Duration::from_secs(2), FakeProbe { cuda: Mutex::new(gpu(Provider::Cuda)) });
    let started = Instant::now();
    let plan = policy.plan("tiny", None, &never).unwrap();
    assert!(started.elapsed() < Duration::from_secs(15), "watchdog must not wait for the hung worker");
    assert_eq!(plan.skipped[0].code, Some(ErrorCode::ProviderTimeout));
    assert_eq!(plan.candidates[0].provider, Provider::Cpu);
}

#[test]
fn cpu_failure_is_reported_but_never_blacklisted() {
    let models = tempfile::tempdir().unwrap();
    tiny_models(models.path());
    let registry = Registry::open(models.path()).unwrap();
    let bencher = Benchmarker { worker: worker(), runtime_library: PathBuf::from("missing"), models_dir: models.path().to_path_buf(), timeout: Duration::from_secs(20), fault: Some(Fault::Crash) };
    let result = bencher.run(&mint_studio_stems::device::cpu_device(), registry.get("tiny").unwrap(), "1.32.0", &registry.sha256("tiny").unwrap());
    assert_eq!((result.status, result.blacklisted), (BenchStatus::Crashed, Some(false)));
}

// ---- engine ----

fn engine(dir: &Path) -> Engine {
    Engine::new(EngineConfig {
        cache_dir: dir.join("cache"),
        models_dir: dir.join("models"),
        runtime_dir: dir.join("runtime"),
        worker: worker(),
        bench_timeout: Duration::from_secs(5),
        format: AudioFormat::Flac,
        fault: None,
    })
    .unwrap()
}

fn run(engine: &Engine, input: &Path, cancel: &CancelToken) -> (Result<CacheMeta, SplitError>, Vec<EventKind>) {
    let mut events = Vec::new();
    let result = engine.run("job", &JobRequest { input: input.to_path_buf(), model_id: "htdemucs".into(), hop_percent: None, provider: None }, cancel, &mut |e| events.push(e.kind));
    (result, events)
}

#[test]
fn cache_hit_emits_started_then_done_without_progress() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    write_stereo(&input, &tone(44100, 1.0).channels, 44100, AudioFormat::Wav).unwrap();
    let engine = engine(dir.path());
    let hash = decode_file(&input).unwrap().content_hash();
    let Begun::Fresh(entry) = engine.cache().begin(&hash, "htdemucs", &never).unwrap() else { panic!("fresh") };
    entry.finish(&meta(&hash, "htdemucs")).unwrap();

    let (result, events) = run(&engine, &input, &CancelToken::default());
    assert_eq!(result.unwrap().track_hash, hash);
    assert!(matches!(events[0], EventKind::Started { provider: Provider::Cuda, .. }));
    assert!(matches!(events[1], EventKind::Done { cached: true, .. }));
    assert_eq!(events.len(), 2);
}

#[test]
fn cancelled_job_emits_one_terminal_event_and_leaves_no_entry() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.wav");
    write_stereo(&input, &tone(44100, 1.0).channels, 44100, AudioFormat::Wav).unwrap();
    let engine = engine(dir.path());
    let cancel = CancelToken::default();
    cancel.cancel();
    let (result, events) = run(&engine, &input, &cancel);
    assert_eq!(result.err().unwrap().code, ErrorCode::Cancelled);
    assert_eq!(events, [EventKind::Cancelled]);
    assert!(!dir.path().join("cache/stems").exists() || fs::read_dir(dir.path().join("cache/stems")).unwrap().next().is_none());
}

#[test]
fn undecodable_input_fails_with_decode_failed() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.mp3");
    fs::write(&input, b"this is not audio").unwrap();
    let (result, events) = run(&engine(dir.path()), &input, &CancelToken::default());
    assert_eq!(result.err().unwrap().code, ErrorCode::DecodeFailed);
    assert!(matches!(events[..], [EventKind::Failed { error_code: ErrorCode::DecodeFailed, .. }]));
}
