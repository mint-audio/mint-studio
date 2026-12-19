//! The audio callback never allocates or frees (docs/engine-protocol.md, Real-time rules): a counting allocator watches
//! every call of the render function while a deck plays through deck and master effects, the clock follows it and
//! then runs on its own, pads are loaded, launched, re-stretched to a new tempo, switched and stopped, and a slot is
//! released to ring out, while the deck plays through the joins of an edit list that is set, cleared and set again. A
//! second test measures what one callback costs under a full load, with every deck playing an edit list.
use mint_studio_engine::backend::{BackendError, Device, OutputBackend, Pace, Render, RenderFactory, Stream, StreamInfo, StreamRequest};
use mint_studio_engine::protocol::{EventBody, Host, OutputMode, PadState};
use mint_studio_engine::{Engine, EngineConfig};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const HASH: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

struct Counting;

thread_local! {
    static WATCHED: Cell<bool> = const { Cell::new(false) };
}

static CALLS: AtomicUsize = AtomicUsize::new(0);

fn note() {
    if WATCHED.try_with(Cell::get).unwrap_or(false) {
        CALLS.fetch_add(1, Relaxed);
    }
}

// SAFETY: every call is passed on to the system allocator unchanged; counting touches no allocation.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// A real-time device whose callback the test calls itself, so that it can watch it.
#[derive(Clone, Default)]
struct ByHand(Arc<Mutex<Option<Render>>>);

struct HandStream(StreamInfo);

impl Stream for HandStream {
    fn info(&self) -> &StreamInfo {
        &self.0
    }
}

impl OutputBackend for ByHand {
    fn open(&self, request: &StreamRequest, _device: Option<&str>, render: RenderFactory) -> Result<Box<dyn Stream>, BackendError> {
        *self.0.lock().unwrap() = Some(render(RATE, Pace::Device)?);
        Ok(Box::new(HandStream(StreamInfo {
            host: Some(Host::Alsa),
            mode: OutputMode::Shared,
            realtime: true,
            device_id: "hand".into(),
            name: "Callback driven by the test".into(),
            sample_rate: RATE,
            requested_frames: request.buffer_frames,
            granted_frames: 256,
            reported_latency_ms: 5.3,
            fallback_from: None,
            realtime_priority: false,
        })))
    }

    fn devices(&self) -> Vec<Device> {
        Vec::new()
    }

    fn host(&self) -> Option<Host> {
        Some(Host::Alsa)
    }
}

fn wav(path: &Path, frames: usize, sample: impl Fn(usize) -> f32) {
    let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..frames {
        writer.write_sample(sample(i)).unwrap();
        writer.write_sample(sample(i)).unwrap();
    }
    writer.finalize().unwrap();
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

struct Rig {
    engine: Engine,
    device: ByHand,
    block: Vec<f32>,
    loudest: f32,
    events: Vec<EventBody>,
}

impl Rig {
    /// One device callback under the allocator's eye, then a poll outside it.
    fn callback(&mut self) {
        let mut render = self.device.0.lock().unwrap();
        let render = render.as_mut().unwrap();
        WATCHED.with(|w| w.set(true));
        render(&mut self.block);
        WATCHED.with(|w| w.set(false));
        self.loudest = self.block.iter().fold(self.loudest, |m, s| m.max(s.abs()));
    }

    fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds * RATE as f64 / 256.0) as usize {
            self.callback();
            self.events.extend(self.engine.poll().into_iter().map(|e| e.body));
            std::thread::sleep(Duration::from_micros(300));
        }
    }

    fn until(&mut self, wanted: impl Fn(&EventBody) -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            self.run(0.01);
            if self.events.iter().any(&wanted) {
                return;
            }
        }
        panic!("the event did not come");
    }
}

/// Writes a twelve-second stems cache entry and two clips, and opens an engine on a device driven by hand.
fn rig(name: &str) -> (Rig, std::path::PathBuf) {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::remove_dir_all(&dir).ok();
    let stems = dir.join("stems").join(HASH).join("demo");
    std::fs::create_dir_all(&stems).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (n, name) in names.iter().enumerate() {
        wav(&stems.join(name), RATE as usize * 12, |i| 0.1 * (TAU * 110.0 * (n + 1) as f32 * i as f32 / RATE as f32).sin());
    }
    std::fs::write(stems.join("meta.json"), format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"demo","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{RATE},"duration_seconds":12.0}}"#, serde_json::to_string(&names).unwrap())).unwrap();
    std::fs::write(stems.join("done"), "").unwrap();
    for (name, value) in [("a.wav", 0.3), ("b.wav", -0.2)] {
        wav(&dir.join(name), RATE as usize * 2, |i| if i % 24_000 < 400 { value } else { value / 4.0 });
    }
    let device = ByHand::default();
    let request = StreamRequest { sample_rate: RATE, ..StreamRequest::default() };
    let engine = Engine::open(EngineConfig { cache: dir.clone(), request }, device.clone()).unwrap();
    (Rig { engine, device, block: vec![0.0; 512], loudest: 0.0, events: Vec::new() }, dir)
}

/// One-bar regions out of order, so that a join comes every two seconds.
const EDIT: &str = r#"[{"source_beat":0,"beats":4},{"source_beat":12,"beats":4},{"source_beat":4,"beats":4},{"source_beat":16,"beats":4},{"source_beat":8,"beats":4}]"#;

fn load_deck(rig: &mut Rig, deck: u8) {
    let beats: Vec<f64> = (0..24).map(|i| i as f64 * 0.5).collect();
    rig.engine.handle_text(&command(deck as u64, &format!(r#""cmd":"deck.load","deck":{deck},"track":{{"plugin_id":"p","track_id":"t"}},"stems":{{"track_hash":"{HASH}","model_id":"demo"}},"beat_grid":{{"beats":{beats:?},"bpm":120,"downbeat_index":0}},"edit":{EDIT},"prepare":true"#)));
}

#[test]
fn the_callback_neither_allocates_nor_frees() {
    let (mut rig, dir) = rig("realtime");
    load_deck(&mut rig, 1);
    for (seq, column, file) in [(2, 1, "a.wav"), (3, 2, "b.wav")] {
        rig.engine.handle_text(&command(seq, &format!(r#""cmd":"clip.load","row":1,"column":{column},"clip":{{"path":{:?},"bpm":120,"beats":4}}"#, dir.join(file).to_str().unwrap())));
    }
    rig.until(|e| matches!(e, EventBody::DeckReady { .. }));
    rig.until(|e| matches!(e, EventBody::ClipState { seq: Some(3), state: PadState::Loaded, .. }));
    // Effect units are made on the control side, so loading them happens outside the watched callback.
    let units = ["echo", "delay", "phaser", "gate"].iter().enumerate().map(|(slot, unit)| format!(r#""cmd":"deck.fx.unit","deck":1,"slot":{},"unit":"{unit}""#, slot + 1));
    let master = ["reverb", "filter-sweep"].iter().enumerate().map(|(slot, unit)| format!(r#""cmd":"fx.master.unit","slot":{},"unit":"{unit}""#, slot + 1));
    for (seq, step) in units.chain(master).enumerate() {
        rig.engine.handle_text(&command(40 + seq as u64, &step));
    }
    let edit = format!(r#""cmd":"deck.edit.set","deck":1,"regions":{EDIT}"#);
    let script = [
        r#""cmd":"deck.play","deck":1"#,
        r#""cmd":"deck.edit.set","deck":1,"regions":null"#,
        edit.as_str(),
        r#""cmd":"deck.fx.mix","deck":1,"slot":1,"mix":0.6"#,
        r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":true"#,
        r#""cmd":"deck.fx.on","deck":1,"slot":3,"on":true"#,
        r#""cmd":"fx.master.on","slot":2,"on":true"#,
        r#""cmd":"fx.master.mix","slot":2,"mix":0.8"#,
        r#""cmd":"clip.launch","row":1,"column":1,"quantize":"beat""#,
        r#""cmd":"row.filter","row":1,"value":-0.4"#,
        r#""cmd":"clock.source","source":"internal""#,
        r#""cmd":"deck.sync","deck":1,"mode":"phase","to":"master""#,
        r#""cmd":"clock.set_tempo","bpm":128,"ramp":{"beats":4}"#,
        r#""cmd":"deck.fx.param","deck":1,"slot":3,"param":2,"value":0.1"#,
        r#""cmd":"clip.launch","row":1,"column":2"#,
        r#""cmd":"clock.nudge","beats":0.5"#,
        r#""cmd":"deck.fx.on","deck":1,"slot":3,"on":false"#,
        r#""at":{"clock":{"bar":12}},"cmd":"clip.stop","all":true"#,
        r#""cmd":"clip.launch","row":1,"column":2,"quantize":"off""#,
        r#""cmd":"clip.stop","row":1,"quantize":"off""#,
        r#""cmd":"deck.fx.release","deck":1,"slot":1"#,
        r#""cmd":"fx.master.on","slot":1,"on":true"#,
        r#""cmd":"deck.play","deck":1"#,
        r#""cmd":"deck.fx.unit","deck":1,"slot":2,"unit":null"#,
    ];
    for (seq, step) in script.iter().enumerate() {
        rig.engine.handle_text(&command(10 + seq as u64, step));
        rig.run(0.6);
    }
    rig.run(1.0);
    let errors: Vec<_> = rig.events.iter().filter(|e| matches!(e, EventBody::Error { .. })).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(rig.events.iter().any(|e| matches!(e, EventBody::ClipState { column, state: PadState::Playing, .. } if column.get() == 2)));
    assert!(rig.loudest > 0.1, "the deck and the pads were heard");
    assert_eq!(CALLS.load(Relaxed), 0, "the callback allocated or freed");
}

/// The cost of one 256-frame callback on this machine with four decks playing edit lists, all eight rows playing and
/// four effect units on. It prints the numbers (run with `--nocapture`) and holds the mean well inside the buffer's 5.3 ms.
#[test]
fn callback_cost_with_four_decks_eight_rows_and_four_effects() {
    let (mut rig, dir) = rig("callback-cost");
    for deck in 1..=4 {
        load_deck(&mut rig, deck);
    }
    for row in 1..=8u64 {
        rig.engine.handle_text(&command(10 + row, &format!(r#""cmd":"clip.load","row":{row},"column":1,"clip":{{"path":{:?},"bpm":120,"beats":4}}"#, dir.join("a.wav").to_str().unwrap())));
    }
    rig.until(|e| matches!(e, EventBody::ClipState { seq: Some(18), state: PadState::Loaded, .. }));
    for ready in 1..=4 {
        rig.until(|e| matches!(e, EventBody::DeckReady { deck, .. } if deck.get() == ready));
    }
    let setup = (1..=4)
        .flat_map(|deck| {
            let unit = ["echo", "reverb", "phaser", "filter-sweep"][deck - 1];
            [format!(r#""cmd":"deck.fx.unit","deck":{deck},"slot":1,"unit":"{unit}""#), format!(r#""cmd":"deck.fx.mix","deck":{deck},"slot":1,"mix":0.5"#), format!(r#""cmd":"deck.fx.on","deck":{deck},"slot":1,"on":true"#), format!(r#""cmd":"deck.play","deck":{deck}"#)]
        })
        .chain((1..=8).map(|row| format!(r#""cmd":"clip.launch","row":{row},"column":1,"quantize":"off""#)));
    for (seq, step) in setup.enumerate() {
        rig.engine.handle_text(&command(100 + seq as u64, &step));
    }
    let period = Duration::from_secs_f64(256.0 / RATE as f64);
    // Paced like a sound card: asking for audio faster than real time starves the decks on a slow machine.
    for _ in 0..(RATE / 512) {
        rig.callback();
        rig.events.extend(rig.engine.poll().into_iter().map(|e| e.body));
        std::thread::sleep(period);
    }
    let mut costs = Vec::new();
    for _ in 0..(3 * RATE / 256) {
        let started = Instant::now();
        {
            let mut render = rig.device.0.lock().unwrap();
            (render.as_mut().unwrap())(&mut rig.block);
        }
        costs.push(started.elapsed());
        rig.events.extend(rig.engine.poll().into_iter().map(|e| e.body));
        std::thread::sleep(period.saturating_sub(started.elapsed()));
    }
    let errors: Vec<_> = rig.events.iter().filter(|e| matches!(e, EventBody::Error { .. })).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let playing: std::collections::BTreeSet<u8> = rig.events.iter().filter_map(|e| if let EventBody::ClipState { row, state: PadState::Playing, .. } = e { Some(row.get()) } else { None }).collect();
    assert_eq!(playing.len(), 8, "all eight rows play");
    assert_eq!(rig.engine.stats().starved, 0, "every deck had its audio ready, so the callback mixed all four");
    costs.sort();
    let micros = |d: Duration| d.as_secs_f64() * 1e6;
    let mean = costs.iter().map(|d| micros(*d)).sum::<f64>() / costs.len() as f64;
    let (median, p99, worst) = (micros(costs[costs.len() / 2]), micros(costs[costs.len() * 99 / 100]), micros(costs[costs.len() - 1]));
    println!("callback cost per 256-frame buffer, 4 decks with edit lists + 8 rows + 4 fx, {} buffers: mean {mean:.1} us, median {median:.1} us, p99 {p99:.1} us, worst {worst:.1} us", costs.len());
    assert!(mean < micros(period) / 4.0, "the callback takes {mean:.1} us of a {:.0} us buffer", micros(period));
}
