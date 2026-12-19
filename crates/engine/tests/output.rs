//! Starting without a device, attaching and detaching one, and losing it (docs/engine-protocol.md, Output backend rules).
use mint_studio_engine::backend::{BackendError, Device, OutputBackend, Pace, Render, RenderFactory, Stream, StreamInfo, StreamRequest};
use mint_studio_engine::protocol::{DeviceChangeReason, DeviceRole, ErrorCode, Event, EventBody, Feature, Host, Mode, OutputMode};
use mint_studio_engine::{Engine, EngineConfig};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// What the fictional sound card does when it is opened.
struct Card {
    /// The rate it runs at, or `None` when it will not open.
    rate: Option<u32>,
    opened: u32,
    lost: Arc<AtomicBool>,
}

/// A host with one fictional sound card that renders 256-frame blocks on a thread, like a device.
#[derive(Clone)]
struct Fake(Arc<Mutex<Card>>);

struct FakeStream {
    info: StreamInfo,
    lost: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

impl Stream for FakeStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }

    fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }
}

impl OutputBackend for Fake {
    fn open(&self, request: &StreamRequest, device: Option<&str>, render: RenderFactory) -> Result<Box<dyn Stream>, BackendError> {
        let mut card = self.0.lock().unwrap();
        let Some(rate) = card.rate else { return Err(BackendError::new(ErrorCode::DeviceNotFound, "the card is unplugged")) };
        if device.is_some_and(|id| id != "card") {
            return Err(BackendError::new(ErrorCode::DeviceNotFound, "no such card"));
        }
        let mut render: Render = render(rate, Pace::Device)?;
        card.opened += 1;
        card.lost.store(false, Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        let (lost, halt) = (card.lost.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let mut block = vec![0f32; 512];
            while !halt.load(Relaxed) {
                render(&mut block);
                std::thread::sleep(Duration::from_secs_f64(256.0 / rate as f64));
            }
        });
        let info = StreamInfo {
            host: Some(Host::Alsa),
            mode: OutputMode::Shared,
            realtime: true,
            device_id: "card".into(),
            name: "Fictional card".into(),
            sample_rate: rate,
            requested_frames: request.buffer_frames,
            granted_frames: 256,
            reported_latency_ms: 5.3,
            fallback_from: None,
            realtime_priority: false,
        };
        Ok(Box::new(FakeStream { info, lost, stop, thread: Some(thread) }))
    }

    /// The card while it is plugged in.
    fn devices(&self) -> Vec<Device> {
        let card = self.0.lock().unwrap();
        card.rate
            .map(|rate| Device { id: "card".into(), name: "Fictional card".into(), is_default: true, channels: 2, modes: vec![Mode::Shared], min_frames: 256, default_frames: 256, rates: vec![rate], exclusive_formats: Vec::new() })
            .into_iter()
            .collect()
    }

    fn host(&self) -> Option<Host> {
        Some(Host::Alsa)
    }
}

fn fake(rate: Option<u32>) -> Fake {
    Fake(Arc::new(Mutex::new(Card { rate, opened: 0, lost: Arc::new(AtomicBool::new(false)) })))
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("output-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open(cache: &Path, backend: Fake) -> Engine {
    let request = StreamRequest { sample_rate: 48_000, ..StreamRequest::default() };
    Engine::open(EngineConfig { cache: cache.to_path_buf(), request }, backend).unwrap()
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

/// Polls until an event matches; the stream renders on its own thread.
fn until(engine: &mut Engine, wanted: impl Fn(&EventBody) -> bool) -> Event {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Some(event) = engine.poll().into_iter().find(|e| wanted(&e.body)) {
            return event;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the event did not come");
}

fn output_state(engine: &mut Engine) -> EventBody {
    until(engine, |e| matches!(e, EventBody::OutputState { .. })).body
}

/// A one-second 440 Hz mix as a wav file at `rate`.
fn mix(dir: &Path, rate: u32) -> PathBuf {
    let path = dir.join("mix.wav");
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for i in 0..rate {
        let v = (8000.0 * (TAU * 440.0 * i as f32 / rate as f32).sin()) as i16;
        writer.write_sample(v).unwrap();
        writer.write_sample(v).unwrap();
    }
    writer.finalize().unwrap();
    path
}

#[test]
fn without_a_device_the_engine_runs_on_the_null_backend_in_real_time() {
    let cache = scratch("null");
    let mut engine = open(&cache, fake(None));
    assert_eq!(engine.info().mode, OutputMode::None);
    match output_state(&mut engine) {
        EventBody::OutputState { host, mode, master, cue, sample_rate, granted_frames, reported_latency_ms, .. } => {
            assert_eq!((host, mode, master, cue, sample_rate, granted_frames, reported_latency_ms.get()), (None, OutputMode::None, None, None, 48_000, 256, 0.0));
        }
        _ => unreachable!(),
    }
    engine.handle_text(&command(1, r#""cmd":"hello","protocol":{"major":1,"minor":2}"#));
    let EventBody::Hello { features: Some(features), decks, grid, .. } = until(&mut engine, |e| matches!(e, EventBody::Hello { .. })).body else { panic!("hello lists features") };
    assert!(features.contains(&Feature::OutputNone) && features.contains(&Feature::MixLoad) && features.contains(&Feature::Clock));
    assert_eq!((decks.map(|d| d.get()), grid.map(|g| (g.rows.get(), g.columns.get()))), (Some(4), Some((8, 8))));
    // The clock runs in real time with nothing attached.
    let (start, frame) = (Instant::now(), engine.frame());
    std::thread::sleep(Duration::from_millis(1000));
    let advanced = (engine.frame() - frame) as f64 / start.elapsed().as_secs_f64();
    println!("null backend: {advanced:.0} frames per second at 48000 Hz");
    assert!((advanced - 48_000.0).abs() < 48_000.0 * 0.05, "{advanced} frames per second");
    // Decks load on a worker and play as with a device.
    let path = mix(&cache, 48_000);
    engine.handle_text(&command(2, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"mix":{{"path":{:?},"track_hash":"{HASH}"}}"#, path.to_str().unwrap())));
    until(&mut engine, |e| matches!(e, EventBody::DeckLoaded { .. }));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    std::thread::sleep(Duration::from_millis(300));
    let position = |engine: &mut Engine| match until(engine, |e| matches!(e, EventBody::DeckState { playing: true, .. })).body {
        EventBody::DeckState { position_frame, .. } => position_frame,
        _ => unreachable!(),
    };
    assert!(position(&mut engine) > 4800, "the deck plays on the null backend");
}

#[test]
fn a_device_attaches_with_its_rate_while_nothing_is_loaded_and_detaches_to_none() {
    let cache = scratch("attach");
    let card = fake(None);
    let mut engine = open(&cache, card.clone());
    output_state(&mut engine);
    card.0.lock().unwrap().rate = Some(44_100);
    engine.handle_text(&command(1, r#""cmd":"output.configure","master":{"device_id":"card"}"#));
    let events: Vec<EventBody> = engine.poll().into_iter().map(|e| e.body).collect();
    assert!(events.iter().any(|e| matches!(e, EventBody::Hello { sample_rate: 44_100, .. })), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, EventBody::Ack { seq: 1, .. })));
    match output_state(&mut engine) {
        EventBody::OutputState { host, mode, master, sample_rate, .. } => {
            assert_eq!((host, mode, master.map(|m| m.device_id.as_str().to_owned()), sample_rate), (Some(Host::Alsa), OutputMode::Shared, Some("card".into()), 44_100));
        }
        _ => unreachable!(),
    }
    let frame = engine.frame();
    engine.handle_text(&command(2, r#""cmd":"output.configure","mode":"none""#));
    assert!(matches!(output_state(&mut engine), EventBody::OutputState { mode: OutputMode::None, sample_rate: 44_100, .. }));
    assert!(engine.frame() >= frame, "the frame count never goes back");
    // With a deck loaded the engine keeps its rate, and a card at another rate is refused.
    let path = mix(&cache, 44_100);
    engine.handle_text(&command(3, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"mix":{{"path":{:?},"track_hash":"{HASH}"}}"#, path.to_str().unwrap())));
    until(&mut engine, |e| matches!(e, EventBody::DeckLoaded { .. }));
    card.0.lock().unwrap().rate = Some(48_000);
    engine.handle_text(&command(4, r#""cmd":"output.configure","mode":"shared""#));
    let error = until(&mut engine, |e| matches!(e, EventBody::Error { .. }));
    assert!(matches!(error.body, EventBody::Error { code: ErrorCode::FormatUnsupported, seq: Some(4), .. }));
    assert_eq!(engine.info().mode, OutputMode::None);
    engine.handle_text(&command(5, r#""cmd":"output.configure","sample_rate":48000"#));
    assert!(matches!(until(&mut engine, |e| matches!(e, EventBody::Error { .. })).body, EventBody::Error { code: ErrorCode::UnsupportedCommand, seq: Some(5), .. }));
}

#[test]
fn a_lost_device_moves_to_the_default_device_or_to_none() {
    let cache = scratch("lost");
    let card = fake(Some(48_000));
    let mut engine = open(&cache, card.clone());
    assert_eq!(engine.info().mode, OutputMode::Shared);
    let lost = card.0.lock().unwrap().lost.clone();
    lost.store(true, Relaxed);
    let event = until(&mut engine, |e| matches!(e, EventBody::DeviceLost { .. }));
    assert!(matches!(event.body, EventBody::DeviceLost { role: DeviceRole::Master, fallback_device_id: Some(ref id), .. } if id.as_str() == "card"));
    assert_eq!(card.0.lock().unwrap().opened, 2);
    card.0.lock().unwrap().rate = None;
    lost.store(true, Relaxed);
    let event = until(&mut engine, |e| matches!(e, EventBody::DeviceLost { .. }));
    assert!(matches!(event.body, EventBody::DeviceLost { fallback_device_id: None, .. }));
    assert!(matches!(output_state(&mut engine), EventBody::OutputState { mode: OutputMode::None, host: None, .. }));
    let frame = engine.frame();
    std::thread::sleep(Duration::from_millis(50));
    assert!(engine.frame() > frame, "the clock never stops");
}

#[test]
fn a_loaded_pad_keeps_the_engine_rate() {
    let cache = scratch("pad-rate");
    let card = fake(None);
    let mut engine = open(&cache, card.clone());
    output_state(&mut engine);
    // A one-second clip of two beats at 120 bpm, at the engine's 48 kHz.
    let path = mix(&cache, 48_000);
    engine.handle_text(&command(1, &format!(r#""cmd":"clip.load","row":1,"column":1,"clip":{{"path":{:?},"bpm":120,"beats":2}}"#, path.to_str().unwrap())));
    until(&mut engine, |e| matches!(e, EventBody::ClipState { .. }));
    card.0.lock().unwrap().rate = Some(44_100);
    engine.handle_text(&command(2, r#""cmd":"output.configure","master":{"device_id":"card"}"#));
    let error = until(&mut engine, |e| matches!(e, EventBody::Error { .. } | EventBody::Ack { seq: 2, .. }));
    assert!(matches!(error.body, EventBody::Error { code: ErrorCode::FormatUnsupported, seq: Some(2), .. }), "{error:?}");
    assert!(matches!(output_state(&mut engine), EventBody::OutputState { mode: OutputMode::None, sample_rate: 48_000, .. }));
}

#[test]
fn a_lost_device_takes_its_role_back_when_it_returns() {
    let cache = scratch("restored");
    let card = fake(Some(48_000));
    let mut engine = open(&cache, card.clone());
    output_state(&mut engine);
    // Unplugged: nothing to fall back to, so the clock runs on the null backend.
    card.0.lock().unwrap().rate = None;
    card.0.lock().unwrap().lost.store(true, Relaxed);
    let event = until(&mut engine, |e| matches!(e, EventBody::DeviceLost { .. }));
    assert!(matches!(event.body, EventBody::DeviceLost { role: DeviceRole::Master, fallback_device_id: None, .. }));
    assert!(matches!(output_state(&mut engine), EventBody::OutputState { mode: OutputMode::None, .. }));
    // Plugged back in: the master moves back to it.
    card.0.lock().unwrap().rate = Some(48_000);
    let event = until(&mut engine, |e| matches!(e, EventBody::DeviceChanged { .. }));
    assert!(matches!(event.body, EventBody::DeviceChanged { role: DeviceRole::Master, reason: DeviceChangeReason::Restored, ref device_id } if device_id.as_str() == "card"), "{event:?}");
    assert!(matches!(output_state(&mut engine), EventBody::OutputState { mode: OutputMode::Shared, .. }));
    assert_eq!(card.0.lock().unwrap().opened, 2);
}

#[test]
fn a_device_the_user_replaced_is_not_restored() {
    let cache = scratch("not-restored");
    let card = fake(Some(48_000));
    let mut engine = open(&cache, card.clone());
    output_state(&mut engine);
    card.0.lock().unwrap().rate = None;
    card.0.lock().unwrap().lost.store(true, Relaxed);
    until(&mut engine, |e| matches!(e, EventBody::DeviceLost { .. }));
    engine.handle_text(&command(1, r#""cmd":"output.configure","mode":"none""#));
    until(&mut engine, |e| matches!(e, EventBody::Ack { seq: 1, .. }));
    card.0.lock().unwrap().rate = Some(48_000);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        assert!(!engine.poll().iter().any(|e| matches!(e.body, EventBody::DeviceChanged { .. })), "the user chose no device");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(engine.info().mode, OutputMode::None);
}
