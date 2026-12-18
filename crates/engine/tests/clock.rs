//! The master clock following decks, and decks following the clock, end to end on the offline backend with generated
//! stems (docs/engine-protocol.md, Master clock and Slip, reverse and censor).
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::protocol::{ClockSource, ErrorCode, Event, EventBody};
use mint_studio_engine::{Engine, EngineConfig};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RATE: u32 = 44_100;
const HASH: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const SECONDS: usize = 20;
const TONES: [f32; 4] = [220.0, 440.0, 880.0, 1760.0];

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("clock-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A finished cache entry of twenty seconds: one tone per stem.
fn entry(cache: &Path) {
    let dir = cache.join("stems").join(HASH).join("demo");
    std::fs::create_dir_all(&dir).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (name, tone) in names.iter().zip(TONES) {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut writer = hound::WavWriter::create(dir.join(name), spec).unwrap();
        for i in 0..RATE as usize * SECONDS {
            let v = 0.2 * (TAU * tone * i as f32 / RATE as f32).sin();
            writer.write_sample(v).unwrap();
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
    }
    let meta = format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"demo","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":{SECONDS}.0}}"#, serde_json::to_string(&names).unwrap());
    std::fs::write(dir.join("meta.json"), meta).unwrap();
    std::fs::write(dir.join("done"), "").unwrap();
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

fn engine(name: &str) -> Engine {
    let cache = scratch(name);
    entry(&cache);
    let request = StreamRequest { buffer_frames: 256, sample_rate: RATE, ..StreamRequest::default() };
    Engine::open(EngineConfig { cache, request }, Offline).unwrap()
}

/// Loads the stems on a deck with a grid of `bpm` whose first beat is at `first` seconds, or without a grid.
fn load(engine: &mut Engine, deck: u8, grid: Option<(f64, f64)>) {
    let grid = grid.map_or(String::new(), |(bpm, first)| {
        let beats: Vec<f64> = (0..(SECONDS as f64 * bpm / 60.0) as usize).map(|i| first + i as f64 * 60.0 / bpm).collect();
        format!(r#","beat_grid":{{"beats":{beats:?},"bpm":{bpm},"downbeat_index":0}}"#)
    });
    engine.handle_text(&command(50 + deck as u64, &format!(r#""cmd":"deck.load","deck":{deck},"track":{{"plugin_id":"p","track_id":"t{deck}"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}}{grid},"prepare":true"#)));
    let errors = errors(&engine.poll());
    assert!(errors.is_empty(), "{errors:?}");
}

fn errors(events: &[Event]) -> Vec<(ErrorCode, Option<u64>)> {
    events.iter().filter_map(|e| if let EventBody::Error { code, seq, .. } = &e.body { Some((*code, *seq)) } else { None }).collect()
}

/// Sends commands and checks that each was accepted.
fn send(engine: &mut Engine, commands: &[&str]) {
    for (n, text) in commands.iter().enumerate() {
        engine.handle_text(&command(100 + n as u64, text));
    }
    let errors = errors(&engine.poll());
    assert!(errors.is_empty(), "{errors:?}");
}

/// Renders in callback-sized pieces, polling after each, and returns the events, ending with fresh `deck.state` and
/// `clock.state` (they are sent at most 30 times a second of wall time).
fn run(engine: &mut Engine, frames: usize) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..frames.div_ceil(256) {
        engine.render(256).unwrap();
        events.extend(engine.poll());
    }
    std::thread::sleep(Duration::from_millis(50));
    events.extend(engine.poll());
    events
}

#[derive(Debug, Clone, Copy)]
struct Clock {
    frame: u64,
    bpm: f64,
    beat: f64,
    source: ClockSource,
    master: Option<u8>,
    pinned: bool,
    epoch: u64,
}

fn clock(events: &[Event]) -> Clock {
    events
        .iter()
        .rev()
        .find_map(|e| match &e.body {
            EventBody::ClockState { bpm, beat, source, master_deck, pinned, epoch, .. } => Some(Clock { frame: e.frame, bpm: bpm.get(), beat: beat.get(), source: *source, master: master_deck.map(|d| d.get()), pinned: *pinned, epoch: *epoch }),
            _ => None,
        })
        .expect("a clock.state")
}

#[derive(Debug, Clone, Copy)]
struct DeckView {
    frame: u64,
    position: u64,
    beat: Option<f64>,
    ratio: f64,
    bpm: Option<f64>,
    locked: bool,
}

/// The newest `deck.state` of a deck.
fn deck(events: &[Event], deck: u8) -> DeckView {
    events
        .iter()
        .rev()
        .find_map(|e| match &e.body {
            EventBody::DeckState { deck: d, position_frame, beat, tempo_ratio, bpm, sync_locked, .. } if d.get() == deck => {
                Some(DeckView { frame: e.frame, position: *position_frame, beat: beat.map(|b| b.get()), ratio: tempo_ratio.get(), bpm: bpm.map(|b| b.get()), locked: *sync_locked })
            }
            _ => None,
        })
        .expect("a deck.state")
}

/// How far apart the clock's and a deck's beat fractions are, at the clock's frame.
fn phase_off(clock: &Clock, deck: &DeckView) -> f64 {
    let deck_beat = deck.beat.unwrap() + (clock.frame as f64 - deck.frame as f64) * deck.bpm.unwrap() / (60.0 * RATE as f64);
    fraction_off(clock.beat - deck_beat)
}

/// `value` wrapped into `[-0.5, 0.5)`.
fn fraction_off(value: f64) -> f64 {
    (value + 0.5).rem_euclid(1.0) - 0.5
}

#[test]
fn the_clock_follows_the_master_deck_hands_over_and_unpins() {
    let mut engine = engine("follow");
    load(&mut engine, 1, Some((128.0, 0.1)));
    load(&mut engine, 2, Some((100.0, 0.0)));
    send(&mut engine, &[r#""cmd":"deck.play","deck":1"#]);
    let events = run(&mut engine, RATE as usize);
    let followed = clock(&events);
    assert_eq!((followed.source, followed.master, followed.pinned), (ClockSource::Deck, Some(1), false));
    assert!((followed.bpm - 128.0).abs() < 0.05, "the clock runs at {} bpm", followed.bpm);
    // The clock's beat fraction is the deck's at the same frame: deck beat = (frame / rate - 0.1) * 128 / 60.
    let deck_beat = (followed.frame as f64 / RATE as f64 - 0.1) * 128.0 / 60.0;
    assert!(fraction_off(followed.beat - deck_beat).abs() < 0.01, "clock beat {} against deck beat {deck_beat}", followed.beat);

    // Deck 2 starts later; when the master pauses, it takes over with its own tempo and phase.
    send(&mut engine, &[r#""cmd":"deck.play","deck":2"#]);
    run(&mut engine, RATE as usize / 2);
    send(&mut engine, &[r#""cmd":"deck.pause","deck":1"#]);
    let events = run(&mut engine, RATE as usize);
    let handed = clock(&events);
    assert_eq!(handed.master, Some(2));
    assert!((handed.bpm - 100.0).abs() < 0.05, "the clock runs at {} bpm", handed.bpm);
    assert!(handed.epoch > followed.epoch, "a new master is a phase jump");
    let deck_two = deck(&events, 2);
    assert!(phase_off(&handed, &deck_two).abs() < 0.03, "clock {handed:?} against deck 2 {deck_two:?}");

    // A pinned deck stays master while paused; loading a gridless track unpins it.
    send(&mut engine, &[r#""cmd":"clock.source","source":"deck","deck":1"#]);
    let pinned = clock(&run(&mut engine, 2_560));
    assert_eq!((pinned.master, pinned.pinned), (Some(1), true));
    load(&mut engine, 1, None);
    let unpinned = clock(&run(&mut engine, 2_560));
    assert_eq!((unpinned.master, unpinned.pinned), (Some(2), false));
}

#[test]
fn a_master_playing_backwards_leaves_the_clock_running_forwards() {
    let mut engine = engine("reverse");
    load(&mut engine, 1, Some((128.0, 0.0)));
    send(&mut engine, &[r#""cmd":"deck.seek","deck":1,"to":{"frame":441000}"#, r#""cmd":"deck.play","deck":1"#]);
    let before = clock(&run(&mut engine, RATE as usize));
    send(&mut engine, &[r#""cmd":"deck.reverse","deck":1,"on":true"#]);
    let events = run(&mut engine, RATE as usize);
    let free = clock(&events);
    let seconds = (free.frame - before.frame) as f64 / RATE as f64;
    assert!((free.beat - before.beat - seconds * 128.0 / 60.0).abs() < 0.05, "the clock ran from beat {} to {} in {seconds} s", before.beat, free.beat);
    assert!(deck(&events, 1).position < 441_000 + RATE as u64, "the deck went backwards");
    // Forward play again: the clock catches up with the deck's phase by a jump.
    send(&mut engine, &[r#""cmd":"deck.reverse","deck":1,"on":false"#]);
    let events = run(&mut engine, RATE as usize / 2);
    let caught = clock(&events);
    assert!(caught.epoch > free.epoch);
    let deck_one = deck(&events, 1);
    assert!(phase_off(&caught, &deck_one).abs() < 0.03, "clock {caught:?} against deck {deck_one:?}");
}

/// Deck 1 (128 bpm) leads the clock; deck 2 (100 bpm, beats 0.2 s late) syncs to the clock before or after it plays.
fn follower(name: &str, sync_first: bool) -> DeckView {
    let mut engine = engine(name);
    load(&mut engine, 1, Some((128.0, 0.0)));
    load(&mut engine, 2, Some((100.0, 0.2)));
    send(&mut engine, &[r#""cmd":"deck.play","deck":1"#]);
    run(&mut engine, RATE as usize / 2);
    let sync = r#""cmd":"deck.sync","deck":2,"mode":"phase","to":"master""#;
    let play = r#""cmd":"deck.play","deck":2"#;
    send(&mut engine, &if sync_first { [sync, play] } else { [play, sync] });
    let events = run(&mut engine, RATE as usize * 3);
    let master = clock(&events);
    let view = deck(&events, 2);
    assert!(phase_off(&master, &view).abs() < 0.03, "clock {master:?} against deck 2 {view:?}");
    view
}

#[test]
fn a_deck_synced_to_the_clock_takes_its_tempo_whether_it_syncs_before_or_after_play() {
    for (name, sync_first) in [("sync-before-play", true), ("sync-after-play", false)] {
        let view = follower(name, sync_first);
        assert!((view.ratio - 1.28).abs() < 1e-6, "{name}: ratio {}", view.ratio);
        assert!((view.bpm.unwrap() - 128.0).abs() < 1e-3, "{name}: {:?} bpm", view.bpm);
        assert!(view.locked, "{name}: not locked");
    }
}

#[test]
fn a_follower_rephases_after_a_new_master_while_an_offline_render_runs_without_polls() {
    let mut engine = engine("render-follow");
    load(&mut engine, 1, Some((128.0, 0.0)));
    load(&mut engine, 2, Some((100.0, 0.0)));
    // Deck 3 plays the same tempo as deck 1 but 0.4 beat later.
    load(&mut engine, 3, Some((128.0, 0.4 * 60.0 / 128.0)));
    send(&mut engine, &[r#""cmd":"deck.play","deck":1"#, r#""cmd":"deck.play","deck":3"#]);
    run(&mut engine, RATE as usize / 2);
    send(&mut engine, &[r#""cmd":"deck.sync","deck":2,"mode":"phase","to":"master""#, r#""cmd":"deck.play","deck":2"#]);
    run(&mut engine, RATE as usize * 2);
    send(&mut engine, &[r#""cmd":"deck.pause","deck":1"#]);
    // As an export renders between script commands: one long render, then one poll.
    engine.render(RATE as usize * 4).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let events = engine.poll();
    let master = clock(&events);
    assert_eq!(master.master, Some(3));
    let view = deck(&events, 2);
    assert!(phase_off(&master, &view).abs() < 0.03, "clock {master:?} against deck 2 {view:?}");
    assert!(view.locked);
}

#[test]
fn censor_plays_backwards_and_returns_to_the_shadow() {
    let mut engine = engine("censor");
    load(&mut engine, 1, Some((120.0, 0.0)));
    send(&mut engine, &[r#""cmd":"deck.play","deck":1"#]);
    run(&mut engine, 44_032);
    send(&mut engine, &[r#""cmd":"deck.censor","deck":1,"on":true"#]);
    let held = deck(&run(&mut engine, 22_016), 1);
    assert!(held.position.abs_diff(44_032 - 22_016) < 300, "censor plays backwards: at {}", held.position);
    send(&mut engine, &[r#""cmd":"deck.censor","deck":1,"on":false"#]);
    let back = deck(&run(&mut engine, 11_008), 1);
    assert!(back.position.abs_diff(44_032 + 22_016 + 11_008) < 300, "censor returned to {}", back.position);
}

#[test]
fn a_far_bar_is_scheduled_at_once() {
    let mut engine = engine("far-bar");
    send(&mut engine, &[r#""cmd":"clock.source","source":"internal""#]);
    let started = Instant::now();
    for (seq, bar) in [(1, 100_000_000_000_000u64), (2, 100_000_000), (3, u64::MAX)] {
        engine.handle_text(&command(seq, &format!(r#""at":{{"clock":{{"bar":{bar}}}}},"cmd":"clock.set_tempo","bpm":100"#)));
    }
    assert!(errors(&engine.poll()).is_empty());
    // The callback looks at the waiting tempo changes every block.
    let events = run(&mut engine, 25_600);
    assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
    assert_eq!(clock(&events).bpm, 120.0, "nothing fired early");
}

#[test]
fn a_clock_following_a_deck_refuses_its_own_tempo_tap_and_nudge() {
    let mut engine = engine("following");
    load(&mut engine, 1, Some((120.0, 0.0)));
    send(&mut engine, &[r#""cmd":"clock.source","source":"deck","deck":1"#]);
    engine.handle_text(&command(1, r#""cmd":"clock.set_tempo","bpm":100"#));
    engine.handle_text(&command(2, r#""cmd":"clock.nudge","beats":0.5"#));
    engine.handle_text(&command(3, r#""cmd":"clock.tap""#));
    assert_eq!(errors(&engine.poll()), [(ErrorCode::InvalidValue, Some(1)), (ErrorCode::InvalidValue, Some(2)), (ErrorCode::InvalidValue, Some(3))]);
}
