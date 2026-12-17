//! Controller traces through the dispatcher drive a real offline engine, and engine state flows back
//! as LED feedback through subscriptions.
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::protocol::EventBody;
use mint_studio_engine::{Engine, EngineConfig};
use mint_studio_hardware::catalog::Catalog;
use mint_studio_hardware::engine_link::{link, state_changes, EngineBridge, EngineEnd};
use mint_studio_hardware::ports::{InputHandler, MidiBackend, MidiOut};
use mint_studio_hardware::registry::{load_dir, Origin, Registry};
use mint_studio_hardware::{Command, ControlSink, ControlValue, Notice, Runtime, Settings};

const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RATE: u32 = 44_100;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn cache() -> PathBuf {
    let cache = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-link");
    fs::remove_dir_all(&cache).ok();
    let dir = cache.join("stems").join(HASH).join("demo");
    fs::create_dir_all(&dir).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (name, tone) in names.iter().zip([220.0f32, 440.0, 880.0, 1760.0]) {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut writer = hound::WavWriter::create(dir.join(name), spec).unwrap();
        for i in 0..RATE as usize * 6 {
            let v = 0.2 * (TAU * tone * i as f32 / RATE as f32).sin();
            writer.write_sample(v).unwrap();
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
    }
    let meta = format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"demo","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":6.0}}"#, serde_json::to_string(&names).unwrap());
    fs::write(dir.join("meta.json"), meta).unwrap();
    fs::write(dir.join("done"), "").unwrap();
    cache
}

#[derive(Clone, Default)]
struct Wire {
    ports: Arc<Mutex<Vec<String>>>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
}

struct Fake(Wire);
struct FakeOut(Wire);

impl MidiOut for FakeOut {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.sent.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }
}

impl MidiBackend for Fake {
    fn input_ports(&mut self) -> Result<Vec<String>, String> {
        Ok(self.0.ports.lock().unwrap().clone())
    }
    fn output_ports(&mut self) -> Result<Vec<String>, String> {
        self.input_ports()
    }
    fn open_input(&mut self, _: usize, _: &str, _: InputHandler) -> Result<Box<dyn Send>, String> {
        Ok(Box::new(()))
    }
    fn open_output(&mut self, _: usize, _: &str) -> Result<Box<dyn MidiOut>, String> {
        Ok(Box::new(FakeOut(self.0.clone())))
    }
}

struct Rig {
    engine: Engine,
    end: EngineEnd,
    rt: Runtime,
    notices: Receiver<Notice>,
    wire: Wire,
    device: u64,
    seen: HashMap<String, ControlValue>,
    errors: Vec<String>,
    sink: EngineBridge,
    position: u64,
}

impl Rig {
    fn new() -> Self {
        let request = StreamRequest { buffer_frames: 256, sample_rate: RATE, ..StreamRequest::default() };
        let mut engine = Engine::open(EngineConfig { cache: cache(), request }, Offline).unwrap();
        let load = format!(
            r#"{{"v":1,"seq":1,"client":"test","cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":{:?},"bpm":120,"downbeat_index":0}},"prepare":true}}"#,
            (0..12).map(|i| i as f64 * 0.5).collect::<Vec<_>>()
        );
        engine.handle_text(&load);
        let start = Instant::now();
        loop {
            engine.render(256).unwrap();
            if engine.poll().iter().any(|e| matches!(e.body, EventBody::DeckReady { .. })) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "deck never became ready");
            std::thread::sleep(Duration::from_millis(1));
        }
        engine.handle_text(r#"{"v":1,"seq":2,"client":"test","cmd":"state.subscribe","id":"probe","paths":["deck.1.play","deck.1.tempo","deck.1.stem.voice.gain","deck.1.hotcue.1.active"],"rate_hz":120}"#);

        let catalog = Catalog::from_json(&fs::read_to_string(root().join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap()).unwrap();
        let (mappings, failed) = load_dir(&root().join("mappings"), Origin::Shipped, &catalog).unwrap();
        assert!(failed.is_empty());
        let (bridge, end) = link();
        let wire = Wire::default();
        let (notices_tx, notices) = channel();
        let (commands, _unused) = channel();
        let rt = Runtime::new(Box::new(Fake(wire.clone())), Box::new(bridge.clone()), Box::new(bridge.clone()), Registry::new(mappings), Settings::default(), notices_tx, commands);
        let mut rig = Self { engine, end, rt, notices, wire, device: 0, seen: HashMap::new(), errors: Vec::new(), sink: bridge, position: 0 };
        rig.wire.ports.lock().unwrap().push("Mint Virtual Controller".into());
        for _ in 0..2 {
            rig.rt.poll_ports(Instant::now());
        }
        let Notice::DeviceConnected { device, .. } = rig.notices.try_recv().expect("the controller connects") else { panic!("expected DeviceConnected") };
        rig.device = device;
        rig.settle();
        rig
    }

    /// One round trip: queued writes into the engine, audio rendered, engine events back to the hardware.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.end.apply(&mut self.engine);
            for _ in 0..8 {
                self.engine.render(256).unwrap();
            }
            std::thread::sleep(Duration::from_millis(40));
            let events = self.engine.poll();
            for event in &events {
                match &event.body {
                    EventBody::Error { message, .. } => self.errors.push(message.as_str().to_string()),
                    EventBody::DeckState { position_frame, .. } => self.position = *position_frame,
                    _ => {}
                }
            }
            for rejection in self.end.rejections(&events) {
                self.rt.handle(Instant::now(), Command::Rejected(rejection));
            }
            for change in state_changes(&events) {
                if change.subscription == "probe" {
                    self.seen.extend(change.changes.clone());
                }
                self.rt.handle(Instant::now(), Command::State(change));
            }
            self.rt.tick(Instant::now());
        }
    }

    fn midi(&mut self, bytes: &[u8]) {
        self.rt.handle(Instant::now(), Command::Midi { device: self.device, at: Instant::now(), bytes: bytes.to_vec() });
    }

    fn number_or_flag(&self, path: &str) -> bool {
        matches!(self.seen.get(path), Some(ControlValue::Bool(true)))
    }

    fn number(&self, path: &str) -> f64 {
        self.seen.get(path).and_then(ControlValue::as_number).unwrap_or_else(|| panic!("no value for {path}"))
    }
}

#[test]
fn controller_trace_drives_the_engine_and_the_engine_lights_the_controller() {
    let mut rig = Rig::new();
    let lit = |rig: &Rig, bytes: &[u8]| rig.wire.sent.lock().unwrap().iter().any(|m| m == bytes);

    // play: a toggle note, and the engine's deck.1.play comes back as the LED.
    assert_eq!(rig.number_or_flag("deck.1.play"), false);
    rig.midi(&[0x90, 0x00, 0x7F]);
    rig.midi(&[0x80, 0x00, 0x00]);
    rig.settle();
    assert_eq!(rig.number_or_flag("deck.1.play"), true);
    assert!(lit(&rig, &[0x90, 0x00, 0x7F]), "play LED on: {:?} errors {:?}", rig.wire.sent.lock().unwrap(), rig.errors);
    rig.settle();
    assert!(rig.position > 0, "the deck is playing");

    // stem gain: pickup waits for the fader to reach the engine's value, then follows it.
    rig.midi(&[0xB0, 0x40, 0x00]);
    rig.settle();
    assert!((rig.number("deck.1.stem.voice.gain") - 1.0).abs() < 1e-6, "pickup holds the write back");
    rig.midi(&[0xB0, 0x40, 0x55]);
    rig.settle();
    assert!((rig.number("deck.1.stem.voice.gain") - 85.0 / 127.0 * 1.5).abs() < 1e-3);

    // tempo: a 14-bit fader at full travel is the top of the range.
    rig.midi(&[0xB0, 0x01, 0x7F]);
    rig.midi(&[0xB0, 0x21, 0x7F]);
    rig.settle();
    assert!((rig.number("deck.1.tempo") - 1.08).abs() < 1e-3, "{}", rig.number("deck.1.tempo"));

    // hot cue: set it from the engine side, jump away, trigger it from the controller.
    rig.engine.handle_text(r#"{"v":1,"seq":900,"client":"test","cmd":"deck.hotcue.set","deck":1,"index":1}"#);
    rig.engine.handle_text(r#"{"v":1,"seq":901,"client":"test","cmd":"deck.seek","deck":1,"to":{"beat":8}}"#);
    rig.settle();
    rig.midi(&[0x90, 0x30, 0x7F]);
    rig.midi(&[0x80, 0x30, 0x00]);
    rig.settle();
    assert!(rig.position < 44_100 * 3, "the hot cue pulled the playhead back, now at {}", rig.position);

    // A refused write comes back as a notice naming it.
    assert!(rig.errors.is_empty(), "engine errors: {:?}", rig.errors);
    rig.sink.control_set("deck.1.level", ControlValue::Number(1.0));
    rig.settle();
    let rejected = rig.notices.try_iter().find_map(|n| if let Notice::Rejected(r) = n { Some(r) } else { None }).expect("a rejection notice");
    assert_eq!((rejected.request.as_str(), rejected.code.as_str()), ("control.set deck.1.level", "control_read_only"));
    rig.errors.clear();
    assert!(rig.errors.is_empty(), "engine errors: {:?}", rig.errors);
}
