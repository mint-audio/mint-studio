//! The master clock and the pad grid end to end on the offline backend, with generated clips and stems.
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::protocol::{ClockSource, ErrorCode, Event, EventBody, PadState};
use mint_studio_engine::{Engine, EngineConfig};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};

const RATE: u32 = 44_100;
/// Frames per clock beat at the clock's starting 120 bpm.
const BEAT: u64 = RATE as u64 / 2;
const HASH: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const TONES: [f32; 4] = [220.0, 440.0, 880.0, 1760.0];

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pads-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn engine(cache: &Path, rate: u32) -> Engine {
    let request = StreamRequest { buffer_frames: 256, sample_rate: rate, ..StreamRequest::default() };
    Engine::open(EngineConfig { cache: cache.to_path_buf(), request }, Offline).unwrap()
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

/// Writes a stereo wav at `rate` whose frame `i` is `sample(i)`.
fn clip_file(path: &Path, rate: u32, frames: usize, sample: impl Fn(usize) -> f32) {
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..frames {
        writer.write_sample(sample(i)).unwrap();
        writer.write_sample(sample(i)).unwrap();
    }
    writer.finalize().unwrap();
}

fn load_clip(engine: &mut Engine, seq: u64, row: u8, column: u8, path: &Path, rest: &str) -> Vec<Event> {
    engine.handle_text(&command(seq, &format!(r#""cmd":"clip.load","row":{row},"column":{column},"clip":{{"path":{:?},"bpm":120,"beats":4}}{rest}"#, path.to_str().unwrap())));
    engine.poll()
}

fn states(events: &[Event]) -> Vec<(u8, u8, PadState, u64, Option<f64>)> {
    events.iter().filter_map(|e| if let EventBody::ClipState { row, column, state, at_beat, .. } = &e.body { Some((row.get(), column.get(), *state, e.frame, at_beat.map(|b| b.get()))) } else { None }).collect()
}

fn errors(events: &[Event]) -> Vec<(ErrorCode, Option<u64>)> {
    events.iter().filter_map(|e| if let EventBody::Error { code, seq, .. } = &e.body { Some((*code, *seq)) } else { None }).collect()
}

/// Renders `frames` in callback-sized pieces, polling after each, and returns the left channel and the events.
fn play(engine: &mut Engine, frames: usize) -> (Vec<f32>, Vec<Event>) {
    let (mut left, mut events) = (Vec::with_capacity(frames), Vec::new());
    for _ in 0..frames / 256 {
        left.extend(engine.render(256).unwrap().chunks_exact(2).map(|frame| frame[0]));
        events.extend(engine.poll());
    }
    (left, events)
}

fn first_sound(left: &[f32], from: usize) -> usize {
    from + left[from..].iter().position(|s| s.abs() > 1e-6).expect("some sound")
}

#[test]
fn hello_lists_the_clock_and_the_pad_grid() {
    let cache = scratch("hello");
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&command(1, r#""cmd":"hello","protocol":{"major":1,"minor":2}"#));
    let hello = engine.poll().into_iter().find_map(|e| if let EventBody::Hello { features, grid, .. } = e.body { Some((features.unwrap(), grid.unwrap())) } else { None }).unwrap();
    let names: Vec<String> = hello.0.iter().map(|f| serde_json::to_value(f).unwrap().as_str().unwrap().to_owned()).collect();
    for wanted in ["clock", "pad_grid", "clip_capture"] {
        assert!(names.iter().any(|n| n == wanted), "{wanted} is missing from {names:?}");
    }
    assert_eq!((hello.1.rows.get(), hello.1.columns.get()), (8, 8));
}

#[test]
fn the_clock_runs_without_decks_and_takes_tempo_taps_and_bars() {
    let cache = scratch("clock");
    let mut engine = engine(&cache, RATE);
    engine.handle_text(&command(1, r#""cmd":"clock.set_tempo","bpm":100"#));
    assert_eq!(errors(&engine.poll()), [(ErrorCode::InvalidValue, Some(1))], "a clock following decks takes no tempo");
    engine.handle_text(&command(2, r#""cmd":"clock.source","source":"internal""#));
    engine.handle_text(&command(3, r#""cmd":"clock.set_tempo","bpm":90,"beats_per_bar":3"#));
    let (_, events) = play(&mut engine, BEAT as usize * 8);
    let last = events.iter().rev().find_map(|e| if let EventBody::ClockState { bpm, beat, bar, bar_beat, beats_per_bar, source, .. } = &e.body { Some((e.frame, bpm.get(), beat.get(), *bar, bar_beat.get(), beats_per_bar.get(), *source)) } else { None }).unwrap();
    let (frame, bpm, beat, bar, bar_beat, per_bar, source) = last;
    assert_eq!((bpm, source), (90.0, ClockSource::Internal));
    // 120 bpm until the set_tempo applied (frame 0), then 90.
    assert!((beat - frame as f64 * 90.0 / (60.0 * RATE as f64)).abs() < 1e-6, "beat {beat} at frame {frame}");
    // The first bar keeps four beats; three-beat bars start with the next.
    assert_eq!(per_bar, 3);
    assert_eq!(bar, if beat < 4.0 { 0 } else { 1 + ((beat - 4.0) / 3.0) as u64 });
    assert!((bar_beat - if beat < 4.0 { beat } else { (beat - 4.0) % 3.0 }).abs() < 1e-6);
    // Four taps half a second apart give 120 bpm.
    let mut events = Vec::new();
    for seq in 10..14 {
        engine.handle_text(&command(seq, r#""cmd":"clock.tap""#));
        events.extend(play(&mut engine, RATE as usize / 2).1);
    }
    assert!(errors(&events).is_empty());
    let bpm = events.iter().rev().find_map(|e| if let EventBody::ClockState { bpm, .. } = &e.body { Some(bpm.get()) } else { None }).unwrap();
    assert!((bpm - 120.0).abs() < 0.2, "taps gave {bpm}");
}

#[test]
fn a_launch_lands_exactly_on_the_quantize_line() {
    let dir = scratch("launch");
    let file = dir.join("dc.wav");
    clip_file(&file, RATE, BEAT as usize * 4, |_| 0.5);
    let mut engine = engine(&dir, RATE);
    let events = load_clip(&mut engine, 1, 1, 1, &file, "");
    assert_eq!(states(&events), [(1, 1, PadState::Loaded, 0, None)]);
    play(&mut engine, 10_240);
    engine.handle_text(&command(2, r#""cmd":"clip.launch","row":1,"column":1"#));
    engine.handle_text(&command(3, r#""cmd":"clip.load","row":1,"column":1,"clip":{"path":"x.wav","bpm":120,"beats":4}"#));
    // A launch at a clock bar fires exactly then, whatever the grid quantize.
    let file2 = dir.join("dc2.wav");
    clip_file(&file2, RATE, BEAT as usize * 4, |_| 0.25);
    let loaded = load_clip(&mut engine, 4, 2, 1, &file2, "");
    assert_eq!(errors(&loaded), [(ErrorCode::PadBusy, Some(3))], "a queued pad takes no new clip");
    engine.handle_text(&command(5, r#""at":{"clock":{"bar":2}},"cmd":"clip.launch","row":2,"column":1"#));
    let (left, events) = play(&mut engine, BEAT as usize * 9);
    let offset = 10_240;
    // The next bar starts at clock beat 4: frame 4 × 22050.
    assert_eq!(first_sound(&left, 0) + offset, 4 * BEAT as usize);
    assert!(left[4 * BEAT as usize - offset] > 0.4);
    let second = 8 * BEAT as usize - offset;
    assert!((left[second - 1] - left[second - 2]).abs() < 1e-3 && (left[second] - left[second - 1]) > 0.2, "row 2 starts at frame {}", 8 * BEAT);
    let pad = states(&events);
    assert_eq!(pad[0], (1, 1, PadState::Queued, offset as u64, Some(4.0)));
    assert!(pad.contains(&(1, 1, PadState::Playing, 4 * BEAT, None)));
    assert!(pad.contains(&(2, 1, PadState::Playing, 8 * BEAT, None)));
    let ack = events.iter().find_map(|e| if let EventBody::Ack { seq: 5, applied_frame, .. } = e.body { Some(applied_frame) } else { None });
    assert_eq!(ack, Some(8 * BEAT));
}

#[test]
fn a_queued_clip_replaces_the_playing_one_at_the_line() {
    let dir = scratch("replace");
    let (up, down, other) = (dir.join("up.wav"), dir.join("down.wav"), dir.join("other.wav"));
    clip_file(&up, RATE, BEAT as usize * 4, |_| 0.5);
    clip_file(&down, RATE, BEAT as usize * 4, |_| -0.25);
    clip_file(&other, RATE, BEAT as usize * 4, |_| 0.1);
    let mut engine = engine(&dir, RATE);
    load_clip(&mut engine, 1, 3, 1, &up, "");
    load_clip(&mut engine, 2, 3, 2, &down, "");
    load_clip(&mut engine, 3, 3, 3, &other, "");
    engine.handle_text(&command(4, r#""cmd":"clip.launch","row":3,"column":1,"quantize":"off""#));
    play(&mut engine, 2560);
    // A newer queued pad replaces the older one in the row.
    engine.handle_text(&command(5, r#""cmd":"clip.launch","row":3,"column":3"#));
    engine.handle_text(&command(6, r#""cmd":"clip.launch","row":3,"column":2"#));
    let (left, events) = play(&mut engine, BEAT as usize * 5);
    let line = 4 * BEAT as usize - 2560;
    assert!((left[line - 1] - 0.5).abs() < 0.01, "the first pad plays up to the line: {}", left[line - 1]);
    // From the line the new pad plays, under the first one's 5 ms fade.
    assert!(left[line] < left[line - 1] - 0.2);
    assert!((left[line + 300] + 0.25).abs() < 0.01, "only the new pad after the fade: {}", left[line + 300]);
    let pad = states(&events);
    assert!(pad.contains(&(3, 3, PadState::Queued, 2560, Some(4.0))));
    assert!(pad.contains(&(3, 3, PadState::Loaded, 2560, None)), "the newer launch sends the older back: {pad:?}");
    assert!(pad.contains(&(3, 1, PadState::Loaded, 4 * BEAT, None)));
    assert!(pad.contains(&(3, 2, PadState::Playing, 4 * BEAT, None)));
    // A stop at the next bar.
    engine.handle_text(&command(7, r#""cmd":"clip.stop","row":3"#));
    let (left, events) = play(&mut engine, BEAT as usize * 4);
    assert!(left.iter().rev().take(1000).all(|s| s.abs() < 1e-6), "the row is silent after its stop");
    assert!(states(&events).iter().any(|s| s.0 == 3 && s.1 == 2 && s.2 == PadState::Stopping && s.4 == Some(8.0)));
    assert!(states(&events).contains(&(3, 2, PadState::Loaded, 8 * BEAT, None)));
}

#[test]
fn a_gate_pad_stops_when_released() {
    let dir = scratch("gate");
    let file = dir.join("dc.wav");
    clip_file(&file, RATE, BEAT as usize * 4, |_| 0.5);
    let mut engine = engine(&dir, RATE);
    load_clip(&mut engine, 1, 1, 1, &file, r#","mode":"gate""#);
    engine.handle_text(&command(2, r#""cmd":"clip.launch","row":1,"column":1,"quantize":"off""#));
    let (left, _) = play(&mut engine, BEAT as usize * 6);
    assert!(left[BEAT as usize * 5] > 0.4, "a held gate pad repeats");
    let released = engine.frame();
    engine.handle_text(&command(3, r#""cmd":"clip.launch","row":1,"column":1,"action":"release""#));
    let (left, events) = play(&mut engine, 2560);
    assert!(left[0] > 0.4 && left[100] < left[0] && left[100] > 0.0, "the release fades over 5 ms");
    assert!(left[230..].iter().all(|s| s.abs() < 1e-6), "silent once the fade is over");
    assert!(states(&events).contains(&(1, 1, PadState::Loaded, released, None)));
    // Released before its start, a gate pad leaves the queue.
    engine.handle_text(&command(4, r#""cmd":"clip.launch","row":1,"column":1"#));
    engine.handle_text(&command(5, r#""cmd":"clip.launch","row":1,"column":1,"action":"release""#));
    let (left, events) = play(&mut engine, BEAT as usize * 4);
    assert!(left.iter().all(|s| s.abs() < 1e-6));
    let pad = states(&events);
    assert_eq!(pad.iter().map(|s| s.2).collect::<Vec<_>>(), [PadState::Queued, PadState::Loaded]);
}

#[test]
fn a_clip_that_follows_the_tempo_stays_in_phase_after_a_tempo_change() {
    let dir = scratch("follow");
    let file = dir.join("clicks.wav");
    // A click on each of four beats, at 120 bpm.
    clip_file(&file, RATE, BEAT as usize * 4, |i| if (i % BEAT as usize) < 200 { 0.8 * (TAU * 2000.0 * i as f32 / RATE as f32).sin() } else { 0.0 });
    let mut engine = engine(&dir, RATE);
    engine.handle_text(&command(1, r#""cmd":"clock.source","source":"internal""#));
    load_clip(&mut engine, 2, 1, 1, &file, "");
    engine.handle_text(&command(3, r#""cmd":"clip.launch","row":1,"column":1,"quantize":"off""#));
    play(&mut engine, BEAT as usize * 2);
    // From frame 2 beats in, 132 bpm.
    let change = engine.frame();
    engine.handle_text(&command(4, r#""cmd":"clock.set_tempo","bpm":132"#));
    let (left, events) = play(&mut engine, BEAT as usize * 22);
    assert!(errors(&events).is_empty());
    let after = 132.0 / (60.0 * RATE as f64);
    // The clock's beats from the change on, where the clicks must be.
    let beats: Vec<usize> = (3..20).map(|beat| change as usize + ((beat as f64 - 2.0) / after).round() as usize).collect();
    let rendered_from = change as usize;
    let mut worst = 0usize;
    for (n, expected) in beats.iter().enumerate() {
        let at = expected - rendered_from;
        let window = &left[at - 600..at + 600];
        let onset = window.iter().position(|s| s.abs() > 0.2).unwrap_or_else(|| panic!("no click near beat {}", n + 3)) as i64 - 600;
        worst = worst.max(onset.unsigned_abs() as usize);
    }
    // Within 5 ms of the clock's beat, pass after pass.
    assert!(worst < 220, "a click was {worst} frames off its beat");
    assert!(states(&events).iter().filter(|s| s.2 == PadState::Playing).count() >= 4, "a clip.state at each pass start");
}

/// A cache entry of `seconds` with one tone per stem.
fn entry(cache: &Path, seconds: usize) {
    let dir = cache.join("stems").join(HASH).join("demo");
    std::fs::create_dir_all(&dir).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (name, tone) in names.iter().zip(TONES) {
        clip_file(&dir.join(name), RATE, RATE as usize * seconds, |i| 0.2 * (TAU * tone * i as f32 / RATE as f32).sin());
    }
    let meta = format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"demo","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":{seconds}.0}}"#, serde_json::to_string(&names).unwrap());
    std::fs::write(dir.join("meta.json"), meta).unwrap();
    std::fs::write(dir.join("done"), "").unwrap();
}

fn load_deck(engine: &mut Engine, seconds: usize) {
    let beats: Vec<f64> = (0..seconds * 2).map(|i| i as f64 * 0.5).collect();
    engine.handle_text(&command(1, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":{beats:?},"bpm":120,"downbeat_index":0}},"prepare":true"#)));
    engine.poll();
}

#[test]
fn a_capture_writes_the_decks_stems_for_the_bars_and_loads_the_pad() {
    let cache = scratch("capture");
    entry(&cache, 6);
    let mut engine = engine(&cache, RATE);
    load_deck(&mut engine, 6);
    let path = cache.join("captured.wav");
    let capture = |seq: u64, bars: u8| command(seq, &format!(r#""cmd":"clip.capture","deck":1,"stems":["drums","bass"],"bars":{bars},"row":4,"column":2,"path":{:?}"#, path.to_str().unwrap()));
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    play(&mut engine, RATE as usize * 5 / 2);
    // Two bars before the playhead (at beat 5) do not exist.
    engine.handle_text(&capture(3, 2));
    assert_eq!(errors(&engine.poll()), [(ErrorCode::InvalidValue, Some(3))]);
    engine.handle_text(&capture(4, 1));
    let events = engine.poll();
    let (stems, clip, regions, frames) = events.iter().find_map(|e| if let EventBody::ClipCaptured { seq: 4, stems, clip, source_regions, frames, .. } = &e.body { Some((stems.clone(), clip.clone(), source_regions.clone(), frames.get())) } else { None }).expect("clip.captured");
    assert_eq!(stems.len(), 2);
    assert_eq!((clip.bpm.get(), clip.beats.get(), frames), (120.0, 4.0, 4 * BEAT));
    assert_eq!((regions[0].source_beat, regions[0].beats.get()), (0, 4));
    let captured = events.iter().position(|e| matches!(e.body, EventBody::ClipCaptured { .. })).unwrap();
    let loaded = events.iter().position(|e| matches!(e.body, EventBody::ClipState { state: PadState::Loaded, seq: Some(4), .. })).expect("the pad holds the clip");
    assert!(captured < loaded, "clip.captured comes first");
    // The file is the drums and the bass of the first bar, summed at unity, whatever the deck's gains.
    let mut reader = hound::WavReader::open(&path).unwrap();
    assert_eq!((reader.spec().channels, reader.spec().bits_per_sample, reader.spec().sample_rate), (2, 32, RATE));
    let samples: Vec<f32> = reader.samples::<f32>().map(Result::unwrap).collect();
    assert_eq!(samples.len(), 2 * 4 * BEAT as usize);
    let worst = samples.chunks_exact(2).enumerate().map(|(i, pair)| {
        let wanted = 0.2 * (TAU * TONES[1] * i as f32 / RATE as f32).sin() + 0.2 * (TAU * TONES[2] * i as f32 / RATE as f32).sin();
        (pair[0] - wanted).abs().max((pair[1] - wanted).abs())
    });
    assert!(worst.fold(0.0f32, f32::max) < 1e-6);
    // The pad plays it.
    engine.handle_text(&command(5, r#""cmd":"deck.pause","deck":1"#));
    engine.handle_text(&command(6, r#""cmd":"clip.launch","row":4,"column":2,"quantize":"off""#));
    let (left, _) = play(&mut engine, RATE as usize);
    assert!(left[RATE as usize / 2..].iter().any(|s| s.abs() > 0.2));
}

#[test]
fn the_pads_hold_at_most_their_budget() {
    let dir = scratch("budget");
    // An engine at 8 kHz keeps two minutes of clip small.
    let rate = 8_000;
    let file = dir.join("long.wav");
    clip_file(&file, rate, rate as usize * 120, |i| if i % 800 == 0 { 0.5 } else { 0.0 });
    let mut engine = engine(&dir, rate);
    let load = |seq: u64, column: u8| command(seq, &format!(r#""cmd":"clip.load","row":1,"column":{column},"clip":{{"path":{:?},"bpm":20,"beats":40}}"#, file.to_str().unwrap()));
    for column in 1..=5 {
        engine.handle_text(&load(column as u64, column));
    }
    assert!(errors(&engine.poll()).is_empty());
    engine.handle_text(&load(6, 6));
    engine.handle_text(&command(7, r#""cmd":"clip.load","row":1,"column":7,"clip":{"path":"missing.wav","bpm":20,"beats":41}"#));
    engine.handle_text(&command(8, r#""cmd":"clip.launch","row":2,"column":1"#));
    let events = engine.poll();
    assert_eq!(errors(&events), [(ErrorCode::PadMemory, Some(6)), (ErrorCode::InvalidValue, Some(7)), (ErrorCode::PadEmpty, Some(8))]);
    let rows: Vec<_> = events.iter().filter_map(|e| if let EventBody::Error { row, column, .. } = &e.body { Some((row.map(|r| r.get()), column.map(|c| c.get()))) } else { None }).collect();
    assert_eq!(rows, [(Some(1), Some(6)), (Some(1), Some(7)), (Some(2), Some(1))]);
    // Replacing a pad's clip counts the new clip only, and unloading frees its share.
    engine.handle_text(&load(10, 5));
    engine.handle_text(&command(11, r#""cmd":"clip.unload","row":1,"column":5"#));
    engine.handle_text(&load(12, 6));
    engine.handle_text(&command(13, r#""cmd":"clip.unload","row":1,"column":4"#));
    let events = engine.poll();
    assert!(errors(&events).is_empty(), "{:?}", errors(&events));
    assert!(states(&events).contains(&(1, 5, PadState::Empty, 0, None)));
    // A file shorter than the clip says so.
    engine.handle_text(&command(14, &format!(r#""cmd":"clip.load","row":2,"column":1,"clip":{{"path":{:?},"bpm":120,"beats":4,"start_ms":119000}}"#, file.to_str().unwrap())));
    assert_eq!(errors(&engine.poll()), [(ErrorCode::InvalidValue, Some(14))]);
}

#[test]
fn row_controls_shape_the_row_and_meters_report_it() {
    let dir = scratch("rows");
    let file = dir.join("dc.wav");
    clip_file(&file, RATE, BEAT as usize * 4, |_| 0.5);
    let mut engine = engine(&dir, RATE);
    load_clip(&mut engine, 1, 5, 1, &file, "");
    engine.handle_text(&command(2, r#""cmd":"row.gain","row":5,"gain":0.5"#));
    engine.handle_text(&command(3, r#""cmd":"clip.launch","row":5,"column":1,"quantize":"off""#));
    let (left, _) = play(&mut engine, RATE as usize);
    assert!((left[left.len() - 1] - 0.25).abs() < 0.01, "half gain: {}", left[left.len() - 1]);
    // Meters go out 30 times a second.
    std::thread::sleep(std::time::Duration::from_millis(40));
    let (_, events) = play(&mut engine, 256);
    let rows = events.iter().rev().find_map(|e| if let EventBody::Meter { rows: Some(rows), .. } = &e.body { Some(rows.clone()) } else { None }).expect("meters with rows");
    assert_eq!(rows.len(), 8);
    assert!(rows[4].peak[0].get() > 0.2 && rows[0].peak[0].get() == 0.0);
    engine.handle_text(&command(4, r#""cmd":"row.mute","row":5,"on":true"#));
    engine.handle_text(&command(5, r#""cmd":"control.set","path":"grid.quantize","value":"beat""#));
    engine.handle_text(&command(6, r#""cmd":"state.subscribe","id":"pads","paths":["row.5.*","clip.5.1.state","grid.quantize","clock.*"],"rate_hz":10"#));
    let (left, events) = play(&mut engine, RATE as usize);
    assert!(left[left.len() - 1].abs() < 1e-3, "a muted row is not in the master");
    let snapshot: Vec<(String, serde_json::Value)> = events.iter().flat_map(|e| if let EventBody::ControlChanged { snapshot: true, changes, .. } = &e.body { changes.iter().map(|c| (c.path.as_str().to_owned(), serde_json::to_value(&c.value).unwrap())).collect() } else { Vec::new() }).collect();
    let value = |path: &str| snapshot.iter().find(|(p, _)| p == path).map(|(_, v)| v.clone()).unwrap_or_else(|| panic!("{path} not in {snapshot:?}"));
    assert_eq!(value("row.5.gain"), serde_json::json!(0.5));
    assert_eq!(value("row.5.mute"), serde_json::json!(true));
    assert_eq!(value("clip.5.1.state"), serde_json::json!("playing"));
    assert_eq!(value("grid.quantize"), serde_json::json!("beat"));
    assert_eq!(value("clock.bpm"), serde_json::json!(120.0));
}
