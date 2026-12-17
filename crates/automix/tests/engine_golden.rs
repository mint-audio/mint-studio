//! `Clock` against the engine: the same ramped transition rendered by the offline engine must put the playhead where the
//! clock says, within the engine test's tolerance of two blocks. An export of a compiled arrangement runs through the engine.
use mint_studio_automix::*;
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::protocol::EventBody;
use mint_studio_engine::{Engine, EngineConfig};
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::time::Duration;
mod support;

const RATE: u32 = 44_100;
const HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const TOLERANCE: f64 = 130.0;

/// A stems cache of `seconds` of tones for every hash, in a directory of its own so that tests can run side by side.
fn cache(name: &str, hashes: &[&str], model: &str, seconds: u32) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-golden").join(name);
    std::fs::remove_dir_all(&dir).ok();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for hash in hashes {
        let stems = dir.join("stems").join(hash).join(model);
        std::fs::create_dir_all(&stems).unwrap();
        for (name, tone) in names.iter().zip([220.0f32, 440.0, 880.0, 1760.0]) {
            let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
            let mut writer = hound::WavWriter::create(stems.join(name), spec).unwrap();
            for i in 0..RATE * seconds {
                let v = 0.2 * (TAU * tone * i as f32 / RATE as f32).sin();
                writer.write_sample(v).unwrap();
                writer.write_sample(v).unwrap();
            }
            writer.finalize().unwrap();
        }
        let meta = format!(r#"{{"schema_version":1,"track_hash":"{hash}","model_id":"{model}","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":{seconds}.0}}"#, serde_json::to_string(&names).unwrap());
        std::fs::write(stems.join("meta.json"), meta).unwrap();
        std::fs::write(stems.join("done"), "").unwrap();
    }
    dir
}

fn send(engine: &mut Engine, seq: u64, rest: &str) {
    engine.handle_text(&format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#));
}

/// The latest reported output frame and the deck's playhead in source frames at it.
fn position(engine: &mut Engine) -> (f64, f64) {
    std::thread::sleep(Duration::from_millis(120));
    let mut last = None;
    for event in engine.poll() {
        if let EventBody::DeckState { position_frame, .. } = event.body {
            last = Some((event.frame as f64, position_frame as f64));
        }
    }
    last.expect("a deck.state event")
}

/// Where the ramp starts and how long it lasts: the clock counts beats at the target bpm, so 2 beats at 150 bpm.
const RAMP_FRAMES: u64 = 35_280;

#[test]
fn the_clock_agrees_with_the_engine_over_a_ramp_of_frames() {
    follows_the_clock(true);
}

#[test]
fn the_clock_agrees_with_the_engine_over_a_ramp_of_beats() {
    follows_the_clock(false);
}

fn follows_the_clock(in_frames: bool) {
    let request = StreamRequest { buffer_frames: 256, sample_rate: RATE, ..StreamRequest::default() };
    let mut engine = Engine::open(EngineConfig { cache: cache(if in_frames { "frames" } else { "beats" }, &[HASH], "demo", 6), request }, Offline).unwrap();
    let beats: Vec<f64> = (0..40).map(|i| f64::from(i) * 0.5).collect();
    send(&mut engine, 1, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":{beats:?},"bpm":120,"downbeat_index":0}},"prepare":true"#));
    let start = std::time::Instant::now();
    while !engine.poll().iter().any(|e| matches!(e.body, EventBody::DeckReady { .. })) {
        assert!(start.elapsed() < Duration::from_secs(10), "the deck did not get ready");
        engine.render(256).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
    // The ramp command is the one `compile` emits: bpm and ramp beats in the deck's beats, timed against the deck.
    let ramp = ScheduledCommand { at: Some(At::Beat { deck: 1, beat: 2.0 }), tag: None, command: Command::Tempo { deck: 1, bpm: 150.0, ramp: Some(Ramp { beats: 2.0 }) } };
    let mut wire = serde_json::to_value(ramp.wire(2)).unwrap();
    if in_frames {
        wire["ramp"] = serde_json::json!({ "frames": RAMP_FRAMES });
    }
    let text = wire.to_string();
    send(&mut engine, 3, r#""cmd":"deck.play","deck":1"#);
    engine.render(256).unwrap();
    engine.handle_text(&text);

    let clock = Clock::new(&[TempoPoint { beat: 0.0, bpm: 120.0, ramp_beats: None }, TempoPoint { beat: 2.0, bpm: 150.0, ramp_beats: Some(2.0) }], RATE);
    let mut rendered = 256usize;
    // Before, during and after the ramp, which spans mix beats 2 to 3.8 (1 s to 1.8 s).
    for seconds in [0.5, 1.0, 1.4, 1.8, 2.2, 2.8] {
        let wanted = (f64::from(RATE) * seconds) as usize / 256 * 256;
        while rendered < wanted {
            engine.render(256).unwrap();
            rendered += 256;
        }
        let (reported, played) = position(&mut engine);
        let at = played / (f64::from(RATE) / 2.0);
        let expected = clock.beat(reported / f64::from(RATE)) * f64::from(RATE) / 2.0;
        assert!((played - expected).abs() <= TOLERANCE, "{seconds} s: the engine is at source frame {played}, the clock says {expected}");
        let frame = clock.frame(at) as f64;
        assert!((frame - reported).abs() <= TOLERANCE * 1.25, "{seconds} s: beat {at} is frame {frame} on the clock, {reported} in the engine");
    }
}

#[test]
fn an_exported_arrangement_is_accepted_by_the_engine_in_frame_order() {
    let mut request = support::request(2, 5);
    for track in &mut request.tracks {
        track.duration_seconds = 48.0;
        track.beats.retain(|b| *b < 48.0);
        let count = track.beats.len() as f64;
        for (k, section) in track.sections.iter_mut().enumerate() {
            (section.start_beat, section.end_beat) = ((k as f64 * count / 6.0).floor(), ((k + 1) as f64 * count / 6.0).floor());
        }
    }
    let arrangement = plan(&request).unwrap();
    assert!(arrangement.songs.len() >= 2, "the sample set needs a transition: {:?}", arrangement.diagnostics);
    let options = CompileOptions::new(RATE, Playback::Export);
    let commands = compile(&arrangement, &request.tracks, &options).unwrap();
    let frames: Vec<u64> = commands.iter().map(|c| match c.at {
        Some(At::Frame { frame }) => frame,
        other => panic!("an export command is timed by frame, not {other:?}"),
    }).collect();
    assert!(frames.windows(2).all(|w| w[0] <= w[1]), "the script's frames must not decrease");
    assert!(commands.iter().all(|c| c.tag.as_deref() == Some(tag_of(&arrangement.id).as_str())));

    let hashes: Vec<&str> = request.tracks.iter().map(|t| t.track_hash.as_str()).collect();
    let cache = cache("export", &hashes, "htdemucs", 48);
    let script: Vec<String> = commands.iter().enumerate().map(|(i, c)| serde_json::to_string(&c.wire(i as u64)).unwrap()).collect();
    let duration = Clock::new(&arrangement.tempo, RATE).frame(arrangement.total_beats);
    let out = cache.join("set.wav");
    let request = StreamRequest { buffer_frames: 256, sample_rate: 48_000, ..StreamRequest::default() };
    let mut engine = Engine::open(EngineConfig { cache, request }, Offline).unwrap();
    send(&mut engine, 1, &format!(r#""cmd":"export.start","export_id":"set","path":{},"format":"wav","sample_rate":{RATE},"bit_depth":32,"duration_frames":{duration},"script":[{}]"#, serde_json::to_string(&out.to_string_lossy()).unwrap(), script.join(",")));
    let start = std::time::Instant::now();
    let done = loop {
        let found = engine.poll().into_iter().find(|e| matches!(e.body, EventBody::ExportDone { .. } | EventBody::Error { .. }));
        if let Some(event) = found {
            break event.body;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the export did not finish");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(matches!(done, EventBody::ExportDone { .. }), "{done:?}");
    assert_eq!(hound::WavReader::open(&out).unwrap().duration() as u64, duration);
}
