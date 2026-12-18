//! The engine host speaks the protocol verbatim: what it sends to the webview validates against `engine-event`, and the commands the host tests use validate against `engine-command`.
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jsonschema::{Resource, Validator};
use mint_studio_app_lib::engine_host::{EngineHost, Outgoing, Pump, Status};
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::{Engine, EngineConfig};
use serde_json::{json, Value};

const RATE: u32 = 44_100;
const HASH: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn schemas() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../schemas")
}

fn validator(name: &str) -> Validator {
    let read = |n: &str| -> Value { serde_json::from_str(&std::fs::read_to_string(schemas().join(format!("{n}.schema.json"))).unwrap()).unwrap() };
    let mut options = jsonschema::options();
    for shared in ["engine-cache-ref", "engine-clip-ref", "engine-command"] {
        options = options.with_resource(format!("https://mint-studio.dev/schemas/{shared}.schema.json"), Resource::from_contents(read(shared)).unwrap());
    }
    options.build(&read(name)).unwrap()
}

fn cache() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-host");
    std::fs::remove_dir_all(&dir).ok();
    let stems = dir.join("stems").join(HASH).join("demo");
    std::fs::create_dir_all(&stems).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (name, tone) in names.iter().zip([220.0f32, 440.0, 880.0, 1760.0]) {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut writer = hound::WavWriter::create(stems.join(name), spec).unwrap();
        for i in 0..RATE * 6 {
            let v = 0.2 * (TAU * tone * i as f32 / RATE as f32).sin();
            writer.write_sample(v).unwrap();
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
    }
    let meta = format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"demo","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":6.0}}"#, serde_json::to_string(&names).unwrap());
    std::fs::write(stems.join("meta.json"), meta).unwrap();
    std::fs::write(stems.join("done"), "").unwrap();
    dir
}

/// An offline engine only advances when it is rendered; this stands in for the audio callback.
struct Render;
impl Pump for Render {
    fn before(&mut self, engine: &mut Engine) {
        let _ = engine.render(256);
    }
}

fn command(seq: u64, body: Value) -> String {
    let mut c = json!({"v": 1, "seq": seq, "client": "ui"});
    c.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
    assert!(validator("engine-command").is_valid(&c), "not a valid command: {c}");
    c.to_string()
}

#[test]
fn commands_in_events_out_all_schema_valid_and_batched() {
    let seen: Arc<Mutex<Vec<Vec<Value>>>> = Arc::default();
    let statuses: Arc<Mutex<Vec<Status>>> = Arc::default();
    let (batches, states) = (seen.clone(), statuses.clone());
    let sink = Arc::new(move |out: Outgoing| match out {
        Outgoing::Batch(events) => batches.lock().unwrap().push(events),
        Outgoing::Status(status) => states.lock().unwrap().push(status),
    });
    let dir = cache();
    let host = EngineHost::start(move || Engine::open(EngineConfig { cache: dir, request: StreamRequest { buffer_frames: 256, sample_rate: RATE, ..StreamRequest::default() } }, Offline).map_err(|e| e.to_string()), vec![Box::new(Render)], sink);

    let wait = |what: &str, done: &dyn Fn(&[Vec<Value>]) -> bool| {
        let until = Instant::now() + Duration::from_secs(15);
        while !done(&seen.lock().unwrap()) {
            assert!(Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let has = |name: &'static str| move |all: &[Vec<Value>]| all.iter().flatten().any(|e| e["event"] == name);

    assert!(matches!(host.status(), Status::Connected { .. }) || { std::thread::sleep(Duration::from_millis(200)); matches!(host.status(), Status::Connected { .. }) });
    let Status::Connected { stream } = host.status() else { unreachable!() };
    assert_eq!((stream["sample_rate"].as_u64(), stream["realtime"].as_bool()), (Some(u64::from(RATE)), Some(false)), "{stream}");
    host.send(command(100, json!({"cmd": "hello", "protocol": {"major": 1, "minor": 0}}))).unwrap();
    wait("hello", &has("hello"));
    let beats: Vec<f64> = (0..40).map(|i| f64::from(i) * 0.5).collect();
    host.send(command(1, json!({"cmd": "state.subscribe", "id": "s1", "paths": ["deck.1.play"], "rate_hz": 30}))).unwrap();
    host.send(command(2, json!({"cmd": "deck.load", "deck": 1, "track": {"plugin_id": "p", "track_id": "t"}, "stems": {"track_hash": HASH, "model_id": "demo"}, "beat_grid": {"beats": beats, "bpm": 120, "downbeat_index": 0}, "prepare": true}))).unwrap();
    wait("deck.ready", &has("deck.ready"));
    host.send(command(3, json!({"cmd": "deck.play", "deck": 1}))).unwrap();
    host.send(command(4, json!({"cmd": "deck.tempo", "deck": 1, "ratio": 1.05}))).unwrap();
    wait("a playing deck.state", &|all| all.iter().flatten().any(|e| e["event"] == "deck.state" && e["playing"] == true));
    host.send(r#"{"v":1,"seq":5,"client":"ui","cmd":"deck.play","deck":9}"#.into()).unwrap();
    wait("the rejection", &has("error"));

    let schema = validator("engine-event");
    let all = seen.lock().unwrap();
    for event in all.iter().flatten() {
        assert!(schema.is_valid(event), "not a valid event: {event}");
    }
    let acks: Vec<u64> = all.iter().flatten().filter(|e| e["event"] == "ack").filter_map(|e| e["seq"].as_u64()).collect();
    assert!(acks.contains(&3) && acks.contains(&4), "{acks:?}");
    let error = all.iter().flatten().find(|e| e["event"] == "error").unwrap();
    assert!(error["code"] == "no_such_deck" || error["code"] == "invalid_value", "{error}");
    for batch in all.iter() {
        let per_deck = batch.iter().filter(|e| e["event"] == "deck.state" && e["deck"] == 1).count();
        assert!(per_deck <= 1, "a batch carries only the newest deck.state of a deck");
        assert!(batch.iter().filter(|e| e["event"] == "meter").count() <= 1);
    }
}

#[test]
fn an_engine_that_cannot_open_is_reported_not_faked() {
    let statuses: Arc<Mutex<Vec<Status>>> = Arc::default();
    let states = statuses.clone();
    let sink = Arc::new(move |out: Outgoing| {
        if let Outgoing::Status(status) = out {
            states.lock().unwrap().push(status);
        }
    });
    let host = EngineHost::start(|| Err("no audio device".to_owned()), Vec::new(), sink);
    let until = Instant::now() + Duration::from_secs(5);
    while !matches!(host.status(), Status::Unavailable { ref reason } if reason.contains("no audio device")) {
        assert!(Instant::now() < until, "status stayed {:?}", host.status());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(statuses.lock().unwrap().iter().any(|s| matches!(s, Status::Unavailable { reason } if reason.contains("no audio device"))));
}
