//! The edit list end to end on the offline backend (docs/engine-protocol.md, Edit list): a generated track with one
//! tone per bar, played through edits, rendered and checked sample by sample.
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::protocol::{Event, EventBody};
use mint_studio_engine::{Engine, EngineConfig};
use std::f64::consts::TAU;
use std::path::{Path, PathBuf};

const HASH: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const RATE: u32 = 44_100;
/// 240 bpm in 4/4: a beat is a quarter second and a bar one second.
const BEAT: usize = RATE as usize / 4;
const BAR: usize = RATE as usize;
const BARS: usize = 16;
/// The grid has a beat at every quarter second up to the end of the last bar, and one more.
const GRID_BEATS: usize = BARS * 4 + 1;
const AMPLITUDE: f64 = 0.25;

/// The tone of bar `bar` (from 0). No bar holds a whole number of cycles, so a hard cut between bars would jump.
fn tone(bar: usize) -> f64 {
    310.7 + 53.3 * bar as f64
}

/// The source: one tone per bar (`tone`) in the voice stem, its phase running on across bars so that the track itself
/// has no discontinuity; the other stems are silent.
fn source_of(tone: fn(usize) -> f64) -> Vec<f32> {
    let frames = BARS * BAR + BAR / 2;
    let mut phase = 0.0f64;
    (0..frames)
        .map(|i| {
            let sample = AMPLITUDE * phase.sin();
            phase += TAU * tone((i / BAR).min(BARS - 1)) / RATE as f64;
            sample as f32
        })
        .collect()
}

fn source() -> Vec<f32> {
    source_of(tone)
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("edit-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn entry(cache: &Path) {
    entry_of(cache, source());
}

fn entry_of(cache: &Path, voice: Vec<f32>) {
    let dir = cache.join("stems").join(HASH).join("demo");
    std::fs::create_dir_all(&dir).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (stem, name) in names.iter().enumerate() {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut writer = hound::WavWriter::create(dir.join(name), spec).unwrap();
        for sample in &voice {
            let v = if stem == 0 { *sample } else { 0.0 };
            writer.write_sample(v).unwrap();
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
    }
    let seconds = voice.len() as f64 / RATE as f64;
    let meta = format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"demo","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":{seconds}}}"#, serde_json::to_string(&names).unwrap());
    std::fs::write(dir.join("meta.json"), meta).unwrap();
    std::fs::write(dir.join("done"), "").unwrap();
}

/// An engine whose deck 1 is through, not on a crossfader side: these tests compare the deck's own audio, and a side
/// would scale it by the constant-power curve's −3 dB at the centred crossfader.
fn engine(cache: &Path) -> Engine {
    let request = StreamRequest { buffer_frames: 256, sample_rate: RATE, ..StreamRequest::default() };
    let mut engine = Engine::open(EngineConfig { cache: cache.to_path_buf(), request }, Offline).unwrap();
    engine.handle_text(&command(0, r#""cmd":"mixer.deck.xfade","deck":1,"side":"center""#));
    engine.poll();
    engine
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

fn grid() -> String {
    let beats: Vec<f64> = (0..GRID_BEATS).map(|i| i as f64 * 0.25).collect();
    format!(r#""beat_grid":{{"beats":{beats:?},"bpm":240,"downbeat_index":0}}"#)
}

fn load(engine: &mut Engine, rest: &str) -> Vec<Event> {
    engine.handle_text(&command(1, &format!(r#""cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},{}{rest}"#, grid())));
    engine.poll()
}

/// Renders `frames` in callback-sized pieces, polling after each, and returns the left channel and the events.
fn play(engine: &mut Engine, frames: usize) -> (Vec<f32>, Vec<Event>) {
    let (mut left, mut events) = (Vec::with_capacity(frames), Vec::new());
    for _ in 0..frames.div_ceil(256) {
        left.extend(engine.render(256).unwrap().chunks_exact(2).map(|frame| frame[0]));
        events.extend(engine.poll());
    }
    (left, events)
}

/// FNV-1a over the bits of every sample.
fn fingerprint(samples: &[f32]) -> u64 {
    samples.iter().flat_map(|s| s.to_bits().to_le_bytes()).fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3))
}

/// A deck without an edit list renders the same bytes as before edit lists existed (ADR 0007): loops, a roll under
/// slip, reverse, a quantized beat jump, a hot cue and a tempo ramp, all on one deck, fingerprinted.
#[test]
fn a_deck_without_an_edit_list_renders_the_same_bytes() {
    let cache = scratch("same-bytes");
    // The fingerprint was taken before edit lists existed, on this track.
    entry_of(&cache, source_of(|bar| 300.0 + 50.0 * bar as f64));
    let mut engine = engine(&cache);
    load(&mut engine, r#","hot_cues":[{"index":1,"position":{"beat":20}}]"#);
    let steps = [
        r#""cmd":"deck.play","deck":1"#,
        r#""cmd":"deck.loop.set","deck":1,"beats":2"#,
        r#""cmd":"deck.loop.active","deck":1,"on":false"#,
        r#""cmd":"deck.slip","deck":1,"on":true"#,
        r#""cmd":"deck.loop.roll","deck":1,"beats":0.5,"on":true"#,
        r#""cmd":"deck.loop.roll","deck":1,"beats":0.5,"on":false"#,
        r#""cmd":"deck.reverse","deck":1,"on":true"#,
        r#""cmd":"deck.reverse","deck":1,"on":false"#,
        r#""cmd":"deck.seek","deck":1,"to":{"beat":4},"relative":true,"quantize":true"#,
        r#""cmd":"deck.hotcue.trigger","deck":1,"index":1,"action":"press""#,
        r#""cmd":"deck.tempo","deck":1,"ratio":1.08,"ramp":{"beats":4}"#,
        r#""cmd":"deck.keylock","deck":1,"on":false"#,
    ];
    let (mut heard, mut events) = (Vec::new(), Vec::new());
    for (seq, step) in steps.iter().enumerate() {
        engine.handle_text(&command(10 + seq as u64, step));
        let (left, more) = play(&mut engine, 12_800);
        heard.extend(left);
        events.extend(more);
    }
    heard.extend(play(&mut engine, 25_600).0);
    assert!(!events.iter().any(|e| matches!(e.body, EventBody::Error { .. })), "{events:?}");
    assert!(heard.iter().filter(|s| s.abs() > 0.1).count() > heard.len() / 2, "the deck was heard");
    // The pinned value is bit-exact, and sine and stretch maths differ in the last bit between platforms' maths
    // libraries, so the pin is checked on the platform it was taken on.
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        assert_eq!(fingerprint(&heard), 11_862_659_104_918_603_513);
    }
}

/// Bars 1–4, 9–12 and 1–4 again (from 1), as regions of source beats.
const EDIT: &str = r#"[{"source_beat":0,"beats":16},{"source_beat":32,"beats":16},{"source_beat":0,"beats":16}]"#;
const REGIONS: [(usize, usize); 3] = [(0, 16), (32, 16), (0, 16)];
/// Frames the play fade-in and the channel's level smoothing (which runs while a deck plays) take after the deck
/// starts; comparisons skip them.
const SETTLE: usize = 4096;
/// Frames of the crossfade at a join (docs/engine-protocol.md, Edit list).
const JOIN: usize = 32;

fn errors(events: &[Event]) -> Vec<(mint_studio_engine::protocol::ErrorCode, Option<u64>)> {
    events.iter().filter_map(|e| if let EventBody::Error { code, seq, .. } = &e.body { Some((*code, *seq)) } else { None }).collect()
}

fn ack_frame(events: &[Event], seq: u64) -> u64 {
    events.iter().find_map(|e| if let EventBody::Ack { seq: s, applied_frame, .. } = e.body { (s == seq).then_some(applied_frame) } else { None }).unwrap_or_else(|| panic!("no ack for {seq}: {events:?}"))
}

/// Plays the deck and returns the left channel from the frame it starts, with the events.
fn from_play(engine: &mut Engine, frames: usize) -> (Vec<f32>, Vec<Event>) {
    let start = engine.frame();
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    let (left, events) = play(engine, frames + 512);
    let skip = (ack_frame(&events, 2) - start) as usize;
    (left[skip..skip + frames].to_vec(), events)
}

/// What a deck plays of `regions` (source beat, beats) of `src`: the regions one after another, each join crossfaded
/// over 32 frames from the join on, the source after the previous region fading out under the next one.
fn expected(src: &[f32], regions: &[(usize, usize)]) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::new();
    let mut previous: Option<usize> = None;
    for &(beat, beats) in regions {
        let (from, to) = (beat * BEAT, (beat + beats) * BEAT);
        let at = out.len();
        out.extend(&src[from..to]);
        if let Some(end) = previous {
            for j in 0..JOIN {
                let weight = 1.0 - j as f32 / JOIN as f32;
                out[at + j] += (src[end + j] - out[at + j]) * weight;
            }
        }
        previous = Some(to);
    }
    out
}

/// How much of a tone a signal holds (Goertzel).
fn level(signal: &[f32], tone: f64) -> f64 {
    let w = TAU * tone / RATE as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, sample) in signal.iter().enumerate() {
        re += *sample as f64 * (w * i as f64).cos();
        im += *sample as f64 * (w * i as f64).sin();
    }
    2.0 * (re * re + im * im).sqrt() / signal.len() as f64
}

/// The bar of the source whose tone a stretch of signal holds.
fn bar_of(signal: &[f32]) -> usize {
    (0..BARS).max_by(|a, b| level(signal, tone(*a)).total_cmp(&level(signal, tone(*b)))).unwrap()
}

/// The bar heard in each whole bar of `signal`, away from the bar's edges.
fn bars_heard(signal: &[f32], bars: usize) -> Vec<usize> {
    (0..bars).map(|bar| bar_of(&signal[bar * BAR + BAR / 8..(bar + 1) * BAR - BAR / 8])).collect()
}

fn largest_step(signal: &[f32]) -> f32 {
    signal.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max)
}

/// The largest step a click-free join may make: the steepest tone's slope plus the crossfade's share of the largest
/// difference two tones can have.
fn step_bound() -> f32 {
    (AMPLITUDE * TAU * tone(BARS - 1) / RATE as f64 + 2.0 * AMPLITUDE / JOIN as f64) as f32
}

/// The newest `deck.state` of deck 1 after waiting out the state interval: source frame, source beat and edit state.
fn deck_state(engine: &mut Engine) -> (u64, f64, Option<mint_studio_engine::protocol::EditState>, bool, u64) {
    std::thread::sleep(std::time::Duration::from_millis(120));
    engine.render(256).unwrap();
    engine
        .poll()
        .into_iter()
        .filter_map(|e| if let EventBody::DeckState { position_frame, beat, edit, playing, epoch, .. } = e.body { Some((position_frame, beat.unwrap().get(), edit.expect("a 1.2 state"), playing, epoch)) } else { None })
        .last()
        .expect("a deck state")
}

#[test]
fn an_edit_list_plays_its_bars_in_order_with_sample_accurate_click_free_joins() {
    let cache = scratch("order");
    entry(&cache);
    let mut engine = engine(&cache);
    let events = load(&mut engine, &format!(r#","edit":{EDIT}"#));
    assert_eq!(errors(&events), []);
    let (left, events) = from_play(&mut engine, 13 * BAR);
    assert_eq!(errors(&events), []);
    assert_eq!(bars_heard(&left, 12), [0, 1, 2, 3, 8, 9, 10, 11, 0, 1, 2, 3]);
    // Sample-accurate: the deck plays what the regions and the crossfade rule say, frame for frame. A join one frame
    // early or late would be off by up to a tone's slope, about 0.03.
    let src = source();
    let want = expected(&src, &REGIONS);
    let (worst, at) = (SETTLE..12 * BAR).map(|i| ((left[i] - want[i]).abs(), i)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a });
    assert!(worst < 0.01, "the deck differs from the edit by {worst} at frame {at}");
    // Click-free: no step above the crossfade's bound, though a hard cut at either join would jump further.
    for (from, to) in [(4 * BAR, 8 * BAR), (12 * BAR, 0)] {
        assert!((src[from] - src[to]).abs() > 2.0 * step_bound(), "the test track would not click at {from}");
    }
    let step = largest_step(&left[..12 * BAR]);
    assert!(step <= step_bound() * 1.05, "a step of {step} is above the crossfade's {}", step_bound());
    // The end of the last region is the end of the track: the deck stops and is silent after the fade.
    assert!(left[12 * BAR + JOIN..].iter().all(|s| s.abs() < 1e-6), "the deck plays on past its timeline");
    let (position, _, edit, playing, _) = deck_state(&mut engine);
    assert!(!playing, "the deck stopped at the end of its timeline");
    assert!(position.abs_diff(16 * BEAT as u64) <= 256, "stopped at source frame {position}");
    let edit = edit.expect("the deck reports its edit list");
    assert_eq!((edit.region, edit.timeline_beats.get()), (2, 48));
    assert!((edit.timeline_beat.get() - 48.0).abs() < 0.05, "at timeline beat {}", edit.timeline_beat.get());
}

#[test]
fn timeline_beats_run_on_across_joins_and_seeks_address_the_timeline() {
    let cache = scratch("timeline");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, &format!(r#","edit":{EDIT}"#));
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    let mut seen = Vec::new();
    for _ in 0..40 {
        play(&mut engine, BEAT);
        let (_, beat, edit, _, _) = deck_state(&mut engine);
        let edit = edit.unwrap();
        seen.push((edit.region, edit.timeline_beat.get(), beat));
    }
    for pair in seen.windows(2) {
        let moved = pair[1].1 - pair[0].1;
        assert!((moved - 1.0).abs() < 0.1, "the timeline beat moved by {moved} between {:?} and {:?}", pair[0], pair[1]);
    }
    for (region, timeline_beat, beat) in &seen {
        let (start, at) = [(0.0, 0.0), (32.0, 16.0), (0.0, 32.0)][*region as usize];
        assert!((beat - (start + timeline_beat - at)).abs() < 1e-6, "region {region} at timeline beat {timeline_beat} reports source beat {beat}");
    }
    let regions: Vec<u64> = seen.iter().map(|s| s.0).collect();
    assert!(regions.windows(2).all(|pair| pair[1] == pair[0] || pair[1] == pair[0] + 1) && regions.contains(&1) && regions.contains(&2), "{regions:?}");
    engine.handle_text(&command(3, r#""cmd":"deck.pause","deck":1"#));
    play(&mut engine, 512);
    // A timeline seek names a timeline beat; an absolute seek a source beat, at its first occurrence.
    let cases = [
        (r#""to":{"beat":20},"timeline":true"#, 36.0, 1),
        (r#""to":{"beat":13}"#, 13.0, 0),
        (r#""to":{"beat":8},"relative":true"#, 37.0, 1),
        (r#""to":{"frame":385875},"timeline":true"#, 3.0, 2),
        (r#""to":{"beat":-4},"relative":true,"quantize":true"#, 47.0, 1),
    ];
    for (seq, (to, beat, region)) in cases.iter().enumerate() {
        engine.handle_text(&command(10 + seq as u64, &format!(r#""cmd":"deck.seek","deck":1,{to}"#)));
        let (_, at, edit, _, _) = deck_state(&mut engine);
        assert!((at - beat).abs() < 1e-6 && edit.unwrap().region == *region, "{to} landed on source beat {at} in region {}, wanted {beat} in {region}", edit.unwrap().region);
    }
    engine.handle_text(&command(20, r#""cmd":"deck.seek","deck":1,"to":{"beat":20}"#));
    assert_eq!(errors(&engine.poll()), [(mint_studio_engine::protocol::ErrorCode::InvalidValue, Some(20))], "source beat 20 is in no region");
    // Played from timeline beat 20, the deck plays bar 9 (from 0) of the source.
    engine.handle_text(&command(21, r#""cmd":"deck.seek","deck":1,"to":{"beat":20},"timeline":true"#));
    let (left, _) = from_play(&mut engine, BAR / 2);
    assert_eq!(bar_of(&left[BAR / 8..]), 9);
}

#[test]
fn at_a_beat_fires_at_its_next_timeline_occurrence() {
    let cache = scratch("at");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, &format!(r#","edit":{EDIT}"#));
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    let started = ack_frame(&play(&mut engine, 6 * BAR).1, 2);
    // Source beat 2 played at timeline beat 2 already; next it plays at timeline beat 34. Source beat 20 never plays.
    engine.handle_text(&command(3, r#""cmd":"deck.stem.kill","deck":1,"stem":"voice","on":true,"at":{"deck":1,"beat":2}"#));
    engine.handle_text(&command(4, r#""cmd":"deck.stem.kill","deck":1,"stem":"drums","on":true,"at":{"deck":1,"timeline_beat":40}"#));
    engine.handle_text(&command(5, r#""cmd":"deck.stem.kill","deck":1,"stem":"bass","on":true,"at":{"deck":1,"beat":20}"#));
    let events = play(&mut engine, 5 * BAR).1;
    assert_eq!(errors(&events), [(mint_studio_engine::protocol::ErrorCode::InvalidValue, Some(5))]);
    for (seq, timeline_beat) in [(3, 34), (4, 40)] {
        let fired = ack_frame(&events, seq) - started;
        assert!(fired.abs_diff((timeline_beat * BEAT) as u64) <= 256, "seq {seq} fired {fired} frames after play, wanted timeline beat {timeline_beat}");
    }
}

use mint_studio_engine::protocol::ErrorCode::InvalidValue;

#[test]
fn a_loop_wraps_inside_its_region_and_one_that_spans_a_join_is_refused() {
    let cache = scratch("loop");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, &format!(r#","edit":{EDIT}"#));
    engine.handle_text(&command(2, r#""cmd":"deck.play","deck":1"#));
    play(&mut engine, 2 * BAR);
    // Bars 3 and 4 of the source run into the join: the loop ends where region 0 does, and wraps there instead.
    engine.handle_text(&command(3, r#""cmd":"deck.loop.set","deck":1,"beats":8,"start":{"beat":8}"#));
    // A loop over bars 4 and 5 of the source would cross the join, as would moving or doubling the one that is set.
    engine.handle_text(&command(4, r#""cmd":"deck.loop.set","deck":1,"beats":8,"start":{"beat":12},"enable":false"#));
    engine.handle_text(&command(5, r#""cmd":"deck.loop.move","deck":1,"beats":4"#));
    engine.handle_text(&command(6, r#""cmd":"deck.loop.resize","deck":1,"factor":2"#));
    let (left, events) = play(&mut engine, 6 * BAR);
    assert_eq!(errors(&events), [(InvalidValue, Some(4)), (InvalidValue, Some(5)), (InvalidValue, Some(6))]);
    let heard = bars_heard(&left[left.len() - 4 * BAR..], 4);
    assert!(heard.iter().all(|bar| *bar == 2 || *bar == 3), "the loop over bars 3 and 4 holds the playhead: {heard:?}");
    let step = largest_step(&left);
    assert!(step <= step_bound() * 1.05, "a wrap at the join clicks: {step}");
    // Released, the playhead runs into the join and on to bar 9.
    engine.handle_text(&command(7, r#""cmd":"deck.loop.active","deck":1,"on":false"#));
    let (left, _) = play(&mut engine, 3 * BAR);
    let bars: Vec<usize> = left.chunks(BAR / 4).map(bar_of).collect();
    assert!(bars.contains(&8) && !bars.contains(&4), "after the loop the deck joins region 1: {bars:?}");
    // In region 2 the same source bars are in the playhead's region again, so the loop may be set there.
    engine.handle_text(&command(8, r#""cmd":"deck.seek","deck":1,"to":{"beat":36},"timeline":true"#));
    engine.handle_text(&command(9, r#""cmd":"deck.loop.set","deck":1,"beats":4,"start":{"beat":4}"#));
    let (left, events) = play(&mut engine, 3 * BAR);
    assert_eq!(errors(&events), []);
    assert_eq!(bars_heard(&left[BAR..], 2), [1, 1]);
}

#[test]
fn hot_cues_and_the_cue_land_on_the_first_occurrence_of_their_source_frame() {
    let cache = scratch("cues");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, &format!(r#","edit":{EDIT},"hot_cues":[{{"index":1,"position":{{"beat":36}}}},{{"index":2,"position":{{"beat":20}}}}],"cue_point":{{"beat":24}}"#));
    engine.handle_text(&command(2, r#""cmd":"deck.hotcue.trigger","deck":1,"index":1,"action":"press""#));
    let (_, beat, edit, playing, _) = deck_state(&mut engine);
    assert!(playing && (beat - 36.0).abs() < 0.1 && edit.unwrap().region == 1, "the hot cue plays from source beat 36 in region 1: {beat}");
    engine.handle_text(&command(3, r#""cmd":"deck.hotcue.trigger","deck":1,"index":2,"action":"press""#));
    engine.handle_text(&command(4, r#""cmd":"deck.cue","deck":1,"action":"press""#));
    assert_eq!(errors(&engine.poll()), [(InvalidValue, Some(3)), (InvalidValue, Some(4))], "source beats 20 and 24 are in no region");
    // A cue point is stored in source time wherever it lies; a press lands on the first occurrence.
    engine.handle_text(&command(5, r#""cmd":"deck.cue.set","deck":1,"position":{"beat":20}"#));
    assert_eq!(errors(&engine.poll()), [], "a source position in no region is stored");
    engine.handle_text(&command(6, r#""cmd":"deck.cue.set","deck":1,"position":{"beat":36}"#));
    engine.handle_text(&command(7, r#""cmd":"deck.cue","deck":1,"action":"press""#));
    let (_, beat, edit, playing, _) = deck_state(&mut engine);
    assert!(!playing && (beat - 36.0).abs() < 0.1 && edit.unwrap().region == 1, "the cue stops the deck at source beat 36 in region 1: {beat}");
}

#[test]
fn reverse_plays_back_through_a_join_and_pauses_at_the_timelines_start() {
    let cache = scratch("reverse");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, &format!(r#","edit":{EDIT},"start":{{"beat":36}}"#));
    let (_, events) = from_play(&mut engine, BAR / 2);
    assert_eq!(errors(&events), []);
    engine.handle_text(&command(3, r#""cmd":"deck.reverse","deck":1,"on":true"#));
    let (left, _) = play(&mut engine, 6 * BAR);
    let bars: Vec<usize> = left[..5 * BAR].chunks(BAR / 4).map(bar_of).collect();
    let back: Vec<usize> = bars.iter().copied().fold(Vec::new(), |mut seen, bar| {
        if seen.last() != Some(&bar) {
            seen.push(bar);
        }
        seen
    });
    assert_eq!(back, [9, 8, 3, 2, 1, 0], "backwards from bar 10 through the join into bar 4");
    assert!(largest_step(&left) <= step_bound() * 1.05, "the join clicks backwards");
    let (position, _, edit, playing, _) = deck_state(&mut engine);
    assert!(!playing && position < 256 && edit.unwrap().region == 0, "paused at the timeline's start, at {position}");
}

#[test]
fn setting_and_removing_an_edit_list_while_playing_keeps_the_source_frame_or_starts_the_timeline() {
    let cache = scratch("live");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, "");
    let (_, events) = from_play(&mut engine, 9 * BAR + BAR / 2);
    assert_eq!(errors(&events), []);
    let (_, _, edit, _, epoch) = deck_state(&mut engine);
    assert_eq!(edit, None);
    // At source bar 9 (from 0), which region 1 holds: the playhead stays and the deck goes on into bar 12, then 1.
    engine.handle_text(&command(3, &format!(r#""cmd":"deck.edit.set","deck":1,"regions":{EDIT}"#)));
    let (left, events) = play(&mut engine, 3 * BAR);
    assert_eq!(errors(&events), []);
    let bars: Vec<usize> = left.chunks(BAR / 4).map(bar_of).collect();
    assert!(bars[0] == 9 && bars.contains(&11) && bars.contains(&0) && !bars.contains(&12), "{bars:?}");
    let (_, _, edit, _, after) = deck_state(&mut engine);
    assert!(edit.is_some() && after > epoch, "the edit list starts a new epoch");
    // Removed while playing in region 2 (source bar 1), the deck keeps its source frame and plays the track on.
    engine.handle_text(&command(4, r#""cmd":"deck.edit.set","deck":1,"regions":null"#));
    let (left, _) = play(&mut engine, 4 * BAR);
    let bars: Vec<usize> = left.chunks(BAR / 4).map(bar_of).collect();
    assert!(bars[0] <= 1 && bars.contains(&3) && bars.contains(&4), "without the list the track runs on past bar 4: {bars:?}");
    assert!(largest_step(&left) <= step_bound() * 1.05, "removing the list clicks");
    let (_, _, edit, playing, _) = deck_state(&mut engine);
    assert!(edit.is_none() && playing);
    // At source bar 5 no region of the new list plays: the deck goes to the timeline's start.
    engine.handle_text(&command(5, r#""cmd":"deck.edit.set","deck":1,"regions":[{"source_beat":32,"beats":8}]"#));
    let (_, beat, edit, _, _) = deck_state(&mut engine);
    assert!((32.0..33.0).contains(&beat) && edit.unwrap().timeline_beats.get() == 8, "at source beat {beat}");
}

#[test]
fn edit_lists_are_checked_against_the_grid_and_hold_the_grid_but_for_shifts() {
    let cache = scratch("checks");
    entry(&cache);
    let mut engine = engine(&cache);
    let bad = [
        r#"[{"source_beat":2,"beats":4}]"#,
        r#"[{"source_beat":0,"beats":6}]"#,
        r#"[{"source_beat":60,"beats":8}]"#,
    ];
    for regions in bad {
        let events = load(&mut engine, &format!(r#","edit":{regions}"#));
        assert_eq!(errors(&events), [(InvalidValue, Some(1))], "{regions}");
    }
    let gridless = format!(r#"{{"v":1,"seq":2,"client":"test","cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"edit":{EDIT}}}"#);
    engine.handle_text(&gridless);
    assert_eq!(errors(&engine.poll()), [(InvalidValue, Some(2))]);
    load(&mut engine, &format!(r#","edit":{EDIT}"#));
    for (seq, regions) in bad.iter().enumerate() {
        engine.handle_text(&command(10 + seq as u64, &format!(r#""cmd":"deck.edit.set","deck":1,"regions":{regions}"#)));
    }
    engine.handle_text(&command(13, &format!(r#""cmd":"deck.edit.set","deck":1,"regions":{EDIT},"at":{{"frame":1}}"#)));
    engine.handle_text(&command(14, r#""cmd":"deck.beatgrid.set_bpm","deck":1,"bpm":120"#));
    engine.handle_text(&command(15, r#""cmd":"deck.beatgrid.scale","deck":1,"factor":2"#));
    engine.handle_text(&command(16, r#""cmd":"deck.beatgrid.shift","deck":1,"ms":10"#));
    let unsupported = mint_studio_engine::protocol::ErrorCode::UnsupportedCommand;
    assert_eq!(errors(&engine.poll()), [(InvalidValue, Some(10)), (InvalidValue, Some(11)), (InvalidValue, Some(12)), (unsupported, Some(13)), (InvalidValue, Some(14)), (InvalidValue, Some(15))]);
    // After the shift the regions name the same bars, 10 ms later in the source.
    engine.handle_text(&command(17, r#""cmd":"deck.seek","deck":1,"to":{"beat":16},"timeline":true"#));
    let (position, beat, edit, _, _) = deck_state(&mut engine);
    assert_eq!((position, edit.unwrap().region), (32 * BEAT as u64 + 441, 1));
    assert!((beat - 32.0).abs() < 1e-6);
}

fn wait_for(engine: &mut Engine, what: impl Fn(&EventBody) -> bool) -> EventBody {
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_secs(20) {
        engine.render(256).unwrap();
        if let Some(event) = engine.poll().into_iter().find(|e| what(&e.body)) {
            return event.body;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("the event did not come");
}

fn read_left(path: &Path) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).unwrap();
    assert_eq!(reader.spec().sample_rate, RATE);
    reader.samples::<f32>().map(Result::unwrap).step_by(2).collect()
}

#[test]
fn an_export_renders_the_edited_track_as_the_deck_plays_it() {
    let cache = scratch("export");
    entry(&cache);
    let load = format!(r#"{{"v":1,"seq":0,"client":"test","cmd":"deck.load","deck":1,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},{},"edit":{EDIT},"prepare":true}}"#, grid());
    let start = r#"{"v":1,"seq":1,"client":"test","cmd":"deck.play","at":{"frame":0},"deck":1}"#;
    // duration_frames = round(rate × the regions' seconds) (docs/engine-protocol.md, Edit list).
    let frames = (RATE as f64 * REGIONS.iter().map(|(_, beats)| *beats as f64 * 0.25).sum::<f64>()).round() as usize;
    assert_eq!(frames, 12 * BAR);
    let mut live = engine(&cache);
    live.handle_text(&load);
    live.handle_text(&start.replace(r#""at":{"frame":0},"#, ""));
    let heard: Vec<f32> = live.render(frames).unwrap().chunks_exact(2).map(|frame| frame[0]).collect();
    let out = scratch("export-out").join("edit.wav");
    let mut engine = engine(&cache);
    engine.handle_text(&command(9, &format!(r#""cmd":"export.start","export_id":"x","path":{},"format":"wav","sample_rate":44100,"bit_depth":32,"duration_frames":{frames},"script":[{load},{start}]"#, serde_json::to_string(&out.to_string_lossy()).unwrap())));
    let done = wait_for(&mut engine, |e| matches!(e, EventBody::ExportDone { .. } | EventBody::Error { .. }));
    assert!(matches!(done, EventBody::ExportDone { .. }), "{done:?}");
    let exported = read_left(&out);
    assert_eq!(exported.len(), frames);
    assert!(exported.iter().zip(&heard).all(|(a, b)| (a - b).abs() < 1e-4), "the export differs from the deck");
    assert_eq!(bars_heard(&exported, 12), [0, 1, 2, 3, 8, 9, 10, 11, 0, 1, 2, 3]);
}

#[test]
fn a_capture_copies_the_last_bars_of_the_timeline_across_a_join() {
    let cache = scratch("capture");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, &format!(r#","edit":{EDIT}"#));
    from_play(&mut engine, 6 * BAR + BAR / 2);
    let path = cache.join("take.wav");
    engine.handle_text(&command(3, &format!(r#""cmd":"clip.capture","deck":1,"bars":4,"row":1,"column":1,"path":{:?}"#, path.to_str().unwrap())));
    let captured = wait_for(&mut engine, |e| matches!(e, EventBody::ClipCaptured { .. } | EventBody::Error { .. }));
    let EventBody::ClipCaptured { source_regions, frames, clip, .. } = captured else { panic!("{captured:?}") };
    // Timeline bars 3 to 6 (from 1) are source bars 3, 4, 9 and 10.
    let spans: Vec<(u64, u64)> = source_regions.iter().map(|span| (span.source_beat, span.beats.get())).collect();
    assert_eq!(spans, [(8, 8), (32, 8)]);
    assert_eq!((frames.get(), clip.beats.get()), (16 * BEAT as u64, 16.0));
    let take = read_left(&path);
    assert_eq!(bars_heard(&take, 4), [2, 3, 8, 9]);
    // The join is crossfaded as the deck plays it.
    let want = expected(&source(), &[(8, 8), (32, 8)]);
    assert!(take.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6), "the capture differs from the timeline");
}

fn clock_epoch(engine: &mut Engine) -> u64 {
    std::thread::sleep(std::time::Duration::from_millis(120));
    engine.render(256).unwrap();
    engine.poll().into_iter().filter_map(|e| if let EventBody::ClockState { epoch, .. } = e.body { Some(epoch) } else { None }).last().expect("a clock state")
}

#[test]
fn the_clock_and_a_synced_deck_ride_through_a_join() {
    let cache = scratch("clock");
    entry(&cache);
    let mut engine = engine(&cache);
    load(&mut engine, &format!(r#","edit":{EDIT}"#));
    engine.handle_text(&command(2, &format!(r#""cmd":"deck.load","deck":2,"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},{}"#, grid())));
    engine.handle_text(&command(3, r#""cmd":"deck.play","deck":1"#));
    play(&mut engine, BAR);
    engine.handle_text(&command(4, r#""cmd":"deck.sync","deck":2,"mode":"phase","to":"master""#));
    engine.handle_text(&command(5, r#""cmd":"deck.play","deck":2"#));
    play(&mut engine, 2 * BAR);
    let before = clock_epoch(&mut engine);
    // Deck 1 joins source bar 9 at 4 s; its phase goes on, so the clock does not jump and deck 2 stays locked.
    play(&mut engine, 2 * BAR);
    assert_eq!(clock_epoch(&mut engine), before, "the clock jumped at the join");
    std::thread::sleep(std::time::Duration::from_millis(120));
    engine.render(256).unwrap();
    let events = engine.poll();
    assert_eq!(errors(&events), []);
    let locked = events.iter().filter_map(|e| if let EventBody::DeckState { deck, sync_locked, edit, .. } = &e.body { (deck.get() == 2).then_some((*sync_locked, edit.clone())) } else { None }).last().expect("deck 2's state");
    assert_eq!(locked, (true, Some(None)), "deck 2 follows the clock through deck 1's join");
}
