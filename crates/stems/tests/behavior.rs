//! Cache protocol, decoding, the benchmark watchdog and provider policy, without any GPU or model weights.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_stems::audio::{decode_file, decode_track, resample, write_stereo, DecodedTrack, PcmBuffer};
use mint_studio_stems::bench::{BenchStore, Benchmarker, Fault, WorkerCommand};
use mint_studio_stems::cache::{Begun, Cache, DONE};
use mint_studio_stems::device::Device;
use mint_studio_stems::engine::{Engine, EngineConfig, Input, JobRequest};
use mint_studio_stems::error::SplitError;
use mint_studio_stems::policy::{os_order, Candidate, Holding, Policy, Probe};
use mint_studio_stems::queue::{BatchError, Priority, Queue};
use mint_studio_stems::registry::{hash_file, Registry};
use mint_studio_stems::runtime::Packs;
use mint_studio_stems::splitter::{CancelToken, Chunker, Loader};
use mint_studio_stems::types::{
    AudioFormat, BatchCounts, BatchEvent, BatchEventKind, BatchItem, BatchRequest, BenchResult, BenchStatus, CacheMeta, ErrorCode, Event, EventKind, Layout, ModelMeta, Provider, Stage, SuspendReason,
};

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

/// Every frame a file's packets decode to, with no truncation to the declared length, and the MD5 check result.
fn decode_every_packet(path: &Path) -> (Vec<f32>, bool) {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    let source = symphonia::core::io::MediaSourceStream::new(Box::new(fs::File::open(path).unwrap()), Default::default());
    let mut format = symphonia::default::get_probe().format(&Default::default(), source, &Default::default(), &Default::default()).unwrap().format;
    let params = format.default_track().unwrap().codec_params.clone();
    let mut decoder = symphonia::default::get_codecs().make(&params, &DecoderOptions { verify: true }).unwrap();
    let mut left = Vec::new();
    while let Ok(packet) = format.next_packet() {
        let decoded = decoder.decode(&packet).unwrap();
        let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
        samples.copy_interleaved_ref(decoded);
        left.extend(samples.samples().chunks_exact(2).map(|f| f[0]));
    }
    (left, matches!(decoder.finalize().verify_ok, Some(true)))
}

#[test]
fn flac_holds_exactly_the_frames_written() {
    let dir = tempfile::tempdir().unwrap();
    // Under one block, whole blocks, a last block under FLAC's 64-frame minimum, and a ragged last block.
    for frames in [100, 4096 * 3, 4096 * 3 + 10, 5000, 44100] {
        let wave: Vec<f32> = (0..frames).map(|i| 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / 44100.0).sin()).collect();
        let path = dir.path().join(format!("{frames}.flac"));
        write_stereo(&path, &[wave.clone(), wave.iter().map(|v| -v).collect()], 44100, AudioFormat::Flac).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes[8..10], bytes[10..12], "{frames}: STREAMINFO minimum and maximum block size agree");
        let (left, verified) = decode_every_packet(&path);
        assert_eq!(left.len(), frames, "{frames}: no padded tail");
        assert!(verified, "{frames}: MD5 matches the written samples");
        let worst = left.iter().zip(&wave).fold(0f32, |m, (x, y)| m.max((x - y).abs()));
        assert!(worst < 1.0 / 32767.0, "{frames}: samples survive, worst {worst}");
        assert_eq!(decode_file(&path).unwrap().frames(), frames);
    }
    let short = write_stereo(&dir.path().join("short.flac"), &[vec![0.0; 63], vec![0.0; 63]], 44100, AudioFormat::Flac);
    assert_eq!(short.err().unwrap().code, ErrorCode::CacheIoFailed);
}

#[test]
fn resampling_a_whole_number_of_chunks_works() {
    // 4096 is the resampler's chunk; an exact multiple used to leave an empty tail that rubato rejected.
    let mut input = tone(48000, 1.0);
    input.channels.iter_mut().for_each(|c| c.truncate(4096 * 11));
    let resampled = resample(&input, 44100).unwrap();
    assert_eq!(resampled.frames(), 4096 * 11 * 44100 / 48000);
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

/// Sessions a queue holds: `held` MB on every device; records which devices it was asked to release.
struct Spy {
    held: u64,
    released: Mutex<Vec<String>>,
}

impl Holding for Spy {
    fn held_mb(&self, _: &Device) -> u64 {
        self.held
    }

    fn release(&self, device: &Device) {
        self.released.lock().unwrap().push(device.name.clone());
    }
}

#[test]
fn held_sessions_count_as_free_vram_and_are_released_before_a_benchmark() {
    let (models, runtime, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    tiny_models(models.path());
    fake_packs(runtime.path());
    let busy = Device { vram_free_mb: Some(50), ..gpu(Provider::Cuda) };
    let policy = policy(models.path(), runtime.path(), cache.path(), Some((Provider::Cuda, Fault::Crash)), Duration::from_secs(20), FakeProbe { cuda: Mutex::new(busy) });

    let nothing = Spy { held: 0, released: Mutex::default() };
    let plan = policy.plan_holding("tiny", None, &nothing, &never).unwrap();
    assert_eq!(plan.skipped[0].code, Some(ErrorCode::OutOfMemory), "50 MB free, tiny needs 100 MB");
    assert!(nothing.released.lock().unwrap().is_empty());

    let pooled = Spy { held: 7000, released: Mutex::default() };
    let plan = policy.plan_holding("tiny", None, &pooled, &never).unwrap();
    assert_eq!(plan.skipped[0].code, Some(ErrorCode::ProviderCrashed), "with the pool's memory counted, the GPU is benchmarked");
    assert_eq!(*pooled.released.lock().unwrap(), ["Test GPU"], "the pool lets go of the device before the benchmark child runs");

    let again = Spy { held: 7000, released: Mutex::default() };
    policy.plan_holding("tiny", None, &again, &never).unwrap();
    assert!(again.released.lock().unwrap().is_empty(), "a stored result needs no benchmark and no release");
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
    let result = engine.run("job", &JobRequest { input: Input::Path(input.to_path_buf()), model_id: "htdemucs".into(), hop_percent: None, provider: None }, cancel, &mut |e| events.push(e.kind));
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

// ---- queue: decode once, batches, deck priority, session reuse ----

/// A machine with a CPU only and a runtime that reports its version without being loaded.
struct CpuOnly;

impl Probe for CpuOnly {
    fn devices(&self, provider: Provider) -> Vec<Device> {
        if provider == Provider::Cpu { vec![mint_studio_stems::device::cpu_device()] } else { Vec::new() }
    }

    fn ort_version(&self, _: &Path) -> Result<String, SplitError> {
        Ok("1.32.0".into())
    }
}

/// Sessions that scale each chunk into four stems (drums, bass, other, voice) after `delay`, recording every load.
struct FakeLoader {
    loads: Arc<Mutex<Vec<String>>>,
    delay: Duration,
    fail: bool,
}

struct FakeSession {
    size: usize,
    delay: Duration,
}

impl Loader for FakeLoader {
    fn load(&self, _: &Candidate, meta: &ModelMeta, _: &Path) -> Result<Box<dyn Chunker>, SplitError> {
        if self.fail {
            return Err(SplitError::new(ErrorCode::ProviderLoadFailed, "the generated runtime refuses every session"));
        }
        self.loads.lock().unwrap().push(meta.id.clone());
        Ok(Box::new(FakeSession { size: meta.chunk_samples.unwrap(), delay: self.delay }))
    }
}

impl Chunker for FakeSession {
    fn chunk_samples(&self) -> usize {
        self.size
    }

    fn fade_samples(&self) -> usize {
        self.size / 4
    }

    fn run_chunk(&mut self, piece: &[Vec<f32>; 2]) -> Result<Vec<[Vec<f32>; 2]>, SplitError> {
        std::thread::sleep(self.delay);
        Ok([0.1f32, 0.2, 0.3, 0.4].iter().map(|g| [0, 1].map(|c| piece[c].iter().map(|v| v * g).collect())).collect())
    }
}

/// Two CPU-only model plugins with generated weights: `small` and `other`.
fn queue_models(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    for (id, bytes) in [("small", b"generated weights one".as_slice()), ("other", b"generated weights two".as_slice())] {
        fs::write(dir.join(format!("{id}.onnx")), bytes).unwrap();
        let sha = hash_file(&dir.join(format!("{id}.onnx"))).unwrap();
        let json = format!(
            r#"{{ "schema_version": 1, "id": "{id}", "version": "1.0.0", "name": "{id}", "license": {{ "spdx": "MIT", "verified": true }},
            "stems": ["voice", "drums", "bass"], "rest_derived": true, "file": {{ "name": "{id}.onnx", "sha256": "{sha}", "size_bytes": {} }},
            "sample_rate": 44100, "chunk_samples": 4410, "default_hop_percent": 75, "providers": ["cpu"], "min_vram_mb": 100, "min_ram_mb": 100 }}"#,
            bytes.len()
        );
        fs::write(dir.join(format!("{id}.json")), json).unwrap();
    }
}

struct Rig {
    dir: tempfile::TempDir,
    loads: Arc<Mutex<Vec<String>>>,
    log: Arc<Mutex<Vec<Log>>>,
}

#[derive(Debug, Clone)]
enum Log {
    Job(Event),
    Batch(BatchEvent),
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        queue_models(&dir.path().join("models"));
        fake_packs(&dir.path().join("runtime"));
        Self { dir, loads: Arc::default(), log: Arc::default() }
    }

    fn engine(&self, cache: &str, delay: Duration, fail: bool) -> Arc<Engine> {
        let config = EngineConfig {
            cache_dir: self.dir.path().join(cache),
            models_dir: self.dir.path().join("models"),
            runtime_dir: self.dir.path().join("runtime"),
            worker: worker(),
            bench_timeout: Duration::from_secs(5),
            format: AudioFormat::Flac,
            fault: None,
        };
        Arc::new(Engine::with_backend(config, Box::new(CpuOnly), Arc::new(FakeLoader { loads: self.loads.clone(), delay, fail })).unwrap())
    }

    /// A generated stereo tone of `seconds` at 44.1 kHz.
    fn track(&self, name: &str, hz: f32, seconds: f32) -> PathBuf {
        let n = (44100.0 * seconds) as usize;
        let wave: Vec<f32> = (0..n).map(|i| 0.4 * (std::f32::consts::TAU * hz * i as f32 / 44100.0).sin()).collect();
        let path = self.dir.path().join(name);
        write_stereo(&path, &[wave.clone(), wave.iter().map(|v| -v).collect()], 44100, AudioFormat::Wav).unwrap();
        path
    }

    fn emit_job(&self) -> Box<dyn FnMut(Event) + Send> {
        let log = self.log.clone();
        Box::new(move |e| log.lock().unwrap().push(Log::Job(e)))
    }

    fn emit_batch(&self) -> Box<dyn FnMut(BatchEvent) + Send> {
        let log = self.log.clone();
        Box::new(move |e| log.lock().unwrap().push(Log::Batch(e)))
    }

    fn submit_batch(&self, queue: &Queue, batch_id: &str, model_id: &str, inputs: &[(&str, &Path)]) -> Result<(), BatchError> {
        queue.submit_batch(&batch(batch_id, model_id, inputs), None, self.emit_batch(), self.emit_job())
    }

    fn wait(&self, what: &str, until: impl Fn(&[Log]) -> bool) -> Vec<Log> {
        let started = Instant::now();
        loop {
            let log = self.log.lock().unwrap().clone();
            if until(&log) {
                return log;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "timed out waiting for {what}: {log:#?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn loads(&self) -> Vec<String> {
        self.loads.lock().unwrap().clone()
    }
}

fn batch(batch_id: &str, model_id: &str, inputs: &[(&str, &Path)]) -> BatchRequest {
    let items = inputs.iter().map(|(id, path)| BatchItem { item_id: (*id).into(), input: path.to_string_lossy().into_owned() }).collect();
    BatchRequest { schema_version: 1, batch_id: batch_id.into(), model_id: model_id.into(), hop_percent: None, items }
}

fn batch_ended(id: &str) -> impl Fn(&[Log]) -> bool + '_ {
    move |log| log.iter().any(|l| matches!(l, Log::Batch(e) if e.batch_id == id && e.is_terminal()))
}

fn job_ended(id: &str) -> impl Fn(&[Log]) -> bool + '_ {
    move |log| log.iter().any(|l| matches!(l, Log::Job(e) if e.job_id == id && e.is_terminal()))
}

fn job_events<'a>(log: &'a [Log], id: &str) -> Vec<&'a EventKind> {
    log.iter().filter_map(|l| match l {
        Log::Job(e) if e.job_id == id => Some(&e.kind),
        _ => None,
    }).collect()
}

fn batch_terminal(log: &[Log], id: &str) -> BatchEventKind {
    log.iter().find_map(|l| match l {
        Log::Batch(e) if e.batch_id == id && e.is_terminal() => Some(e.kind.clone()),
        _ => None,
    }).unwrap()
}

fn position(log: &[Log], what: impl Fn(&Log) -> bool) -> usize {
    log.iter().position(what).unwrap_or_else(|| panic!("not in the log: {log:#?}"))
}

#[test]
fn a_decoded_track_is_split_without_decoding_again() {
    let rig = Rig::new();
    let path = rig.track("a.wav", 220.0, 0.5);
    let decoded = decode_track(&path).unwrap();
    assert_eq!(decoded.track_hash, decode_file(&path).unwrap().content_hash());
    fs::remove_file(&path).unwrap();
    let engine = rig.engine("cache", Duration::ZERO, false);
    let request = JobRequest { input: Input::Decoded(decoded.clone()), model_id: "small".into(), hop_percent: None, provider: None };
    let meta = engine.run("job", &request, &CancelToken::default(), &mut |_| {}).unwrap();
    assert_eq!(meta.track_hash, decoded.track_hash, "the file is gone, so the job used the decoded track");
    assert_eq!(meta.decode_sample_rate, 44100);
    let stems: Vec<PcmBuffer> = ["voice", "drums", "bass", "rest"].iter().map(|n| decode_file(&engine.cache().entry_dir(&meta.track_hash, "small").join(format!("{n}.flac"))).unwrap()).collect();
    let worst = (0..decoded.pcm.frames()).map(|i| (stems.iter().map(|s| s.channels[0][i]).sum::<f32>() - decoded.pcm.channels[0][i]).abs()).fold(0f32, f32::max);
    assert!(worst < 4.0 / 32767.0, "the four stems sum to the input within 16-bit rounding, worst {worst}");
}

#[test]
fn a_batch_reuses_one_session_hands_over_decoded_tracks_and_counts_items() {
    let rig = Rig::new();
    let a = rig.track("a.wav", 220.0, 0.5);
    let b = rig.track("b.wav", 330.0, 0.5);
    let again = rig.dir.path().join("a-again.wav");
    fs::copy(&a, &again).unwrap();
    let broken = rig.dir.path().join("broken.mp3");
    fs::write(&broken, b"not audio").unwrap();
    let queue = Queue::new(rig.engine("cache", Duration::ZERO, false));

    let handed: Arc<Mutex<Vec<(String, std::sync::Weak<DecodedTrack>, String)>>> = Arc::default();
    let sink = handed.clone();
    let on_decoded = Box::new(move |item: &str, track: Arc<DecodedTrack>| sink.lock().unwrap().push((item.to_owned(), Arc::downgrade(&track), track.track_hash.clone())));
    let request = batch("crate-1", "small", &[("a", &a), ("b", &b), ("again", &again), ("broken", &broken)]);
    queue.submit_batch(&request, Some(on_decoded), rig.emit_batch(), rig.emit_job()).unwrap();
    let log = rig.wait("the batch", batch_ended("crate-1"));

    assert_eq!(rig.loads(), ["small"], "one session for the whole batch");
    assert_eq!(batch_terminal(&log, "crate-1"), BatchEventKind::Done { counts: BatchCounts { total: 4, split: 2, cached: 1, failed: 1 } });
    let batch_events: Vec<&BatchEventKind> = log.iter().filter_map(|l| if let Log::Batch(e) = l { Some(&e.kind) } else { None }).collect();
    assert!(matches!(batch_events[0], BatchEventKind::Started { total: 4, .. }));
    assert_eq!(batch_events.iter().filter(|e| matches!(e, BatchEventKind::Progress { .. })).count(), 4);
    assert!(matches!(job_events(&log, "crate-1:again").last(), Some(EventKind::Done { cached: true, .. })));
    assert!(matches!(job_events(&log, "crate-1:broken")[..], [EventKind::Failed { error_code: ErrorCode::DecodeFailed, .. }]));

    let handed = handed.lock().unwrap();
    assert_eq!(handed.iter().map(|(item, _, _)| item.as_str()).collect::<Vec<_>>(), ["a", "b", "again"]);
    assert_eq!(handed[0].2, decode_track(&a).unwrap().track_hash, "the same track_hash as decode_track");
    assert_eq!(handed[0].2, handed[2].2);
    assert!(handed.iter().all(|(_, weak, _)| weak.upgrade().is_none()), "the PCM is released once the split and every holder are done");
}

#[test]
fn an_error_no_item_can_avoid_ends_the_batch() {
    let rig = Rig::new();
    let (a, b) = (rig.track("a.wav", 220.0, 0.3), rig.track("b.wav", 330.0, 0.3));
    let queue = Queue::new(rig.engine("cache", Duration::ZERO, true));
    rig.submit_batch(&queue, "b1", "small", &[("a", &a), ("b", &b)]).unwrap();
    let log = rig.wait("the batch", batch_ended("b1"));
    assert!(matches!(batch_terminal(&log, "b1"), BatchEventKind::Failed { error_code: ErrorCode::ProviderLoadFailed, counts, .. } if counts.failed == 1 && counts.total == 2));
    assert!(job_events(&log, "b1:b").is_empty(), "the rest of the batch is dropped");
}

#[test]
fn invalid_batches_are_refused_at_submit_without_events() {
    let rig = Rig::new();
    let a = rig.track("a.wav", 220.0, 0.3);
    let queue = Queue::new(rig.engine("cache", Duration::from_millis(20), false));
    let schemas = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fixtures/stem-batch-request/invalid");
    for entry in fs::read_dir(schemas).unwrap() {
        let path = entry.unwrap().path();
        let request: BatchRequest = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(queue.submit_batch(&request, None, rig.emit_batch(), rig.emit_job()).is_err(), "{}", path.display());
    }
    assert!(matches!(rig.submit_batch(&queue, "dup", "small", &[("x", &a), ("x", &a)]), Err(BatchError::Invalid(_))));
    assert!(matches!(rig.submit_batch(&queue, "unknown", "no-such-model", &[("x", &a)]), Err(BatchError::Split(e)) if e.code == ErrorCode::ModelMissing));
    let many: Vec<(String, PathBuf)> = (0..10_001).map(|i| (format!("t{i}"), a.clone())).collect();
    let many: Vec<(&str, &Path)> = many.iter().map(|(id, p)| (id.as_str(), p.as_path())).collect();
    assert!(matches!(rig.submit_batch(&queue, "many", "small", &many), Err(BatchError::Invalid(_))));
    assert!(rig.log.lock().unwrap().is_empty(), "refused batches emit nothing");

    rig.submit_batch(&queue, "once", "small", &[("x", &a)]).unwrap();
    assert!(matches!(rig.submit_batch(&queue, "once", "small", &[("y", &a)]), Err(BatchError::Invalid(_))), "a batch_id already queued");
    rig.wait("the batch", batch_ended("once"));
}

#[test]
fn a_deck_load_suspends_the_batch_and_shares_its_session() {
    let rig = Rig::new();
    let (a, b, deck) = (rig.track("a.wav", 220.0, 1.0), rig.track("b.wav", 330.0, 1.0), rig.track("deck.wav", 440.0, 0.5));
    let queue = Queue::new(rig.engine("cache", Duration::from_millis(15), false));
    rig.submit_batch(&queue, "prep", "small", &[("a", &a), ("b", &b)]).unwrap();
    rig.wait("the first item to split", |log| job_events(log, "prep:a").iter().any(|e| matches!(e, EventKind::Progress { fraction, .. } if *fraction > 0.0)));
    let request = JobRequest { input: Input::Path(deck), model_id: "small".into(), hop_percent: None, provider: None };
    queue.submit("deck-1", request, Priority::Deck, rig.emit_job()).unwrap();
    let log = rig.wait("the batch", batch_ended("prep"));

    let suspended = position(&log, |l| matches!(l, Log::Job(e) if e.job_id == "prep:a" && e.kind == EventKind::Suspended { reason: SuspendReason::DeckLoad, session_kept: true }));
    let deck_done = position(&log, |l| matches!(l, Log::Job(e) if e.job_id == "deck-1" && matches!(e.kind, EventKind::Done { cached: false, .. })));
    let resumed = position(&log, |l| matches!(l, Log::Job(e) if e.job_id == "prep:a" && e.kind == EventKind::Resumed));
    let item_done = position(&log, |l| matches!(l, Log::Job(e) if e.job_id == "prep:a" && e.is_terminal()));
    assert!(suspended < deck_done && deck_done < resumed && resumed < item_done, "the deck job runs inside the pause");
    assert_eq!(rig.loads(), ["small"], "the deck job used the kept session; the batch resumed on it");
    assert!(matches!(batch_terminal(&log, "prep"), BatchEventKind::Done { counts } if counts.split == 2));
}

#[test]
fn a_deck_load_of_another_model_drops_the_session_and_the_batch_reloads_it_without_losing_work() {
    let rig = Rig::new();
    let (a, deck) = (rig.track("a.wav", 220.0, 1.0), rig.track("deck.wav", 440.0, 0.5));
    let queue = Queue::new(rig.engine("cache", Duration::from_millis(15), false));
    rig.submit_batch(&queue, "prep", "small", &[("a", &a)]).unwrap();
    rig.wait("the item to split", |log| job_events(log, "prep:a").iter().any(|e| matches!(e, EventKind::Progress { fraction, .. } if *fraction > 0.0)));
    queue.submit("deck-1", JobRequest { input: Input::Path(deck), model_id: "other".into(), hop_percent: None, provider: None }, Priority::Deck, rig.emit_job()).unwrap();
    let log = rig.wait("the batch", batch_ended("prep"));

    assert!(job_events(&log, "prep:a").contains(&&EventKind::Suspended { reason: SuspendReason::DeckLoad, session_kept: false }));
    assert_eq!(rig.loads(), ["small", "other", "small"], "dropped for the deck job, loaded again on resume");
    let progress: Vec<f64> = job_events(&log, "prep:a").iter().filter_map(|e| if let EventKind::Progress { stage: Stage::Split, fraction, .. } = e { Some(*fraction) } else { None }).collect();
    assert!(progress.windows(2).all(|w| w[0] <= w[1]), "progress stays monotonic across the pause: {progress:?}");

    // The interrupted split wrote exactly what an uninterrupted one writes.
    let hash = decode_track(&a).unwrap().track_hash.clone();
    let fresh = rig.engine("fresh", Duration::ZERO, false);
    fresh.run("fresh", &JobRequest { input: Input::Path(a), model_id: "small".into(), hop_percent: None, provider: None }, &CancelToken::default(), &mut |_| {}).unwrap();
    for stem in ["voice", "drums", "bass", "rest"] {
        let file = format!("{stem}.flac");
        let queued = fs::read(rig.dir.path().join("cache/stems").join(&hash).join("small").join(&file)).unwrap();
        assert_eq!(queued, fs::read(fresh.cache().entry_dir(&hash, "small").join(&file)).unwrap(), "{stem}");
    }
}

#[test]
fn a_deck_load_of_the_track_being_split_waits_for_it_instead_of_pausing() {
    let rig = Rig::new();
    let a = rig.track("a.wav", 220.0, 1.0);
    let queue = Queue::new(rig.engine("cache", Duration::from_millis(15), false));
    rig.submit_batch(&queue, "prep", "small", &[("a", &a)]).unwrap();
    rig.wait("the item to split", |log| job_events(log, "prep:a").iter().any(|e| matches!(e, EventKind::Progress { fraction, .. } if *fraction > 0.0)));
    queue.submit("deck-1", JobRequest { input: Input::Path(a), model_id: "small".into(), hop_percent: None, provider: None }, Priority::Deck, rig.emit_job()).unwrap();
    let log = rig.wait("the deck job", job_ended("deck-1"));
    assert!(!job_events(&log, "prep:a").iter().any(|e| matches!(e, EventKind::Suspended { .. })));
    assert!(matches!(job_events(&log, "deck-1").last(), Some(EventKind::Done { cached: true, .. })), "the deck job finds the entry the batch made");
}

#[test]
fn cancelling_a_batch_stops_its_item_and_drops_the_rest() {
    let rig = Rig::new();
    let (a, b) = (rig.track("a.wav", 220.0, 1.0), rig.track("b.wav", 330.0, 1.0));
    let queue = Queue::new(rig.engine("cache", Duration::from_millis(15), false));
    rig.submit_batch(&queue, "first", "small", &[("a", &a), ("b", &b)]).unwrap();
    rig.submit_batch(&queue, "second", "small", &[("a", &a)]).unwrap();
    assert!(queue.cancel("second"), "a queued batch");
    assert_eq!(batch_terminal(&rig.log.lock().unwrap(), "second"), BatchEventKind::Cancelled { counts: BatchCounts { total: 1, ..Default::default() } });

    rig.wait("the first item to split", |log| job_events(log, "first:a").iter().any(|e| matches!(e, EventKind::Progress { fraction, .. } if *fraction > 0.0)));
    assert!(queue.cancel("first"));
    let log = rig.wait("the batch", batch_ended("first"));
    assert_eq!(job_events(&log, "first:a").last(), Some(&&EventKind::Cancelled));
    assert!(job_events(&log, "first:b").is_empty());
    assert!(matches!(batch_terminal(&log, "first"), BatchEventKind::Cancelled { counts } if counts.split == 0 && counts.total == 2));
    let hash = decode_track(&a).unwrap().track_hash.clone();
    assert!(!rig.dir.path().join("cache/stems").join(hash).exists(), "a cancelled item leaves no entry");
    assert!(!queue.cancel("first"), "nothing left to cancel");
}

#[test]
fn deck_jobs_run_through_the_queue_and_dropping_it_cancels_what_waits() {
    let rig = Rig::new();
    let (a, b) = (rig.track("a.wav", 220.0, 2.0), rig.track("b.wav", 330.0, 0.5));
    let queue = Queue::new(rig.engine("cache", Duration::from_millis(15), false));
    queue.submit("deck-1", JobRequest { input: Input::Path(a), model_id: "small".into(), hop_percent: None, provider: None }, Priority::Deck, rig.emit_job()).unwrap();
    queue.submit("later", JobRequest { input: Input::Path(b), model_id: "small".into(), hop_percent: None, provider: None }, Priority::Batch, rig.emit_job()).unwrap();
    assert_eq!(queue.submit("bad", JobRequest { input: Input::Path(PathBuf::from("x.wav")), model_id: "nope".into(), hop_percent: None, provider: None }, Priority::Deck, rig.emit_job()).unwrap_err().code, ErrorCode::ModelMissing);
    rig.wait("the deck job to split", |log| job_events(log, "deck-1").iter().any(|e| matches!(e, EventKind::Progress { fraction, .. } if *fraction > 0.0)));
    drop(queue);
    let log = rig.log.lock().unwrap().clone();
    assert_eq!(job_events(&log, "deck-1").last(), Some(&&EventKind::Cancelled), "the running job stops at its next chunk");
    assert_eq!(job_events(&log, "later"), [&EventKind::Cancelled], "the queued job never starts and ends cancelled");
    assert!(job_events(&log, "bad").is_empty());
}

#[test]
fn dropping_the_queue_while_a_batch_is_paused_starts_no_more_deck_jobs() {
    let rig = Rig::new();
    let (a, one, two) = (rig.track("a.wav", 220.0, 2.0), rig.track("one.wav", 330.0, 2.0), rig.track("two.wav", 440.0, 2.0));
    let queue = Queue::new(rig.engine("cache", Duration::from_millis(15), false));
    rig.submit_batch(&queue, "prep", "small", &[("a", &a)]).unwrap();
    rig.wait("the item to split", |log| job_events(log, "prep:a").iter().any(|e| matches!(e, EventKind::Progress { fraction, .. } if *fraction > 0.0)));
    for (id, path) in [("deck-1", one), ("deck-2", two)] {
        queue.submit(id, JobRequest { input: Input::Path(path), model_id: "small".into(), hop_percent: None, provider: None }, Priority::Deck, rig.emit_job()).unwrap();
    }
    rig.wait("the first deck job to split inside the pause", |log| job_events(log, "deck-1").iter().any(|e| matches!(e, EventKind::Progress { stage: Stage::Split, fraction, .. } if *fraction > 0.0)));
    let started = Instant::now();
    drop(queue);
    let took = started.elapsed();
    let log = rig.log.lock().unwrap().clone();
    assert_eq!(job_events(&log, "deck-1").last(), Some(&&EventKind::Cancelled));
    assert_eq!(job_events(&log, "deck-2"), [&EventKind::Cancelled], "the waiting deck job is not started after the queue is dropped");
    assert_eq!(job_events(&log, "prep:a").last(), Some(&&EventKind::Cancelled));
    assert!(matches!(batch_terminal(&log, "prep"), BatchEventKind::Cancelled { .. }));
    assert!(took < Duration::from_secs(1), "dropping waits for one chunk, not for a split: {took:?}");
}

#[test]
fn a_batch_cancelled_right_after_it_starts_is_never_missed() {
    let rig = Rig::new();
    let a = rig.track("a.wav", 220.0, 0.3);
    let queue = Queue::new(rig.engine("cache", Duration::ZERO, false));
    for round in 0..40 {
        let id = format!("b{round}");
        rig.submit_batch(&queue, &id, "small", &[("a", &a)]).unwrap();
        assert!(queue.cancel(&id), "round {round}: a batch queued or just taken by the worker is found");
        let log = rig.wait("the batch", batch_ended(&id));
        assert!(matches!(batch_terminal(&log, &id), BatchEventKind::Cancelled { counts } if counts.split == 0 && counts.cached == 0), "round {round}");
        assert!(job_events(&log, &format!("{id}:a")).is_empty(), "round {round}: the item never starts");
    }
}

/// A probe whose GPU (the first GPU provider of this OS) the test can change while jobs run.
struct SharedGpu(Arc<Mutex<Device>>);

impl Probe for SharedGpu {
    fn devices(&self, provider: Provider) -> Vec<Device> {
        let gpu = self.0.lock().unwrap().clone();
        match provider {
            Provider::Cpu => vec![mint_studio_stems::device::cpu_device()],
            p if p == gpu.provider => vec![gpu],
            _ => Vec::new(),
        }
    }

    fn ort_version(&self, _: &Path) -> Result<String, SplitError> {
        Ok("1.32.0".into())
    }
}

fn passing(device: &Device, model_id: &str, sha256: &str, rtf: f64) -> BenchResult {
    BenchResult {
        provider: device.provider,
        device: device.bench_device(),
        ort_version: "1.32.0".into(),
        model_id: model_id.into(),
        model_sha256: sha256.into(),
        status: BenchStatus::Ok,
        error_code: None,
        reason: None,
        timeout_seconds: 120,
        first_chunk_seconds: Some(0.2),
        steady_chunk_seconds: Some(0.1),
        projected_rtf: Some(rtf),
        peak_vram_mb: None,
        blacklisted: (device.provider != Provider::Cpu).then_some(false),
        measured_at: "2026-12-17T10:00:00Z".into(),
    }
}

#[test]
fn a_paused_gpu_session_counts_as_free_vram_when_deciding_to_keep_it() {
    let rig = Rig::new();
    let provider = os_order()[0];
    let models = rig.dir.path().join("models");
    let json = fs::read_to_string(models.join("small.json")).unwrap().replace(r#""providers": ["cpu"]"#, &format!(r#""providers": ["{provider}", "cpu"]"#));
    fs::write(models.join("small.json"), json).unwrap();
    let library = fs::read_dir(rig.dir.path().join("runtime/cpu")).unwrap().next().unwrap().unwrap().file_name();
    fs::create_dir_all(rig.dir.path().join("runtime").join(provider.as_str())).unwrap();
    fs::write(rig.dir.path().join("runtime").join(provider.as_str()).join(library), b"x").unwrap();
    let gpu = Arc::new(Mutex::new(Device { provider, index: 0, name: "Test GPU".into(), driver_version: "1.0".into(), vram_total_mb: Some(1000), vram_free_mb: Some(900), integrated: false }));
    let sha = hash_file(&models.join("small.onnx")).unwrap();
    let store = BenchStore::new(Cache::new(&rig.dir.path().join("cache")).bench_path());
    store.put(passing(&gpu.lock().unwrap(), "small", &sha, 50.0)).unwrap();
    store.put(passing(&mint_studio_stems::device::cpu_device(), "small", &sha, 1.0)).unwrap();
    let config = EngineConfig {
        cache_dir: rig.dir.path().join("cache"),
        models_dir: models,
        runtime_dir: rig.dir.path().join("runtime"),
        worker: worker(),
        bench_timeout: Duration::from_secs(5),
        format: AudioFormat::Flac,
        fault: None,
    };
    let engine = Engine::with_backend(config, Box::new(SharedGpu(gpu.clone())), Arc::new(FakeLoader { loads: rig.loads.clone(), delay: Duration::from_millis(15), fail: false })).unwrap();
    let queue = Queue::new(Arc::new(engine));

    let (a, deck) = (rig.track("a.wav", 220.0, 1.0), rig.track("deck.wav", 440.0, 0.5));
    rig.submit_batch(&queue, "prep", "small", &[("a", &a)]).unwrap();
    rig.wait("the item to split", |log| job_events(log, "prep:a").iter().any(|e| matches!(e, EventKind::Progress { fraction, .. } if *fraction > 0.0)));
    // The batch's own session now occupies the GPU: 50 MB free, the model needs 100 MB.
    gpu.lock().unwrap().vram_free_mb = Some(50);
    queue.submit("deck-1", JobRequest { input: Input::Path(deck), model_id: "small".into(), hop_percent: None, provider: None }, Priority::Deck, rig.emit_job()).unwrap();
    let log = rig.wait("the batch", batch_ended("prep"));

    assert!(matches!(job_events(&log, "prep:a").first(), Some(EventKind::Started { provider: p, .. }) if *p == provider));
    assert!(job_events(&log, "prep:a").contains(&&EventKind::Suspended { reason: SuspendReason::DeckLoad, session_kept: true }), "{log:#?}");
    assert!(matches!(job_events(&log, "deck-1").first(), Some(EventKind::Started { provider: p, .. }) if *p == provider), "the deck job runs on the kept session's GPU");
    assert_eq!(rig.loads(), ["small"], "one session for the batch and the deck job");
}
