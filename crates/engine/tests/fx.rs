//! Effects end to end on the offline backend (docs/engine-protocol.md, Effects): the catalog, the master bus,
//! `deck.fx.release`, beat-synced units on the deck's and the clock's tempo, and bit-transparent bypass.
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::protocol::{ControlValue, ErrorCode, Event, EventBody, FxUnitInfo};
use mint_studio_engine::{Effect, Engine, EngineConfig, FxContext};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

const HASH: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const RATE: u32 = 44_100;
/// Frames in one beat of the generated track at 120 bpm.
const BEAT: u64 = RATE as u64 / 2;
const TONES: [f32; 4] = [220.0, 440.0, 880.0, 1760.0];

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("fx-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A finished cache entry of six seconds: one tone per stem.
fn entry(cache: &Path) {
    let dir = cache.join("stems").join(HASH).join("demo");
    std::fs::create_dir_all(&dir).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (name, tone) in names.iter().zip(TONES) {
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
    std::fs::write(dir.join("meta.json"), meta).unwrap();
    std::fs::write(dir.join("done"), "").unwrap();
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

/// An offline engine with the track on deck 1 (120 bpm, a beat every half second from frame 0) and, if asked, on deck
/// 2 without a beat grid.
fn engine(name: &str, gridless_deck_2: bool) -> Engine {
    let cache = scratch(name);
    entry(&cache);
    let request = StreamRequest { buffer_frames: 256, sample_rate: RATE, ..StreamRequest::default() };
    let mut engine = Engine::open(EngineConfig { cache, request }, Offline).unwrap();
    let beats: Vec<f64> = (0..12).map(|i| i as f64 * 0.5).collect();
    engine.handle_text(&command(1, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":{beats:?},"bpm":120,"downbeat_index":0}},"prepare":true"#)));
    if gridless_deck_2 {
        engine.handle_text(&command(2, &format!(r#""cmd":"deck.load","deck":2,"track":{{"plugin_id":"p","track_id":"u"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"prepare":true"#)));
    }
    let errors = errors(&engine.poll());
    assert!(errors.is_empty(), "{errors:?}");
    engine
}

fn errors(events: &[Event]) -> Vec<(ErrorCode, Option<u64>)> {
    events.iter().filter_map(|e| if let EventBody::Error { code, seq, .. } = &e.body { Some((*code, *seq)) } else { None }).collect()
}

fn ack(events: &[Event], seq: u64) -> Option<u64> {
    events.iter().find_map(|e| if let EventBody::Ack { seq: s, applied_frame, .. } = e.body { (s == seq).then_some(applied_frame) } else { None })
}

/// Sends commands and checks that each was accepted.
fn send(engine: &mut Engine, commands: &[&str]) {
    for (n, text) in commands.iter().enumerate() {
        engine.handle_text(&command(100 + n as u64, text));
    }
    let errors = errors(&engine.poll());
    assert!(errors.is_empty(), "{errors:?}");
}

/// Renders in callback-sized pieces, polling after each, and returns the sound and the events.
fn play(engine: &mut Engine, frames: usize) -> (Vec<f32>, Vec<Event>) {
    let (mut sound, mut events) = (Vec::with_capacity(frames * 2), Vec::new());
    for _ in 0..frames.div_ceil(256) {
        sound.extend(engine.render(256).unwrap());
        events.extend(engine.poll());
    }
    (sound, events)
}

/// How much of a tone a signal holds (Goertzel, left channel of interleaved stereo).
fn level(signal: &[f32], tone: f32) -> f32 {
    let w = TAU * tone / RATE as f32;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, frame) in signal.chunks_exact(2).enumerate() {
        re += frame[0] * (w * i as f32).cos();
        im += frame[0] * (w * i as f32).sin();
    }
    2.0 * (re * re + im * im).sqrt() / (signal.len() / 2) as f32
}

fn loudest(signal: &[f32]) -> f32 {
    signal.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn info(json: &str) -> FxUnitInfo {
    serde_json::from_str(json).unwrap()
}

struct Halve;

impl Effect for Halve {
    fn process(&mut self, frame: [f32; 2], _: &FxContext) -> [f32; 2] {
        [frame[0] * 0.5, frame[1] * 0.5]
    }
    fn set_param(&mut self, _: usize, _: f32) {}
    fn reset(&mut self) {}
}

/// Passes the sound through and keeps the beat length and the beat it was last run with.
struct Probe(Arc<[AtomicU64; 2]>);

impl Effect for Probe {
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2] {
        self.0[0].store((context.beat_frames as f64).to_bits(), Relaxed);
        self.0[1].store(context.beat.to_bits(), Relaxed);
        frame
    }
    fn set_param(&mut self, _: usize, _: f32) {}
    fn reset(&mut self) {}
}

fn probe(engine: &Engine, id: &str) -> Arc<[AtomicU64; 2]> {
    let seen = Arc::new([AtomicU64::new(0), AtomicU64::new(0)]);
    let kept = seen.clone();
    engine.register_effect(info(&format!(r#"{{"id":"{id}","name":"Probe","release":false,"params":[]}}"#)), move |_| Box::new(Probe(kept.clone())));
    seen
}

fn seen(probe: &[AtomicU64; 2]) -> (f64, f64) {
    (f64::from_bits(probe[0].load(Relaxed)), f64::from_bits(probe[1].load(Relaxed)))
}

#[test]
fn hello_lists_the_effect_features_and_the_catalog_every_unit() {
    let mut engine = engine("catalog", false);
    engine.register_effect(info(r#"{"id":"test.halve","name":"Halve","release":false,"params":[{"index":1,"name":"Amount","unit":"db","min":-12,"max":0,"default":0.5,"scale":"linear","beat_synced":false}]}"#), |_| Box::new(Halve));
    engine.handle_text(&command(1, r#""cmd":"hello","protocol":{"major":1,"minor":2}"#));
    engine.handle_text(&command(2, r#""cmd":"fx.catalog.query""#));
    let events = engine.poll();
    let features = events.iter().find_map(|e| if let EventBody::Hello { features: Some(features), .. } = &e.body { Some(serde_json::to_value(features).unwrap()) } else { None }).unwrap();
    for wanted in ["fx_catalog", "fx_master", "fx_release"] {
        assert!(features.as_array().unwrap().iter().any(|f| f == wanted), "{wanted} is missing from {features}");
    }
    let catalog = events.iter().find(|e| matches!(e.body, EventBody::FxCatalog { .. })).expect("fx.catalog answers");
    let EventBody::FxCatalog { units } = &catalog.body else { unreachable!() };
    let ids: Vec<&str> = units.iter().map(|unit| unit.id.as_str()).collect();
    assert_eq!(ids, ["echo", "delay", "reverb", "flanger", "phaser", "bitcrush", "gate", "filter-sweep", "test.halve"]);
    assert!(ack(&events, 2).is_some());
    // What the engine sends meets the protocol's rules for the event.
    let again = Event::parse(&serde_json::to_string(catalog).unwrap()).unwrap();
    assert_eq!(&again, catalog);
    engine.handle_text(&command(3, r#""cmd":"fx.catalog.query","at":{"frame":99999}"#));
    assert_eq!(errors(&engine.poll()), [(ErrorCode::UnsupportedCommand, Some(3))]);
}

#[test]
fn a_released_echo_rings_out_after_the_deck_pauses_on_its_next_beat() {
    let mut engine = engine("release", false);
    send(&mut engine, &[r#""cmd":"deck.fx.unit","deck":1,"slot":2,"unit":"echo""#, r#""cmd":"deck.fx.mix","deck":1,"slot":2,"mix":0.5"#, r#""cmd":"deck.fx.on","deck":1,"slot":2,"on":true"#]);
    engine.handle_text(&command(10, r#""cmd":"deck.play","deck":1"#));
    let (_, events) = play(&mut engine, RATE as usize * 6 / 10);
    let started = ack(&events, 10).unwrap();
    engine.handle_text(&command(11, r#""cmd":"control.set","path":"deck.1.fx.2.release","value":true"#));
    let tail_start = engine.frame();
    let (tail, events) = play(&mut engine, RATE as usize * 12);
    let released = ack(&events, 11).expect("the release is acknowledged when it fires");
    assert_eq!((released - started) % BEAT, 0, "the deck paused on a beat: {} beats in", (released - started) as f64 / BEAT as f64);
    assert_eq!(released - started, 2 * BEAT, "the next beat after 0.6 s is the second");
    let from = ((released - tail_start + 64) * 2) as usize;
    // The dry deck is gone after its fade; the echo repeats it, a quarter second apart, and dies away.
    let ringing = &tail[from + RATE as usize / 10 * 2..from + RATE as usize * 2];
    assert!(level(ringing, 440.0) > 0.002, "the echo rings on after the pause");
    let last = tail.iter().rposition(|s| *s != 0.0).unwrap() / 2;
    assert!(last > RATE as usize, "the tail lasted {} s", last as f32 / RATE as f32);
    assert!(last < RATE as usize * 10, "the tail and its −90 dBFS hold ended by {} s", last as f32 / RATE as f32);
    std::thread::sleep(Duration::from_millis(120));
    let playing = engine.poll().iter().rev().find_map(|e| if let EventBody::DeckState { deck, playing, .. } = e.body { (deck.get() == 1).then_some(playing) } else { None });
    assert_eq!(playing, Some(false), "the release is reported as a pause");
}

#[test]
fn a_plain_pause_silences_what_a_release_lets_ring() {
    let mut engine = engine("pause", false);
    send(&mut engine, &[r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"echo""#, r#""cmd":"deck.fx.mix","deck":1,"slot":1,"mix":0.5"#, r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":true"#, r#""cmd":"deck.play","deck":1"#]);
    play(&mut engine, RATE as usize / 2);
    send(&mut engine, &[r#""cmd":"deck.pause","deck":1"#]);
    let (after, _) = play(&mut engine, RATE as usize);
    assert!(after[256 * 2..].iter().all(|s| *s == 0.0), "a pause fades the channel, tail and all");
}

#[test]
fn the_tail_goes_through_the_fader_and_a_new_play_takes_over() {
    let mut engine = engine("release-fader", false);
    send(&mut engine, &[r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"delay""#, r#""cmd":"deck.fx.param","deck":1,"slot":1,"param":2,"value":0.9"#, r#""cmd":"deck.fx.mix","deck":1,"slot":1,"mix":0.5"#, r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":true"#, r#""cmd":"deck.play","deck":1"#]);
    play(&mut engine, RATE as usize / 2);
    send(&mut engine, &[r#""cmd":"deck.fx.release","deck":1,"slot":1"#]);
    let (tail, _) = play(&mut engine, RATE as usize * 3 / 2);
    assert!(loudest(&tail[tail.len() - 2048..]) > 0.01, "the delay still rings a second after the pause");
    send(&mut engine, &[r#""cmd":"mixer.deck.fader","deck":1,"value":0"#]);
    let (faded, _) = play(&mut engine, RATE as usize / 2);
    assert!(loudest(&faded[faded.len() / 2..]) < 1e-4, "the fader applies to the tail");
    send(&mut engine, &[r#""cmd":"mixer.deck.fader","deck":1,"value":1"#, r#""cmd":"deck.play","deck":1"#]);
    let (again, events) = play(&mut engine, RATE as usize / 2);
    assert!(level(&again[again.len() / 2..], 880.0) > 0.1, "the deck plays again");
    assert!(events.iter().any(|e| matches!(e.body, EventBody::DeckState { playing: true, .. })));
}

#[test]
fn only_an_on_slot_whose_unit_rings_out_can_be_released() {
    let mut engine = engine("release-refused", false);
    send(&mut engine, &[r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"flanger""#, r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":true"#, r#""cmd":"deck.fx.unit","deck":1,"slot":2,"unit":"reverb""#]);
    for (seq, slot) in [(1, 1), (2, 2), (3, 3)] {
        engine.handle_text(&command(seq, &format!(r#""cmd":"deck.fx.release","deck":1,"slot":{slot}"#)));
        assert_eq!(errors(&engine.poll()), [(ErrorCode::InvalidValue, Some(seq))], "slot {slot}");
    }
    send(&mut engine, &[r#""cmd":"deck.fx.on","deck":1,"slot":2,"on":true"#]);
    engine.handle_text(&command(4, r#""cmd":"deck.fx.release","deck":1,"slot":2"#));
    let (_, events) = play(&mut engine, 1024);
    assert!(errors(&events).is_empty() && ack(&events, 4).is_some(), "a paused deck releases at once");
}

#[test]
fn an_idle_slot_is_bit_transparent() {
    let script = |with_fx: bool| {
        let mut engine = engine(if with_fx { "bypass-fx" } else { "bypass-plain" }, false);
        if with_fx {
            send(&mut engine, &[r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"reverb""#, r#""cmd":"deck.fx.mix","deck":1,"slot":1,"mix":1"#, r#""cmd":"fx.master.unit","slot":1,"unit":"bitcrush""#, r#""cmd":"fx.master.mix","slot":1,"mix":1"#]);
        }
        send(&mut engine, &[r#""cmd":"deck.play","deck":1"#]);
        let (before, _) = play(&mut engine, RATE as usize / 2);
        if with_fx {
            send(&mut engine, &[r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":true"#, r#""cmd":"fx.master.on","slot":1,"on":true"#]);
        }
        let (during, _) = play(&mut engine, RATE as usize / 4);
        if with_fx {
            send(&mut engine, &[r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":false"#, r#""cmd":"fx.master.on","slot":1,"on":false"#]);
        }
        let (after, _) = play(&mut engine, RATE as usize / 2);
        (before, during, after)
    };
    let (plain, fx) = (script(false), script(true));
    assert_eq!(plain.0, fx.0, "a loaded unit that is off changes nothing");
    assert!(plain.1.iter().zip(&fx.1).any(|(a, b)| a != b), "the units were heard while on");
    let settled = RATE as usize / 5 * 2;
    assert_eq!(plain.2[settled..], fx.2[settled..], "switched off, they fade out and leave the signal untouched");
}

#[test]
fn the_master_bus_processes_the_sum_before_the_master_gain() {
    let mut engine = engine("master", false);
    engine.register_effect(info(r#"{"id":"test.halve","name":"Halve","release":false,"params":[]}"#), |_| Box::new(Halve));
    send(&mut engine, &[r#""cmd":"deck.play","deck":1"#, r#""cmd":"fx.master.unit","slot":2,"unit":"test.halve""#, r#""cmd":"control.set","path":"fx.master.2.mix","value":1"#]);
    let (plain, _) = play(&mut engine, RATE as usize / 2);
    let on = engine.frame() + 1000;
    engine.handle_text(&command(7, &format!(r#""cmd":"fx.master.on","slot":2,"on":true,"at":{{"frame":{on}}}"#)));
    let (_, events) = play(&mut engine, RATE as usize / 4);
    assert_eq!(ack(&events, 7), Some(on), "master slots take `at`");
    let (halved, _) = play(&mut engine, RATE as usize / 2);
    let ratio = level(&halved, 440.0) / level(&plain[plain.len() / 2..], 440.0);
    assert!((ratio - 0.5).abs() < 0.03, "the master bus changed the level by {ratio}");
    engine.handle_text(&command(8, r#""cmd":"fx.master.unit","slot":1,"unit":"nope""#));
    assert_eq!(errors(&engine.poll()), [(ErrorCode::InvalidValue, Some(8))]);
}

#[test]
fn beat_synced_units_run_on_the_deck_or_the_clock() {
    let mut engine = engine("synced", true);
    let (deck, gridless, master) = (probe(&engine, "probe.deck"), probe(&engine, "probe.gridless"), probe(&engine, "probe.master"));
    send(
        &mut engine,
        &[
            r#""cmd":"clock.source","source":"internal""#,
            r#""cmd":"clock.set_tempo","bpm":100"#,
            r#""cmd":"deck.tempo","deck":1,"ratio":1.25"#,
            r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"probe.deck""#,
            r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":true"#,
            r#""cmd":"deck.fx.unit","deck":2,"slot":3,"unit":"probe.gridless""#,
            r#""cmd":"deck.fx.on","deck":2,"slot":3,"on":true"#,
            r#""cmd":"fx.master.unit","slot":1,"unit":"probe.master""#,
            r#""cmd":"fx.master.on","slot":1,"on":true"#,
            r#""cmd":"deck.play","deck":1"#,
            r#""cmd":"deck.play","deck":2"#,
        ],
    );
    play(&mut engine, RATE as usize);
    let frames = |bpm: f64| RATE as f64 * 60.0 / bpm;
    let (deck_frames, deck_beat) = seen(&deck);
    assert!((deck_frames - frames(150.0)).abs() < 1.0, "the deck slot runs on the deck's 150 bpm: {deck_frames} frames a beat");
    let (gridless_frames, gridless_beat) = seen(&gridless);
    let (master_frames, master_beat) = seen(&master);
    assert!((gridless_frames - frames(100.0)).abs() < 0.5 && (master_frames - frames(100.0)).abs() < 0.5, "a deck without a grid and the master bus run on the clock's 100 bpm: {gridless_frames}, {master_frames}");
    let clock_beat = engine.frame() as f64 / frames(100.0);
    assert!((master_beat - clock_beat).abs() < 0.01 && (gridless_beat - clock_beat).abs() < 0.01, "on the clock's beat {clock_beat}: {master_beat}, {gridless_beat}");
    std::thread::sleep(Duration::from_millis(120));
    let state = engine.poll().into_iter().rev().find_map(|e| if let EventBody::DeckState { deck, beat, .. } = e.body { (deck.get() == 1).then(|| beat.unwrap().get()) } else { None }).unwrap();
    assert!((deck_beat - state).abs() < 0.05, "the deck slot is on the deck's beat {state}: {deck_beat}");
}

#[test]
fn parameter_controls_read_the_unit_defaults_until_set() {
    let mut engine = engine("params", false);
    let read = |engine: &mut Engine, seq: u64| -> Vec<(String, ControlValue)> {
        engine.handle_text(&command(seq, &format!(r#""cmd":"state.subscribe","id":"p{seq}","paths":["deck.1.fx.1.param.*","fx.master.1.param.3"],"rate_hz":10"#)));
        engine.poll().into_iter().find_map(|e| if let EventBody::ControlChanged { changes, .. } = e.body { Some(changes.into_iter().map(|c| (c.path.as_str().to_owned(), c.value)).collect()) } else { None }).unwrap()
    };
    let value = |values: &[(String, ControlValue)], path: &str| values.iter().find(|(p, _)| p == path).map(|(_, v)| v.clone()).unwrap();
    send(&mut engine, &[r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"echo""#, r#""cmd":"fx.master.unit","slot":1,"unit":"gate""#]);
    let values = read(&mut engine, 1);
    assert_eq!(value(&values, "deck.1.fx.1.param.1"), ControlValue::Number(0.4), "echo's time starts at its catalog default");
    assert_eq!(value(&values, "fx.master.1.param.3"), ControlValue::Number(1.0), "the gate's depth starts at its catalog default");
    send(&mut engine, &[r#""cmd":"control.set","path":"deck.1.fx.1.param.1","value":0.9"#]);
    assert_eq!(value(&read(&mut engine, 2), "deck.1.fx.1.param.1"), ControlValue::Number(0.9));
    send(&mut engine, &[r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"filter-sweep""#]);
    assert_eq!(value(&read(&mut engine, 3), "deck.1.fx.1.param.1"), ControlValue::Number(0.5), "a new unit starts again at its defaults");
}
