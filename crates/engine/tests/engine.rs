//! The engine end to end on the offline backend: a generated stems cache entry, real worker threads, the real callback.
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::protocol::{ErrorCode, Event, EventBody, LoopState, RecordState};
use mint_studio_engine::{Engine, EngineConfig};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RATE: u32 = 44_100;
/// One tone per stem: voice, drums, bass, rest.
const TONES: [f32; 4] = [220.0, 440.0, 880.0, 1760.0];

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a finished cache entry of three seconds, with `done` only when asked.
fn entry(cache: &Path, model: &str, done: bool) {
    let dir = cache.join("stems").join(HASH).join(model);
    std::fs::create_dir_all(&dir).unwrap();
    let frames = RATE as usize * 3;
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (name, tone) in names.iter().zip(TONES) {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut writer = hound::WavWriter::create(dir.join(name), spec).unwrap();
        for i in 0..frames {
            let v = 0.2 * (TAU * tone * i as f32 / RATE as f32).sin();
            writer.write_sample(v).unwrap();
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
    }
    let meta = format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"{model}","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":3.0}}"#, serde_json::to_string(&names).unwrap());
    std::fs::write(dir.join("meta.json"), meta).unwrap();
    if done {
        std::fs::write(dir.join("done"), "").unwrap();
    }
}

fn fresh(cache: &Path, rate: u32) -> Engine {
    let request = StreamRequest { buffer_frames: 256, sample_rate: rate, ..StreamRequest::default() };
    Engine::open(EngineConfig { cache: cache.to_path_buf(), request }, Offline).unwrap()
}

/// An engine whose decks are through, not on their default crossfader sides: these tests measure a deck's own level,
/// which a side would scale by the constant-power curve's −3 dB at the centred crossfader.
fn engine(cache: &Path, rate: u32) -> Engine {
    let mut engine = fresh(cache, rate);
    for deck in 1..=4 {
        engine.handle_text(&command(0, &format!(r#""cmd":"mixer.deck.xfade","deck":{deck},"side":"center""#)));
    }
    engine.poll();
    engine
}

fn load(model: &str, prepare: bool) -> String {
    let beats: Vec<f64> = (0..7).map(|i| i as f64 * 0.5).collect();
    format!(r#"{{"v":1,"seq":1,"client":"test","cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"{model}"}},"beat_grid":{{"beats":{beats:?},"bpm":120,"downbeat_index":0}},"prepare":{prepare}}}"#)
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

/// Renders and polls until an event matches.
fn until(engine: &mut Engine, wanted: impl Fn(&EventBody) -> bool) -> Event {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        engine.render(256).unwrap();
        if let Some(event) = engine.poll().into_iter().find(|e| wanted(&e.body)) {
            return event;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the event did not come");
}

fn ready(engine: &mut Engine, model: &str) {
    engine.handle_text(&load(model, true));
    until(engine, |e| matches!(e, EventBody::DeckReady { .. }));
}

/// Renders in callback-sized pieces, which is how the playhead is published.
fn run(engine: &mut Engine, frames: usize) {
    for _ in 0..frames / 256 {
        engine.render(256).unwrap();
    }
}

/// How much of a tone a signal holds (Goertzel, left channel of interleaved stereo).
fn level(signal: &[f32], tone: f32, rate: u32) -> f32 {
    let w = TAU * tone / rate as f32;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, frame) in signal.chunks_exact(2).enumerate() {
        re += frame[0] * (w * i as f32).cos();
        im += frame[0] * (w * i as f32).sin();
    }
    2.0 * (re * re + im * im).sqrt() / (signal.len() / 2) as f32
}

fn error_of(events: &[Event]) -> (ErrorCode, Option<u64>) {
    events.iter().find_map(|e| if let EventBody::Error { code, seq, .. } = &e.body { Some((*code, *seq)) } else { None }).expect("an error event")
}

#[test]
fn four_stems_play_and_each_can_be_killed() {
    let cache = scratch("kill");
    entry(&cache, "demo", true);
    for rate in [RATE, 48_000] {
        let mut engine = engine(&cache, rate);
        ready(&mut engine, "demo");
        engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
        let sound = engine.render(RATE as usize / 2).unwrap();
        for tone in TONES {
            assert!(level(&sound[RATE as usize / 4..], tone, rate) > 0.05, "{tone} Hz is missing at {rate} Hz");
        }
        engine.handle_text(&command(3, r#""cmd":"deck.stem.kill","deck":1,"stem":"drums","on":true"#));
        engine.handle_text(&command(4, r#""cmd":"deck.stem.gain","deck":1,"stem":"bass","gain":0.5"#));
        engine.render(RATE as usize / 4).unwrap();
        let sound = engine.render(RATE as usize / 4).unwrap();
        assert!(level(&sound, 440.0, rate) < 0.002, "the killed drums are still heard");
        assert!(level(&sound, 220.0, rate) > 0.05);
        let bass = level(&sound, 880.0, rate);
        assert!((bass - 0.1).abs() < 0.02, "bass at half gain is {bass} at {rate} Hz, voice {}", level(&sound, 220.0, rate));
        let events = engine.poll();
        let acks = events.iter().filter(|e| matches!(e.body, EventBody::Ack { .. })).count();
        assert!(acks >= 3, "play, kill and gain each get an ack, got {acks}");
    }
}

#[test]
fn a_scheduled_play_starts_on_its_frame() {
    let cache = scratch("scheduled");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    ready(&mut engine, "demo");
    let start = engine.frame() + 10_000;
    engine.handle_text(&command(5, &format!(r#""cmd":"deck.play","deck":1,"at":{{"frame":{start}}}"#)));
    let offset = (start - engine.frame()) as usize;
    let sound = engine.render(offset + 4000).unwrap();
    assert!(sound[..offset * 2].iter().all(|s| *s == 0.0), "sound before the frame");
    assert!(sound[(offset + 100) * 2..].iter().any(|s| s.abs() > 0.05), "no sound after the frame");
    let ack = engine.poll().into_iter().find_map(|e| if let EventBody::Ack { seq: 5, applied_frame, late, .. } = e.body { Some((applied_frame, late)) } else { None });
    assert_eq!(ack, Some((start, None)));
}

#[test]
fn a_scheduled_play_in_the_past_is_late() {
    let cache = scratch("late");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    ready(&mut engine, "demo");
    engine.render(1024).unwrap();
    engine.handle_text(&command(6, r#""cmd":"deck.play","deck":1,"at":{"frame":10}"#));
    engine.render(256).unwrap();
    let late = engine.poll().into_iter().find_map(|e| if let EventBody::Ack { seq: 6, late, .. } = e.body { late } else { None });
    assert_eq!(late, Some(true));
}

#[test]
fn seek_moves_the_playhead_and_bumps_the_epoch() {
    let cache = scratch("seek");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    ready(&mut engine, "demo");
    engine.handle_text(&command(2, r#""cmd":"deck.seek","deck":1,"to":{"ms":1000}"#));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    let state = until(&mut engine, |e| matches!(e, EventBody::DeckState { epoch: 2, playing: true, position_frame, .. } if *position_frame > 46_000));
    let EventBody::DeckState { position_frame, beat, .. } = state.body else { unreachable!() };
    assert!((44_100..44_100 + 20_000).contains(&position_frame), "{position_frame}");
    assert!(beat.unwrap().get() >= 2.0, "{beat:?}");
}

#[test]
fn tempo_sets_the_speed_the_playhead_advances_at() {
    let cache = scratch("tempo");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    ready(&mut engine, "demo");
    engine.handle_text(&command(2, r#""cmd":"deck.tempo","deck":1,"ratio":0.5"#));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    // What was rendered ahead before the change plays first; measure after that.
    run(&mut engine, 8192);
    let position = |engine: &mut Engine| {
        std::thread::sleep(Duration::from_millis(30));
        let state = engine.poll().into_iter().rev().find_map(|e| if let EventBody::DeckState { position_frame, .. } = e.body { Some(position_frame) } else { None });
        state.expect("a state event")
    };
    let before = position(&mut engine);
    run(&mut engine, RATE as usize / 2);
    let after = position(&mut engine);
    let moved = after - before;
    assert!((moved as f64 - RATE as f64 / 4.0).abs() < 300.0, "moved {moved} frames in half a second at half tempo");
}

#[test]
fn a_track_without_done_is_not_ready() {
    let cache = scratch("not-ready");
    entry(&cache, "demo", false);
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&load("demo", false));
    let events = std::iter::repeat_with(|| {
        std::thread::sleep(Duration::from_millis(5));
        engine.poll()
    })
    .take(200)
    .find(|events| events.iter().any(|e| matches!(e.body, EventBody::Error { .. })))
    .expect("an error");
    assert_eq!(error_of(&events), (ErrorCode::StemsNotReady, Some(1)));
}

#[test]
fn a_damaged_meta_is_invalid() {
    let cache = scratch("meta");
    entry(&cache, "demo", true);
    std::fs::write(cache.join("stems").join(HASH).join("demo").join("meta.json"), "{}").unwrap();
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&load("demo", false));
    let events = std::iter::repeat_with(|| {
        std::thread::sleep(Duration::from_millis(5));
        engine.poll()
    })
    .take(200)
    .find(|events| events.iter().any(|e| matches!(e.body, EventBody::Error { .. })))
    .expect("an error");
    assert_eq!(error_of(&events).0, ErrorCode::StemsMetaInvalid);
}

#[test]
fn commands_the_engine_cannot_do_yet_say_so() {
    let cache = scratch("unsupported");
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&command(10, r#""cmd":"deck.play","deck":2"#));
    engine.handle_text("not json");
    engine.handle_text(&command(11, r#""cmd":"deck.scratch","deck":1,"on":true"#));
    engine.handle_text(&command(14, r#""cmd":"output.calibrate","action":"start""#));
    let events = engine.poll();
    let errors: Vec<_> = events.iter().filter_map(|e| if let EventBody::Error { code, seq, .. } = &e.body { Some((*code, *seq)) } else { None }).collect();
    let unsupported = |seq| (ErrorCode::UnsupportedCommand, Some(seq));
    assert_eq!(errors, [(ErrorCode::DeckEmpty, Some(10)), (ErrorCode::BadMessage, None), unsupported(11), unsupported(14)]);
}

/// Both decks load the same stems; the grids differ so that sync has something to do.
fn load_deck(engine: &mut Engine, deck: u8, bpm: f64, first_beat: f64) {
    let spacing = 60.0 / bpm;
    let beats: Vec<f64> = (0..40).map(|i| first_beat + i as f64 * spacing).collect();
    engine.handle_text(&command(50 + deck as u64, &format!(r#""cmd":"deck.load","deck":{deck},"track":{{"plugin_id":"p","track_id":"t{deck}"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":{beats:?},"bpm":{bpm},"downbeat_index":0}},"prepare":true"#)));
    engine.poll();
}

fn states(engine: &mut Engine) -> Vec<(u8, bool, u64, f64, f64, f64)> {
    let mut last = std::collections::BTreeMap::new();
    for event in engine.poll() {
        if let EventBody::DeckState { deck, playing, position_frame, beat, tempo_ratio, bpm, .. } = event.body {
            last.insert(deck.get(), (deck.get(), playing, position_frame, beat.unwrap().get(), tempo_ratio.get(), bpm.unwrap().get()));
        }
    }
    last.into_values().collect()
}

/// The newest `deck.state` of a deck after rendering has published its position.
fn state(engine: &mut Engine, deck: u8) -> (bool, u64, f64, f64, f64) {
    std::thread::sleep(Duration::from_millis(120));
    states(engine).into_iter().find(|s| s.0 == deck).map(|s| (s.1, s.2, s.3, s.4, s.5)).expect("a state event")
}

fn two_decks(name: &str) -> Engine {
    let cache = scratch(name);
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    load_deck(&mut engine, 1, 120.0, 0.0);
    load_deck(&mut engine, 2, 90.0, 0.2);
    engine
}

#[test]
fn the_control_catalog_matches_the_shipped_catalog() {
    let catalog: serde_json::Value = serde_json::from_slice(&std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap()).unwrap();
    let options = |name: &str| -> Vec<String> {
        let p = &catalog["placeholders"][name];
        match p["values"].as_array() {
            Some(values) => values.iter().map(|v| v.as_str().unwrap().to_owned()).collect(),
            None => (p["min"].as_u64().unwrap()..=p["max"].as_u64().unwrap()).map(|n| n.to_string()).collect(),
        }
    };
    let mut all = Vec::new();
    for control in catalog["controls"].as_array().unwrap() {
        let mut paths = vec![String::new()];
        for (at, segment) in control["path"].as_str().unwrap().split('.').enumerate() {
            let choices = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')).map_or_else(|| vec![segment.to_owned()], options);
            paths = paths.iter().flat_map(|path| choices.iter().map(move |c| if at == 0 { c.clone() } else { format!("{path}.{c}") })).collect();
        }
        all.extend(paths.into_iter().map(|path| (path, control)));
    }
    let cache = scratch("catalog");
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&command(1, r#""cmd":"hello","protocol":{"major":1,"minor":2}"#));
    let features: Vec<String> = engine.poll().into_iter().find_map(|e| if let EventBody::Hello { features: Some(features), .. } = e.body { Some(features.iter().map(|f| serde_json::to_value(f).unwrap().as_str().unwrap().to_owned()).collect()) } else { None }).expect("hello lists features");
    // The engine serves every feature of protocol 1.2 the event schema lists, but `calibrate` (output.calibrate is unsupported in 1.2).
    let schema: serde_json::Value = serde_json::from_slice(&std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/engine-event.schema.json")).unwrap()).unwrap();
    let mut every: Vec<String> = schema["$defs"]["feature"]["enum"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_owned()).filter(|f| f != "calibrate").collect();
    let mut served_features = features.clone();
    every.sort();
    served_features.sort();
    assert_eq!(served_features, every, "hello lists every 1.2 feature once");
    let patterns: Vec<String> = ["deck", "mixer", "record", "clock", "clip", "row", "column", "grid", "fx"].iter().flat_map(|root| (1..=5).map(move |n| format!("\"{root}{}\"", ".*".repeat(n)))).collect();
    engine.handle_text(&command(1, &format!(r#""cmd":"state.subscribe","id":"all","paths":[{}],"rate_hz":10"#, patterns.join(","))));
    let events = engine.poll();
    let snapshot: std::collections::HashSet<String> = events.into_iter().flat_map(|e| if let EventBody::ControlChanged { snapshot: true, changes, .. } = e.body { changes.into_iter().map(|c| c.path.as_str().to_owned()).collect() } else { Vec::new() }).collect();
    let served = |control: &serde_json::Value| feature_of(control["path"].as_str().unwrap()).is_none_or(|feature| features.iter().any(|f| f == feature));
    let all: Vec<_> = all.into_iter().filter(|(path, control)| {
        if served(control) {
            return true;
        }
        // The controls of a feature the engine does not serve are not read and answer as their commands do.
        assert!(!snapshot.contains(path), "{path} is not served but read");
        engine.handle_text(&command(2, &format!(r#""cmd":"control.set","path":"{path}","value":true"#)));
        assert_eq!(error_of(&engine.poll()).0, ErrorCode::UnsupportedCommand, "{path}");
        false
    }).collect();
    assert!(all.len() > 100, "most of the catalog is served");
    for (path, control) in &all {
        let readable = control["access"] != "wo";
        assert_eq!(snapshot.contains(path), readable, "{path} readable={readable}");
        let (hi, kind) = (control["range"][1].as_f64(), control["type"].as_str().unwrap());
        let probe = if control["access"] == "ro" {
            Some((r#"1"#.to_owned(), ErrorCode::ControlReadOnly))
        } else if let Some(hi) = hi.filter(|_| control["access"] == "rw") {
            Some(((hi + 1.0).to_string(), ErrorCode::InvalidValue))
        } else if kind == "enum" {
            Some((r#""nonsense""#.to_owned(), ErrorCode::InvalidValue))
        } else {
            None
        };
        if let Some((value, code)) = probe {
            engine.handle_text(&command(2, &format!(r#""cmd":"control.set","path":"{path}","value":{value}"#)));
            assert_eq!(error_of(&engine.poll()).0, code, "{path}");
        }
    }
    assert_eq!(snapshot.len(), all.iter().filter(|(_, c)| c["access"] != "wo").count());
    engine.handle_text(&command(3, r#""cmd":"control.set","path":"deck.9.play","value":true"#));
    assert_eq!(error_of(&engine.poll()).0, ErrorCode::UnknownControl);
}

/// The 1.2 feature a catalog control belongs to (docs/engine-protocol.md, Versioning and Addressable controls).
fn feature_of(template: &str) -> Option<&'static str> {
    let root = template.split('.').next().unwrap();
    match root {
        "clock" => return Some("clock"),
        "clip" | "row" | "column" | "grid" => return Some("pad_grid"),
        "fx" => return Some("fx_master"),
        _ => {}
    }
    match template.strip_prefix("deck.{deck}.").unwrap_or("") {
        "beatjump" | "quantize" => Some("quantized_seek"),
        "slip" => Some("slip"),
        "reverse" | "censor" => Some("reverse"),
        "trim" => Some("trim"),
        "loop.saved.{saved}.recall" | "loop.saved.{saved}.present" => Some("saved_loops"),
        "fx.{slot}.release" => Some("fx_release"),
        "master" => Some("clock"),
        _ => None,
    }
}

#[test]
fn subscriptions_report_changes_and_are_limited() {
    let cache = scratch("subscribe");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&command(1, r#""cmd":"state.subscribe","id":"mix","paths":["mixer.master.gain","deck.*.stem.*.gain"],"rate_hz":50"#));
    let events = engine.poll();
    assert!(matches!(events[0].body, EventBody::Ack { seq: 1, .. }));
    assert!(matches!(&events[1].body, EventBody::ControlChanged { snapshot: true, changes, .. } if changes.len() == 17));
    engine.handle_text(&command(2, r#""cmd":"control.set","path":"mixer.master.gain","value":0.25"#));
    engine.render(256).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let changes: Vec<_> = engine.poll().into_iter().filter_map(|e| if let EventBody::ControlChanged { snapshot: false, changes, .. } = e.body { Some(changes) } else { None }).flatten().collect();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path.as_str(), "mixer.master.gain");
    engine.handle_text(&command(3, r#""cmd":"state.unsubscribe","id":"nope""#));
    assert_eq!(error_of(&engine.poll()).0, ErrorCode::UnknownSubscription);
    engine.handle_text(&command(4, r#""cmd":"state.unsubscribe","id":"mix""#));
    assert!(matches!(engine.poll()[0].body, EventBody::Ack { seq: 4, .. }));
    for n in 0..17 {
        engine.handle_text(&command(10 + n, &format!(r#""cmd":"state.subscribe","id":"s{n}","paths":["mixer.cue.mix"],"rate_hz":10"#)));
    }
    assert_eq!(error_of(&engine.poll()).0, ErrorCode::TooManySubscriptions);
}

#[test]
fn sync_matches_tempo_and_phase() {
    let mut engine = two_decks("sync");
    engine.handle_text(&command(2, r#""cmd":"deck.sync","deck":2,"mode":"phase","to":1"#));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    engine.handle_text(&command(4, r#""cmd":"deck.play","deck":2"#));
    run(&mut engine, RATE as usize * 2);
    let (a, b) = (state(&mut engine, 1), state(&mut engine, 2));
    assert!((b.3 - 120.0 / 90.0).abs() < 1e-6, "deck 2 plays at ratio {}", b.3);
    assert!((b.4 - 120.0).abs() < 1e-3, "deck 2 plays at {} bpm", b.4);
    let drift = ((a.2 - b.2 + 0.5).rem_euclid(1.0) - 0.5).abs();
    assert!(drift < 0.03, "beat phases differ by {drift}: {} and {}", a.2, b.2);
}

#[test]
fn a_tempo_ramp_moves_the_playhead_by_the_documented_rule() {
    let play_ramp = || {
        let mut engine = two_decks("ramp");
        engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
        run(&mut engine, 6400);
        engine.handle_text(&command(3, r#""cmd":"deck.tempo","deck":1,"ratio":2.0,"ramp":{"frames":4410}"#));
        let sound = engine.render(64 * 100).unwrap();
        (state(&mut engine, 1), sound)
    };
    let ((_, position, _, ratio, _), sound) = play_ramp();
    // One block of ratio 1 was spent on the play fade before the deck counted; the ramp starts on the next block.
    let ramp: f64 = (0..100).map(|s| 64.0 * if 64 * s >= 4410 { 2.0 } else { 1.0 + (64.0 * s as f64 + 32.0) / 4410.0 }).sum();
    let expected = 6400.0 + ramp;
    assert!((position as f64 - expected).abs() <= 130.0, "position {position}, rule says {expected}");
    assert_eq!(ratio, 2.0);
    let again = play_ramp();
    assert_eq!(sound, again.1, "the same script renders the same samples");
}

#[test]
fn a_loop_holds_the_playhead_until_it_is_cleared() {
    let mut engine = two_decks("loop");
    engine.handle_text(&command(2, r#""cmd":"deck.seek","deck":1,"to":{"beat":1}"#));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    engine.handle_text(&command(4, r#""cmd":"deck.loop.set","deck":1,"beats":1,"start":{"beat":1}"#));
    for _ in 0..6 {
        run(&mut engine, RATE as usize / 2);
        let (_, position, ..) = state(&mut engine, 1);
        assert!((22_050..=22_050 + 22_050 + 300).contains(&position), "the playhead is at {position}");
    }
    engine.handle_text(&command(5, r#""cmd":"deck.loop.clear","deck":1"#));
    run(&mut engine, RATE as usize * 2);
    assert!(state(&mut engine, 1).1 > 44_100 + 22_050);
}

#[test]
fn a_loop_set_before_the_first_beat_starts_at_beat_zero_and_keeps_its_length() {
    let cache = scratch("loop-before-grid");
    entry(&cache, "demo", true);
    for quantize in [false, true] {
        let mut engine = engine(&cache, RATE);
        // The first beat is 0.1 s in, so the playhead at frame 0 is at beat -0.2.
        load_deck(&mut engine, 1, 120.0, 0.1);
        engine.handle_text(&command(2, &format!(r#""cmd":"deck.quantize","deck":1,"on":{quantize}"#)));
        engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
        engine.handle_text(&command(4, r#""cmd":"deck.loop.set","deck":1,"beats":8"#));
        run(&mut engine, 2_048);
        let (_, state) = deck_one(&mut engine);
        let EventBody::DeckState { looping: Some(LoopState { start_beat, end_beat, .. }), .. } = state else { panic!("a loop: {state:?}") };
        assert!(start_beat.get().abs() < 1e-6, "quantize {quantize}: the loop starts at beat {}", start_beat.get());
        assert!((end_beat.get() - 8.0).abs() < 1e-6, "quantize {quantize}: the loop ends at beat {}", end_beat.get());
    }
}

#[test]
fn cue_and_hot_cues_return_the_playhead() {
    let mut engine = two_decks("cue");
    engine.handle_text(&command(2, r#""cmd":"deck.seek","deck":1,"to":{"beat":2}"#));
    engine.handle_text(&command(3, r#""cmd":"deck.cue","deck":1,"action":"set""#));
    engine.handle_text(&command(4, r#""cmd":"deck.hotcue.set","deck":1,"index":3"#));
    // Beat 4 is 2 s into the 3 s track, so the deck still plays when the cue is pressed (beat 6 is its end).
    engine.handle_text(&command(5, r#""cmd":"deck.seek","deck":1,"to":{"beat":4}"#));
    engine.handle_text(&command(6, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, RATE as usize / 2);
    engine.handle_text(&command(7, r#""cmd":"deck.cue","deck":1,"action":"press""#));
    run(&mut engine, RATE as usize / 2);
    let (playing, position, ..) = state(&mut engine, 1);
    assert!(!playing && position.abs_diff(44_100) < 300, "playing {playing} at {position}");
    engine.handle_text(&command(8, r#""cmd":"deck.cue","deck":1,"action":"press""#));
    run(&mut engine, RATE as usize / 2);
    let (playing, position, ..) = state(&mut engine, 1);
    assert!(playing && position > 44_100 + 10_000, "previewing: {playing} at {position}");
    engine.handle_text(&command(9, r#""cmd":"deck.cue","deck":1,"action":"release""#));
    run(&mut engine, RATE as usize / 2);
    let (playing, position, ..) = state(&mut engine, 1);
    assert!(!playing && position.abs_diff(44_100) < 300, "released at {position}");
    engine.handle_text(&command(10, r#""cmd":"deck.seek","deck":1,"to":{"beat":8}"#));
    engine.handle_text(&command(11, r#""cmd":"deck.hotcue.trigger","deck":1,"index":3,"action":"press""#));
    engine.handle_text(&command(12, r#""cmd":"deck.hotcue.trigger","deck":1,"index":3,"action":"release""#));
    run(&mut engine, RATE as usize / 2);
    assert!(state(&mut engine, 1).1.abs_diff(44_100) < 300);
}

fn cue_point_of(events: &[Event]) -> Option<(Option<f64>, f64)> {
    events.iter().find_map(|e| if let EventBody::DeckCuesChanged { cue_point, .. } = &e.body { Some((cue_point.beat.map(|beat| beat.get()), cue_point.ms.get())) } else { None })
}

#[test]
fn cue_set_stores_the_cue_point_while_the_deck_plays_without_moving_it() {
    let mut engine = two_decks("cue-set");
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, RATE as usize / 2);
    let (_, before, ..) = state(&mut engine, 1);
    engine.handle_text(&command(3, r#""cmd":"deck.cue.set","deck":1,"position":{"beat":2}"#));
    let events = engine.poll();
    assert_eq!(acked(&events), [3]);
    assert_eq!(cue_point_of(&events), Some((Some(2.0), 1000.0)));
    run(&mut engine, RATE as usize / 2);
    let (playing, after, ..) = state(&mut engine, 1);
    assert!(playing && after > before + 10_000, "the deck plays on: {before} then {after}");
    // The stored cue point is the one a press returns to.
    engine.handle_text(&command(4, r#""cmd":"deck.cue","deck":1,"action":"press""#));
    run(&mut engine, RATE as usize / 2);
    let (playing, position, ..) = state(&mut engine, 1);
    assert!(!playing && position.abs_diff(44_100) < 300, "playing {playing} at {position}");
}

#[test]
fn cue_set_is_not_quantized_and_clamps_to_the_track() {
    let mut engine = two_decks("cue-set-exact");
    engine.handle_text(&command(2, r#""cmd":"deck.quantize","deck":1,"on":true"#));
    engine.handle_text(&command(3, r#""cmd":"deck.cue.set","deck":1,"position":{"ms":1010}"#));
    assert_eq!(cue_point_of(&engine.poll()).map(|(_, ms)| ms), Some(1010.0), "quantize snaps presses, not stored cues");
    engine.handle_text(&command(4, r#""cmd":"deck.cue.set","deck":1,"position":{"frame":1000000000000}"#));
    let end = cue_point_of(&engine.poll()).expect("deck.cues.changed").1;
    engine.handle_text(&command(5, r#""cmd":"deck.hotcue.set","deck":1,"index":1,"position":{"frame":1000000000000}"#));
    let hot = engine.poll().iter().find_map(|e| if let EventBody::DeckCuesChanged { hot_cues, .. } = &e.body { Some(hot_cues[0].ms.get()) } else { None });
    assert!(end > 1010.0 && hot == Some(end), "both clamp to the track's end: {end} and {hot:?}");
}

#[test]
fn cue_set_refuses_at_and_an_empty_deck() {
    let mut engine = two_decks("cue-set-refused");
    engine.handle_text(&command(2, r#""cmd":"deck.cue.set","deck":1,"position":{"ms":0},"at":{"frame":100000}"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::UnsupportedCommand, Some(2)));
    engine.handle_text(&command(3, r#""cmd":"deck.cue.set","deck":3,"position":{"ms":0}"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::DeckEmpty, Some(3)));
}

#[test]
fn pre_fader_listen_reaches_the_headphones_while_the_master_is_silent() {
    let mut engine = two_decks("pfl");
    engine.handle_text(&command(2, r#""cmd":"mixer.cue.route","deck":1,"on":true"#));
    engine.handle_text(&command(3, r#""cmd":"mixer.deck.fader","deck":1,"value":0"#));
    engine.handle_text(&command(4, r#""cmd":"mixer.cue.mix","value":0"#));
    engine.handle_text(&command(5, r#""cmd":"deck.play","deck":1"#));
    let master = engine.render(RATE as usize / 2).unwrap();
    let cue = engine.take_cue();
    assert_eq!(cue.len(), master.len());
    assert!(master[master.len() / 2..].iter().all(|s| s.abs() < 1e-6), "the master is not silent");
    assert!(level(&cue[cue.len() / 2..], 220.0, RATE) > 0.03, "the headphones miss the deck");
}

#[test]
fn eq_kill_filter_and_effects_shape_the_sound() {
    let mut engine = two_decks("shape");
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    let plain = engine.render(RATE as usize / 2).unwrap();
    engine.handle_text(&command(3, r#""cmd":"deck.eq.kill","deck":1,"band":"low","on":true"#));
    engine.render(RATE as usize / 4).unwrap();
    let killed = engine.render(RATE as usize / 4).unwrap();
    assert!(level(&killed, 220.0, RATE) < level(&plain[plain.len() / 2..], 220.0, RATE) * 0.1, "the low band is still heard");
    assert!(level(&killed, 1760.0, RATE) > 0.03);
    engine.handle_text(&command(4, r#""cmd":"deck.eq.kill","deck":1,"band":"low","on":false"#));
    engine.handle_text(&command(5, r#""cmd":"deck.filter","deck":1,"value":-0.5"#));
    engine.render(RATE as usize / 4).unwrap();
    let filtered = engine.render(RATE as usize / 4).unwrap();
    assert!(level(&filtered, 1760.0, RATE) < 0.06 && level(&filtered, 220.0, RATE) > 0.15, "the low-pass kept the highs");
    engine.handle_text(&command(6, r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"no-such-unit""#));
    assert_eq!(error_of(&engine.poll()).0, ErrorCode::InvalidValue);
}

struct Halve;

impl mint_studio_engine::Effect for Halve {
    fn process(&mut self, frame: [f32; 2], _: &mint_studio_engine::FxContext) -> [f32; 2] {
        [frame[0] * 0.5, frame[1] * 0.5]
    }
    fn set_param(&mut self, _: usize, _: f32) {}
    fn reset(&mut self) {}
}

#[test]
fn a_registered_effect_unit_runs_in_a_slot() {
    let mut engine = two_decks("plugin-fx");
    engine.register_effect(serde_json::from_str(r#"{"id":"test.halve","name":"Halve","release":false,"params":[]}"#).unwrap(), |_| Box::new(Halve));
    engine.handle_text(&command(2, r#""cmd":"deck.fx.unit","deck":1,"slot":2,"unit":"test.halve""#));
    engine.handle_text(&command(3, r#""cmd":"deck.fx.mix","deck":1,"slot":2,"mix":1"#));
    engine.handle_text(&command(4, r#""cmd":"deck.play","deck":1"#));
    let plain = engine.render(RATE as usize / 2).unwrap();
    engine.handle_text(&command(5, r#""cmd":"deck.fx.on","deck":1,"slot":2,"on":true"#));
    engine.render(RATE as usize / 4).unwrap();
    let halved = engine.render(RATE as usize / 4).unwrap();
    let ratio = level(&halved, 440.0, RATE) / level(&plain[plain.len() / 2..], 440.0, RATE);
    assert!((ratio - 0.5).abs() < 0.05, "the unit changed the level by {ratio}");
}

/// Renders and polls in real time until the event comes.
fn wait_for(engine: &mut Engine, what: impl Fn(&EventBody) -> bool) -> EventBody {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Some(event) = engine.poll().into_iter().find(|e| what(&e.body)) {
            return event.body;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the event did not come");
}

#[test]
fn recording_writes_what_the_master_played() {
    let mut engine = two_decks("record");
    let path = scratch("record-out").join("take.wav");
    engine.handle_text(&command(2, &format!(r#""cmd":"record.start","path":{}"#, serde_json::to_string(&path.to_string_lossy()).unwrap())));
    assert!(engine.poll().iter().all(|e| !matches!(e.body, EventBody::Error { .. })));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    let played = engine.render(RATE as usize).unwrap();
    engine.handle_text(&command(4, r#""cmd":"record.stop""#));
    engine.render(256).unwrap();
    let EventBody::RecordProgress { frames, .. } = wait_for(&mut engine, |e| matches!(e, EventBody::RecordProgress { state: RecordState::Stopped, .. })) else { unreachable!() };
    assert!(frames >= RATE as u64, "{frames} frames recorded");
    let mut reader = hound::WavReader::open(&path).unwrap();
    let recorded: Vec<f32> = reader.samples::<i32>().map(|s| s.unwrap() as f32 / 8_388_608.0).collect();
    let (heard, wanted) = (level(&recorded[RATE as usize / 2 * 2..RATE as usize * 2], 440.0, RATE), level(&played[RATE as usize / 2 * 2..], 440.0, RATE));
    assert!((heard - wanted).abs() < 0.01, "recorded {heard}, played {wanted}");
}

#[test]
fn an_export_renders_the_script_like_a_live_run() {
    let cache = scratch("export");
    entry(&cache, "demo", true);
    let frames = RATE as usize;
    let script = [
        format!(r#"{{"v":1,"seq":0,"client":"automix","cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":[0,0.5,1,1.5,2,2.5],"bpm":120,"downbeat_index":0}}}}"#),
        r#"{"v":1,"seq":1,"client":"automix","cmd":"deck.play","at":{"frame":0},"deck":1}"#.to_owned(),
        r#"{"v":1,"seq":2,"client":"automix","cmd":"deck.stem.kill","at":{"frame":20000},"deck":1,"stem":"voice","on":true}"#.to_owned(),
    ];
    let out = scratch("export-out").join("set.wav");
    let mut live = engine(&cache, RATE);
    live.handle_text(&script[0]);
    live.handle_text(&script[1]);
    let mut heard = live.render(20_000).unwrap();
    live.handle_text(&script[2].replace(r#""at":{"frame":20000},"#, ""));
    heard.extend(live.render(frames - 20_000).unwrap());
    let mut engine = engine(&cache, 48_000);
    engine.handle_text(&command(9, &format!(r#""cmd":"export.start","export_id":"x","path":{},"format":"wav","sample_rate":44100,"bit_depth":32,"duration_frames":{frames},"script":[{}]"#, serde_json::to_string(&out.to_string_lossy()).unwrap(), script.join(","))));
    let done = wait_for(&mut engine, |e| matches!(e, EventBody::ExportDone { .. } | EventBody::Error { .. }));
    assert!(matches!(done, EventBody::ExportDone { .. }), "{done:?}");
    let mut reader = hound::WavReader::open(&out).unwrap();
    assert_eq!(reader.spec().sample_rate, RATE);
    let exported: Vec<f32> = reader.samples::<f32>().map(Result::unwrap).collect();
    assert_eq!(exported.len(), heard.len());
    assert!(exported.iter().zip(&heard).all(|(a, b)| (a - b).abs() < 1e-4), "the export differs from the live render");
}

#[test]
fn a_ramp_in_beats_is_as_long_as_its_target_tempo_makes_it() {
    // 4 beats at 120 bpm x 0.75 are 4 * 60 * 44100 / 90 = 117600 frames; at the old tempo they would be 88200. The ramp
    // slows the deck, so it stays inside the three-second track.
    let mut engine = two_decks("ramp-beats");
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, 6400);
    engine.handle_text(&command(3, r#""cmd":"deck.tempo","deck":1,"ratio":0.75,"ramp":{"beats":4}"#));
    run(&mut engine, 88_320);
    let (_, _, _, ratio, _) = state(&mut engine, 1);
    assert!(ratio > 0.76, "the ramp ended at the length of the old tempo ({ratio})");
    run(&mut engine, 117_760 - 88_320);
    let (_, _, _, ratio, _) = state(&mut engine, 1);
    assert_eq!(ratio, 0.75, "the ramp is still running after the length of its target tempo");
}

fn cancelled(events: &[Event]) -> Vec<u64> {
    events.iter().filter_map(|e| if let EventBody::ScheduleCancelled { seq, .. } = &e.body { Some(*seq) } else { None }).collect()
}

fn acked(events: &[Event]) -> Vec<u64> {
    events.iter().filter_map(|e| if let EventBody::Ack { seq, .. } = &e.body { Some(*seq) } else { None }).collect()
}

#[test]
fn schedule_cancel_withdraws_a_clients_commands_before_they_fire() {
    let cache = scratch("cancel-client");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    ready(&mut engine, "demo");
    let start = engine.frame() + 10_000;
    engine.handle_text(&format!(r#"{{"v":1,"seq":5,"client":"automix","at":{{"frame":{start}}},"tag":"intro","cmd":"deck.play","deck":1}}"#));
    engine.handle_text(&command(6, &format!(r#""at":{{"frame":{start}}},"cmd":"mixer.cue.mix","value":0.25"#)));
    engine.handle_text(&command(7, r#""cmd":"schedule.cancel","match":{"client":"automix"}"#));
    let sound = engine.render(20_000).unwrap();
    assert!(sound.iter().all(|s| *s == 0.0), "the withdrawn play was heard");
    let events = engine.poll();
    assert_eq!(cancelled(&events), [5]);
    assert!(events.iter().any(|e| matches!(&e.body, EventBody::ScheduleCancelled { seq: 5, tag: Some(tag), .. } if tag.as_str() == "intro")));
    let acks = acked(&events);
    assert!(acks.contains(&6) && acks.contains(&7) && !acks.contains(&5), "acks {acks:?}");
    assert!(!state(&mut engine, 1).0, "the deck plays after its play was withdrawn");
    engine.handle_text(&command(8, r#""cmd":"deck.play","deck":1"#));
    let sound = engine.render(8192).unwrap();
    assert!(sound[4096..].iter().any(|s| s.abs() > 0.05), "the deck no longer plays when told to");
}

#[test]
fn schedule_cancel_withdraws_tagged_deck_and_mixer_commands_and_what_they_set() {
    let mut engine = two_decks("cancel-tag");
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, 6400);
    let at = engine.frame() + 20_000;
    engine.handle_text(&command(3, &format!(r#""at":{{"frame":{at}}},"tag":"drop","cmd":"deck.tempo","deck":1,"ratio":1.5"#)));
    engine.handle_text(&command(4, &format!(r#""at":{{"frame":{at}}},"tag":"drop","cmd":"mixer.master.gain","gain":0.5"#)));
    engine.handle_text(&command(5, &format!(r#""at":{{"frame":{at}}},"tag":"other","cmd":"deck.keylock","deck":1,"on":false"#)));
    engine.poll();
    engine.handle_text(&command(6, r#""cmd":"schedule.cancel","match":{"tag":"drop"}"#));
    run(&mut engine, 30_000);
    std::thread::sleep(Duration::from_millis(30));
    let mut withdrawn = cancelled(&engine.poll());
    withdrawn.sort();
    assert_eq!(withdrawn, [3, 4]);
    assert_eq!(state(&mut engine, 1).3, 1.0, "the withdrawn tempo change was applied");
    engine.handle_text(&command(7, r#""cmd":"state.subscribe","id":"s","paths":["deck.1.tempo","deck.1.keylock","mixer.master.gain"],"rate_hz":10"#));
    let snapshot: Vec<(String, serde_json::Value)> = engine
        .poll()
        .into_iter()
        .filter_map(|e| if let EventBody::ControlChanged { changes, .. } = e.body { Some(changes) } else { None })
        .flatten()
        .map(|c| (c.path.as_str().to_owned(), serde_json::to_value(&c.value).unwrap()))
        .collect();
    let value = |path: &str| snapshot.iter().find(|(p, _)| p == path).map(|(_, v)| v.clone()).unwrap();
    assert_eq!(value("deck.1.tempo"), 1.0);
    assert_eq!(value("mixer.master.gain"), 1.0);
    assert_eq!(value("deck.1.keylock"), false, "a command with another tag was withdrawn");
    engine.handle_text(&command(8, r#""cmd":"schedule.cancel","match":{"tag":"drop"}"#));
    let events = engine.poll();
    assert_eq!(acked(&events), [8]);
    assert!(cancelled(&events).is_empty());
}

#[test]
fn a_recording_without_a_path_gets_a_new_name_in_the_configured_directory() {
    let mut engine = two_decks("record-default");
    let directory = scratch("record-default-out");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    for stamp in now - 1..now + 5 {
        std::fs::write(directory.join(format!("mint-studio-{stamp}.wav")), "keep").unwrap();
    }
    engine.handle_text(&command(2, &format!(r#""cmd":"record.configure","directory":{}"#, serde_json::to_string(&directory.to_string_lossy()).unwrap())));
    engine.handle_text(&command(3, r#""cmd":"record.start""#));
    engine.render(256).unwrap();
    engine.handle_text(&command(4, r#""cmd":"record.stop""#));
    engine.render(256).unwrap();
    let EventBody::RecordProgress { path, .. } = wait_for(&mut engine, |e| matches!(e, EventBody::RecordProgress { state: RecordState::Stopped, .. })) else { unreachable!() };
    let path = PathBuf::from(path.as_str());
    assert_eq!(path.parent(), Some(directory.as_path()));
    assert!(path.file_name().unwrap().to_string_lossy().ends_with("-2.wav"), "{}", path.display());
    assert!(hound::WavReader::open(&path).is_ok());
    for stamp in now - 1..now + 5 {
        assert_eq!(std::fs::read_to_string(directory.join(format!("mint-studio-{stamp}.wav"))).unwrap(), "keep");
    }
}

#[test]
fn an_export_plays_a_compiled_automix_script() {
    // The shape `automix::compile` gives for `Playback::Export`: every command has `at {frame}`, the setup at frame 0.
    let cache = scratch("export-automix");
    entry(&cache, "demo", true);
    let beats: Vec<f64> = (0..7).map(|i| i as f64 * 0.5).collect();
    let line = |seq: u64, frame: u64, rest: &str| format!(r#"{{"v":1,"seq":{seq},"client":"automix","at":{{"frame":{frame}}},{rest}}}"#);
    let script = [
        line(0, 0, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":{beats:?},"bpm":120,"downbeat_index":0,"beats_per_bar":4}},"start":{{"beat":0}},"prepare":true"#)),
        line(1, 0, r#""cmd":"deck.keylock","deck":1,"on":true"#),
        line(2, 0, r#""cmd":"deck.pitch","deck":1,"semitones":0"#),
        line(3, 0, r#""cmd":"deck.tempo","deck":1,"bpm":120"#),
        line(4, 0, r#""cmd":"deck.stem.gain","deck":1,"stem":"drums","gain":0"#),
        line(5, 0, r#""cmd":"deck.play","deck":1"#),
        line(6, 22_050, r#""cmd":"deck.stem.gain","deck":1,"stem":"drums","gain":1"#),
        line(7, 44_100, r#""cmd":"deck.pause","deck":1"#),
        line(8, 44_100, r#""cmd":"deck.eject","deck":1"#),
    ];
    let out = scratch("export-automix-out").join("set.wav");
    let frames = 66_150;
    let mut engine = engine(&cache, 48_000);
    engine.handle_text(&command(9, &format!(r#""cmd":"export.start","export_id":"set","path":{},"format":"wav","sample_rate":44100,"bit_depth":32,"duration_frames":{frames},"script":[{}]"#, serde_json::to_string(&out.to_string_lossy()).unwrap(), script.join(","))));
    let done = wait_for(&mut engine, |e| matches!(e, EventBody::ExportDone { .. } | EventBody::Error { .. }));
    assert!(matches!(done, EventBody::ExportDone { .. }), "{done:?}");
    let exported: Vec<f32> = hound::WavReader::open(&out).unwrap().samples::<f32>().map(Result::unwrap).collect();
    assert_eq!(exported.len(), frames * 2);
    let (before, after, ended) = (&exported[4410 * 2..22_050 * 2], &exported[26_460 * 2..44_100 * 2], &exported[46_000 * 2..]);
    assert!(level(before, 440.0, RATE) < 0.002 && level(before, 220.0, RATE) > 0.05, "the drums are not held at 0 before frame 22050");
    assert!(level(after, 440.0, RATE) > 0.05, "the drums do not come in at frame 22050");
    assert!(ended.iter().all(|s| *s == 0.0), "sound after the pause and eject");
}

/// The newest `deck.state` of deck 1 and the frame it was sent at, after rendering has published the position.
fn deck_one(engine: &mut Engine) -> (u64, EventBody) {
    std::thread::sleep(Duration::from_millis(120));
    engine.poll().into_iter().filter(|e| matches!(e.body, EventBody::DeckState { deck, .. } if deck.get() == 1)).map(|e| (e.frame, e.body)).last().expect("a state event")
}

fn position_of(state: &EventBody) -> u64 {
    match state {
        EventBody::DeckState { position_frame, .. } => *position_frame,
        _ => unreachable!(),
    }
}

/// Loads deck 1 with the generated stems; `rest` holds the load's other fields.
fn load_with(engine: &mut Engine, seq: u64, rest: &str) -> Vec<Event> {
    engine.handle_text(&command(seq, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}}{rest}"#)));
    engine.poll()
}

const GRID: &str = r#","beat_grid":{"beats":[0,0.5,1,1.5,2,2.5,3],"bpm":120,"downbeat_index":0}"#;

fn grid_changed(events: &[Event]) -> (bool, Option<bool>, Option<mint_studio_engine::protocol::FullBeatGrid>) {
    events.iter().find_map(|e| if let EventBody::DeckBeatgridChanged { renumbered, beat_grid, .. } = &e.body { Some((true, *renumbered, beat_grid.clone())) } else { None }).unwrap_or((false, None, None))
}

#[test]
fn a_deck_without_a_grid_plays_and_refuses_beats_until_it_gets_one() {
    let cache = scratch("gridless");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    let events = load_with(&mut engine, 1, r#","start":{"ms":1000}"#);
    assert!(events.iter().any(|e| matches!(e.body, EventBody::DeckLoaded { bpm: None, beats_per_bar: None, model_id: Some(_), .. })));
    assert!(events.iter().any(|e| matches!(&e.body, EventBody::DeckCuesChanged { cue_point, .. } if cue_point.beat.is_none())));
    for (seq, refused) in [
        (2, r#""cmd":"deck.seek","deck":1,"to":{"beat":1}"#),
        (3, r#""cmd":"deck.quantize","deck":1,"on":true"#),
        (4, r#""cmd":"deck.loop.set","deck":1,"beats":4"#),
        (5, r#""cmd":"deck.tempo","deck":1,"bpm":130"#),
        (6, r#""cmd":"deck.loop.roll","deck":1,"beats":1,"on":true"#),
        (7, r#""cmd":"deck.beatgrid.shift","deck":1,"ms":10"#),
        (11, r#""cmd":"deck.cue.set","deck":1,"position":{"beat":1}"#),
    ] {
        engine.handle_text(&command(seq, refused));
        assert_eq!(error_of(&engine.poll()), (ErrorCode::InvalidValue, Some(seq)), "{refused}");
    }
    let (_, state) = deck_one(&mut engine);
    assert!(matches!(state, EventBody::DeckState { beat: None, bar: None, step: None, bpm: None, position_frame: 44_100, .. }), "{state:?}");
    engine.handle_text(&command(8, r#""cmd":"deck.beatgrid.set_bpm","deck":1,"bpm":120"#));
    let (changed, renumbered, grid) = grid_changed(&engine.poll());
    let grid = grid.expect("a new grid");
    assert!(changed && renumbered == Some(true));
    // A beat at the playhead (1 s) that is a downbeat, and the first beat at or after 0 s.
    assert_eq!((grid.beats[0].get(), grid.beats[2].get(), grid.downbeat_index, grid.bpm.get()), (0.0, 1.0, 2, 120.0));
    let (_, state) = deck_one(&mut engine);
    assert!(matches!(state, EventBody::DeckState { beat: Some(beat), bpm: Some(_), .. } if (beat.get() - 2.0).abs() < 1e-6), "{state:?}");
    engine.handle_text(&command(9, r#""cmd":"deck.beatgrid.reset","deck":1"#));
    let (changed, _, grid) = grid_changed(&engine.poll());
    assert!(changed && grid.is_none());
    engine.handle_text(&command(10, r#""cmd":"deck.beatgrid.reset","deck":1"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::InvalidValue, Some(10)));
}

#[test]
fn a_mix_plays_as_one_part_until_the_stems_are_split() {
    let cache = scratch("mix");
    let path = cache.join("mix.wav");
    // A mono file at half the engine's rate: it is resampled and played on both sides.
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE / 2, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for i in 0..RATE / 2 {
        writer.write_sample(0.3 * (TAU * 440.0 * i as f32 / (RATE / 2) as f32).sin()).unwrap();
    }
    writer.finalize().unwrap();
    std::fs::write(cache.join("broken.ogg"), b"this is not a vorbis stream").unwrap();
    let mut engine = engine(&cache, RATE);
    let mix = |seq: u64, file: &Path| command(seq, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"mix":{{"path":{:?},"track_hash":"{HASH}"}}"#, file.to_str().unwrap()));
    engine.handle_text(&mix(1, &cache.join("broken.ogg")));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::FormatUnsupported, Some(1)));
    engine.handle_text(&mix(2, &cache.join("missing.wav")));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::IoError, Some(2)));
    engine.handle_text(&mix(3, &path));
    let events = engine.poll();
    let loaded = events.iter().find_map(|e| if let EventBody::DeckLoaded { model_id, duration_frames, .. } = &e.body { Some((model_id.clone(), duration_frames.get())) } else { None }).expect("deck.loaded");
    assert_eq!(loaded.0, None);
    assert!(loaded.1.abs_diff(RATE as u64) < 64, "{} frames", loaded.1);
    engine.handle_text(&command(4, r#""cmd":"deck.play","deck":1"#));
    let sound = engine.render(RATE as usize / 2).unwrap();
    let left = level(&sound[RATE as usize / 4..], 440.0, RATE);
    let right: Vec<f32> = sound[RATE as usize / 4..].chunks_exact(2).flat_map(|frame| [frame[1], frame[0]]).collect();
    assert!(left > 0.2 && (level(&right, 440.0, RATE) - left).abs() < 0.01, "left {left}");
    engine.handle_text(&command(5, r#""cmd":"deck.stem.kill","deck":1,"stem":"drums","on":true"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::StemsNotReady, Some(5)));
    engine.handle_text(&command(6, r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"echo","stems":["voice"]"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::StemsNotReady, Some(6)));
    engine.handle_text(&command(7, r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"echo""#));
    assert!(engine.poll().iter().all(|e| !matches!(e.body, EventBody::Error { .. })));
}

#[test]
fn trim_sets_the_deck_level_from_the_load_and_the_command() {
    let cache = scratch("trim");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    let events = load_with(&mut engine, 1, &format!(r#"{GRID},"gain_db":-12"#));
    assert!(events.iter().any(|e| matches!(e.body, EventBody::DeckLoaded { gain_db: Some(db), .. } if db.get() == -12.0)));
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    engine.render(RATE as usize / 4).unwrap();
    let quiet = level(&engine.render(RATE as usize / 4).unwrap(), 220.0, RATE);
    engine.handle_text(&command(3, r#""cmd":"deck.trim","deck":1,"gain_db":0"#));
    engine.render(RATE as usize / 4).unwrap();
    let full = level(&engine.render(RATE as usize / 4).unwrap(), 220.0, RATE);
    assert!((quiet / full - 0.251).abs() < 0.01, "-12 dB is {} of 0 dB", quiet / full);
    let (_, state) = deck_one(&mut engine);
    assert!(matches!(state, EventBody::DeckState { trim_db: Some(db), .. } if db.get() == 0.0));
}

#[test]
fn reverse_plays_backwards_and_pauses_at_the_start() {
    let cache = scratch("reverse");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    load_with(&mut engine, 1, &format!(r#"{GRID},"start":{{"frame":44100}}"#));
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, 11_008);
    engine.handle_text(&command(3, r#""cmd":"deck.reverse","deck":1,"on":true"#));
    let sound = engine.render(22_016).unwrap();
    assert!(level(&sound, 220.0, RATE) > 0.05, "backwards play is heard");
    let (_, state) = deck_one(&mut engine);
    assert!(position_of(&state).abs_diff(44_100 + 11_008 - 22_016) < 200, "at {}", position_of(&state));
    assert!(matches!(state, EventBody::DeckState { reverse: Some(true), playing: true, .. }));
    run(&mut engine, RATE as usize);
    let (_, state) = deck_one(&mut engine);
    assert!(matches!(state, EventBody::DeckState { playing: false, position_frame: 0, .. }), "{state:?}");
}

#[test]
fn slip_returns_to_where_the_track_would_be_after_a_loop_and_a_roll() {
    let cache = scratch("slip");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    load_with(&mut engine, 1, GRID);
    engine.handle_text(&command(2, r#""cmd":"deck.slip","deck":1,"on":true"#));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, 22_016);
    engine.handle_text(&command(4, r#""cmd":"deck.loop.set","deck":1,"beats":1"#));
    run(&mut engine, 44_032);
    let (_, state) = deck_one(&mut engine);
    let EventBody::DeckState { slip: Some(slip), position_frame, .. } = state else { panic!("a 1.2 state") };
    assert!(slip.on && position_frame < 44_100 + 22_050, "the loop holds the playhead at {position_frame}");
    let shadow = slip.shadow_beat.expect("a shadow while the loop holds").get();
    assert!((shadow - 3.0).abs() < 0.02, "the shadow is at beat {shadow}");
    engine.handle_text(&command(5, r#""cmd":"deck.loop.active","deck":1,"on":false"#));
    run(&mut engine, 11_008);
    let (_, state) = deck_one(&mut engine);
    assert!(position_of(&state).abs_diff(22_016 + 44_032 + 11_008) < 200, "slip returned to {}", position_of(&state));
    engine.handle_text(&command(6, r#""cmd":"deck.loop.roll","deck":1,"beats":0.25,"on":true"#));
    run(&mut engine, 22_016);
    engine.handle_text(&command(7, r#""cmd":"deck.loop.roll","deck":1,"beats":0.25,"on":false"#));
    run(&mut engine, 4_352);
    let (_, state) = deck_one(&mut engine);
    assert!(position_of(&state).abs_diff(22_016 + 44_032 + 11_008 + 22_016 + 4_352) < 200, "the roll returned to {}", position_of(&state));
    assert!(matches!(state, EventBody::DeckState { looping: Some(LoopState { active: false, .. }), .. }), "the loop before the roll comes back inactive: {state:?}");
}

#[test]
fn a_quantized_beat_jump_keeps_the_beat_phase() {
    let cache = scratch("beatjump");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    load_deck(&mut engine, 1, 120.0, 0.0);
    // Paused, an absolute target snaps to the nearest beat at once.
    engine.handle_text(&command(2, r#""cmd":"deck.seek","deck":1,"to":{"beat":2.3},"quantize":true"#));
    let (_, state) = deck_one(&mut engine);
    assert_eq!(position_of(&state), 44_100);
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    let started = engine.poll().iter().find_map(|e| if let EventBody::Ack { seq: 3, applied_frame, .. } = e.body { Some(applied_frame) } else { None });
    run(&mut engine, 256);
    let started = started.unwrap_or_else(|| engine.poll().iter().find_map(|e| if let EventBody::Ack { seq: 3, applied_frame, .. } = e.body { Some(applied_frame) } else { None }).expect("the play ack"));
    run(&mut engine, 6_656);
    engine.handle_text(&command(4, r#""cmd":"control.set","path":"deck.1.beatjump","value":-2"#));
    let jump = engine.poll().iter().find_map(|e| if let EventBody::Ack { seq: 4, applied_frame, .. } = e.body { Some(applied_frame) } else { None }).expect("the jump ack");
    // The jump waits for the first beat after the render-ahead horizon.
    let played = jump - started;
    assert!(played > 6_912 + 4_096, "the jump is past the horizon");
    let off_beat = (44_100 + played) % 22_050;
    assert!(off_beat.min(22_050 - off_beat) <= 64, "the jump is {off_beat} frames off the beat");
    run(&mut engine, (played as usize - 6_912) + 8_960);
    let (frame, state) = deck_one(&mut engine);
    let expected = 44_100 + (frame - started) - 2 * 22_050;
    assert!(position_of(&state).abs_diff(expected) < 200, "at {} after the jump, expected {expected}", position_of(&state));
}

#[test]
fn saved_loops_and_cues_are_set_recalled_and_reported() {
    let cache = scratch("saved");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    let events = load_with(&mut engine, 1, &format!(r#"{GRID},"cue_point":{{"beat":1}},"hot_cues":[{{"index":3,"position":{{"ms":500}}}}],"saved_loops":[{{"index":1,"start":{{"beat":2}},"beats":2}}]"#));
    let cues = |events: &[Event]| events.iter().find_map(|e| if let EventBody::DeckCuesChanged { cue_point, hot_cues, saved_loops, .. } = &e.body { Some((*cue_point, hot_cues.clone(), saved_loops.clone())) } else { None }).expect("deck.cues.changed");
    let (cue_point, hot_cues, saved_loops) = cues(&events);
    assert_eq!((cue_point.beat.unwrap().get(), cue_point.ms.get()), (1.0, 500.0));
    assert_eq!((hot_cues.len(), hot_cues[0].index.get(), hot_cues[0].beat.unwrap().get()), (1, 3, 1.0));
    assert_eq!((saved_loops[0].index.get(), saved_loops[0].start_beat.get(), saved_loops[0].start_ms.get(), saved_loops[0].beats.get()), (1, 2.0, 1000.0, 2.0));
    engine.handle_text(&command(2, r#""cmd":"deck.loop.saved.set","deck":1,"index":2,"loop":{"start":{"frame":0},"beats":1}"#));
    assert_eq!(cues(&engine.poll()).2.len(), 2);
    engine.handle_text(&command(3, r#""cmd":"deck.loop.saved.set","deck":1,"index":2,"loop":null"#));
    assert_eq!(cues(&engine.poll()).2.len(), 1);
    engine.handle_text(&command(4, r#""cmd":"deck.loop.recall","deck":1,"index":2"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::InvalidValue, Some(4)));
    engine.handle_text(&command(5, r#""cmd":"control.set","path":"deck.1.loop.saved.1.recall","value":true"#));
    engine.handle_text(&command(6, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, RATE as usize * 2);
    let (_, state) = deck_one(&mut engine);
    let EventBody::DeckState { looping: Some(looping), position_frame, .. } = state else { panic!("a loop") };
    assert!(looping.active && looping.start_beat.get() == 2.0 && (looping.end_beat.get() - 4.0).abs() < 1e-6);
    assert!((44_100..88_200).contains(&position_frame), "the loop holds the playhead at {position_frame}");
}

#[test]
fn beat_grid_edits_report_the_whole_new_grid() {
    let cache = scratch("beatgrid");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    load_with(&mut engine, 1, GRID);
    engine.handle_text(&command(2, r#""cmd":"deck.beatgrid.shift","deck":1,"ms":100"#));
    let (_, renumbered, grid) = grid_changed(&engine.poll());
    assert_eq!((renumbered, grid.unwrap().beats[0].get()), (None, 0.1));
    engine.handle_text(&command(3, r#""cmd":"deck.beatgrid.shift","deck":1,"ms":-200"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::InvalidValue, Some(3)));
    engine.handle_text(&command(4, r#""cmd":"deck.beatgrid.set_downbeat","deck":1,"position":{"beat":2}"#));
    assert_eq!(grid_changed(&engine.poll()).2.unwrap().downbeat_index, 2);
    engine.handle_text(&command(5, r#""cmd":"deck.beatgrid.scale","deck":1,"factor":2"#));
    let (_, renumbered, grid) = grid_changed(&engine.poll());
    let grid = grid.unwrap();
    assert_eq!((renumbered, grid.bpm.get(), grid.beats.len(), grid.downbeat_index), (Some(true), 240.0, 13, 4));
    let (_, state) = deck_one(&mut engine);
    assert!(matches!(state, EventBody::DeckState { bpm: Some(bpm), .. } if bpm.get() == 240.0));
    engine.handle_text(&command(6, r#""cmd":"deck.beatgrid.reset","deck":1"#));
    let grid = grid_changed(&engine.poll()).2.unwrap();
    assert_eq!((grid.bpm.get(), grid.beats[0].get(), grid.downbeat_index), (120.0, 0.0, 0));
    // Four taps half a second apart make a 120 bpm grid through the playhead.
    engine.handle_text(&command(7, r#""cmd":"deck.seek","deck":1,"to":{"ms":700}"#));
    for tap in 0..4 {
        engine.render(22_050).unwrap();
        engine.handle_text(&command(10 + tap, r#""cmd":"deck.beatgrid.tap","deck":1"#));
    }
    let events = engine.poll();
    let grid = grid_changed(&events).2.expect("the fourth tap makes a grid");
    assert_eq!(grid.bpm.get(), 120.0);
    assert!(grid.beats.iter().any(|beat| (beat.get() - 0.7).abs() < 1e-9), "a beat at the playhead");
    assert!(events.iter().any(|e| matches!(e.body, EventBody::DeckCuesChanged { .. })));
}

#[test]
fn jog_bends_while_playing_and_searches_while_paused() {
    let cache = scratch("jog");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    load_with(&mut engine, 1, GRID);
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, 8_960);
    let (_, state) = deck_one(&mut engine);
    let EventBody::DeckState { epoch, .. } = state else { unreachable!() };
    engine.handle_text(&command(3, r#""cmd":"deck.jog","deck":1,"delta":100,"mode":"bend""#));
    run(&mut engine, 88_064);
    let (_, state) = deck_one(&mut engine);
    // 100 ticks are 100 ms of track time, at most 10 % faster, with no jump.
    assert!(position_of(&state).abs_diff(8_960 + 88_064 + 4_410) < 200, "bent to {}", position_of(&state));
    assert!(matches!(state, EventBody::DeckState { epoch: now, .. } if now == epoch));
    engine.handle_text(&command(4, r#""cmd":"deck.pause","deck":1"#));
    run(&mut engine, 4_096);
    let before = position_of(&deck_one(&mut engine).1);
    engine.handle_text(&command(5, r#""cmd":"control.set","path":"deck.1.jog","value":-10"#));
    run(&mut engine, 256);
    assert_eq!(position_of(&deck_one(&mut engine).1), before - 4_410);
    engine.handle_text(&command(6, r#""cmd":"deck.jog","deck":1,"delta":1,"mode":"scratch""#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::UnsupportedCommand, Some(6)));
    // A jog is the hand on the platter now: it takes no `at`.
    engine.handle_text(&command(7, r#""at":{"frame":0},"cmd":"deck.jog","deck":1,"delta":1"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::UnsupportedCommand, Some(7)));
}

fn playing_and_position(state: &EventBody) -> (bool, u64) {
    match state {
        EventBody::DeckState { playing, position_frame, .. } => (*playing, *position_frame),
        _ => unreachable!(),
    }
}

#[test]
fn a_quantized_seek_after_the_track_ended_applies_at_once_and_play_does_not_fire_it_later() {
    for press_play_at_the_end in [false, true] {
        let cache = scratch(&format!("ended-{press_play_at_the_end}"));
        entry(&cache, "demo", true);
        let mut engine = engine(&cache, RATE);
        // 120 bpm from 0 s on a 3 s track: a beat is 22 050 frames.
        load_deck(&mut engine, 1, 120.0, 0.0);
        engine.handle_text(&command(2, r#""cmd":"deck.quantize","deck":1,"on":true"#));
        engine.handle_text(&command(3, r#""cmd":"deck.seek","deck":1,"to":{"ms":2500},"quantize":false"#));
        engine.handle_text(&command(4, r#""cmd":"deck.play","deck":1"#));
        run(&mut engine, RATE as usize);
        let (_, state) = deck_one(&mut engine);
        assert_eq!(playing_and_position(&state), (false, 3 * RATE as u64), "the deck stops at its end");
        if press_play_at_the_end {
            engine.handle_text(&command(5, r#""cmd":"deck.play","deck":1"#));
            run(&mut engine, 2_048);
        }
        engine.handle_text(&command(6, r#""cmd":"deck.seek","deck":1,"to":{"beat":0},"quantize":false"#));
        run(&mut engine, 2_048);
        engine.handle_text(&command(7, r#""cmd":"deck.seek","deck":1,"to":{"beat":2}"#));
        run(&mut engine, 2_048);
        let (_, state) = deck_one(&mut engine);
        assert_eq!(playing_and_position(&state), (false, 44_100), "play at the end {press_play_at_the_end}: the quantized seek waits");
        engine.handle_text(&command(8, r#""cmd":"deck.play","deck":1"#));
        run(&mut engine, 22_016);
        let (_, state) = deck_one(&mut engine);
        let (playing, position) = playing_and_position(&state);
        // Half a second of play from beat 2, and no jump of 2 beats on top.
        assert!(playing && position.abs_diff(44_100 + 22_016) < 1_024, "play at the end {press_play_at_the_end}: at {position} after half a second");
    }
}

#[test]
fn quantized_beat_jumps_pressed_within_one_beat_add_up() {
    let cache = scratch("beatjumps-add-up");
    entry(&cache, "demo", true);
    let mut engine = engine(&cache, RATE);
    load_deck(&mut engine, 1, 120.0, 0.0);
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, 256);
    let started = engine.poll().iter().find_map(|e| if let EventBody::Ack { seq: 2, applied_frame, .. } = e.body { Some(applied_frame) } else { None }).expect("the play ack");
    run(&mut engine, 2_048);
    // Two jumps of one beat and, before the first lands, a third pressed a few milliseconds later.
    engine.handle_text(&command(3, r#""cmd":"control.set","path":"deck.1.beatjump","value":1"#));
    engine.handle_text(&command(4, r#""cmd":"deck.seek","deck":1,"to":{"beat":1},"relative":true,"quantize":true"#));
    run(&mut engine, 256);
    engine.handle_text(&command(5, r#""cmd":"control.set","path":"deck.1.beatjump","value":1"#));
    run(&mut engine, 22_016 + 8_960);
    let (frame, state) = deck_one(&mut engine);
    let expected = (frame - started) + 3 * 22_050;
    assert!(position_of(&state).abs_diff(expected) < 300, "at {}, expected {expected}: three beats ahead", position_of(&state));
}

#[test]
fn a_deck_keeps_its_sync_mode_across_a_load() {
    let mut engine = two_decks("sync-across-load");
    engine.handle_text(&command(2, r#""cmd":"deck.sync","deck":2,"mode":"phase","to":1"#));
    // A new track at 100 bpm on the synced deck (the offline engine loads at once).
    load_deck(&mut engine, 2, 100.0, 0.1);
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    engine.handle_text(&command(4, r#""cmd":"deck.play","deck":2"#));
    run(&mut engine, RATE as usize);
    std::thread::sleep(Duration::from_millis(120));
    let deck_two = engine.poll().into_iter().filter_map(|e| match e.body {
        EventBody::DeckState { deck, sync, tempo_ratio, beat, .. } if deck.get() == 2 => Some((sync, tempo_ratio.get(), beat.unwrap().get())),
        _ => None,
    });
    let (sync, ratio, beat) = deck_two.last().expect("a state of deck 2");
    assert_eq!(format!("{sync:?}"), "Phase", "the deck still syncs");
    assert!((ratio - 1.2).abs() < 1e-6, "deck 2 plays at ratio {ratio}");
    let a = state(&mut engine, 1).2;
    let drift = ((a - beat + 0.5).rem_euclid(1.0) - 0.5).abs();
    assert!(drift < 0.05, "beat phases differ by {drift}: {a} and {beat}");
}

#[test]
fn the_stems_of_a_playing_mix_only_deck_attach_under_the_playhead() {
    let cache = scratch("attach");
    entry(&cache, "demo", true);
    // The mix of the stems entry: its four tones summed, as a splitter's stems add up to the track.
    let path = cache.join("mix.wav");
    let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for i in 0..RATE as usize * 3 {
        let v: f32 = TONES.iter().map(|tone| 0.2 * (TAU * tone * i as f32 / RATE as f32).sin()).sum();
        writer.write_sample(v).unwrap();
        writer.write_sample(v).unwrap();
    }
    writer.finalize().unwrap();
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&command(1, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"mix":{{"path":{:?},"track_hash":"{HASH}"}}{GRID}"#, path.to_str().unwrap())));
    let epoch = engine.poll().iter().find_map(|e| if let EventBody::DeckLoaded { epoch, .. } = e.body { Some(epoch) } else { None }).expect("deck.loaded");
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    run(&mut engine, 22_016);
    engine.handle_text(&command(3, r#""cmd":"deck.stem.kill","deck":1,"stem":"drums","on":true"#));
    assert_eq!(error_of(&engine.poll()), (ErrorCode::StemsNotReady, Some(3)));
    // The split is done: its stems load onto the deck while it plays.
    let events = load_with(&mut engine, 4, &format!(r#"{GRID},"start":{{"frame":0}}"#));
    let loaded = events.iter().find_map(|e| if let EventBody::DeckLoaded { model_id, epoch, .. } = &e.body { Some((model_id.as_ref().map(|m| m.as_str().to_owned()), *epoch)) } else { None }).expect("deck.loaded");
    assert_eq!(loaded, (Some("demo".to_owned()), epoch), "the stems attach in the same epoch");
    run(&mut engine, 11_008);
    let (_, state) = deck_one(&mut engine);
    let (playing, position) = playing_and_position(&state);
    // Still playing where it was, not back at the load's `start`.
    assert!(playing && position.abs_diff(22_016 + 11_008) < 1_024, "at {position}");
    engine.handle_text(&command(5, r#""cmd":"deck.stem.kill","deck":1,"stem":"drums","on":true"#));
    assert!(engine.poll().iter().all(|e| !matches!(e.body, EventBody::Error { .. })), "stem commands work on the stems");
    engine.render(RATE as usize / 8).unwrap();
    let sound = engine.render(RATE as usize / 4).unwrap();
    // The drums (440 Hz) are killed; the voice (220 Hz) still plays.
    let (drums, voice) = (level(&sound, 440.0, RATE), level(&sound, 220.0, RATE));
    assert!(drums < 0.01 && voice > 0.1, "drums {drums}, voice {voice}");
}

#[test]
fn decks_start_on_their_crossfader_sides() {
    let cache = scratch("xfade-sides");
    let mut engine = fresh(&cache, RATE);
    engine.handle_text(&command(1, r#""cmd":"state.subscribe","id":"sides","paths":["deck.*.xfade"],"rate_hz":10"#));
    let sides: std::collections::BTreeMap<String, String> = engine
        .poll()
        .into_iter()
        .flat_map(|e| if let EventBody::ControlChanged { snapshot: true, changes, .. } = e.body { changes } else { Vec::new() })
        .map(|c| (c.path.as_str().to_owned(), serde_json::to_value(&c.value).unwrap().as_str().unwrap().to_owned()))
        .collect();
    let expected: std::collections::BTreeMap<String, String> =
        [("deck.1.xfade", "left"), ("deck.2.xfade", "right"), ("deck.3.xfade", "left"), ("deck.4.xfade", "right")].iter().map(|(p, s)| ((*p).to_owned(), (*s).to_owned())).collect();
    assert_eq!(sides, expected, "A and C left, B and D right");
}
