use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_hardware::catalog::Catalog;
use mint_studio_hardware::mux::{Multiplexer, Wants};
use mint_studio_hardware::state::{GridSize, MappingState};
use mint_studio_hardware::{CommandFire, ControlSink, ControlValue, Dispatcher, Mapping, OutputEngine, StateChange, StateSource};
use serde_json::json;

const GRID_8X8: Option<GridSize> = Some(GridSize { rows: 8, columns: 8 });

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A shipped mapping by name, or a fixture by its path from the repository root.
fn load(name: &str) -> Arc<Mapping> {
    let catalog = Catalog::from_json(&fs::read_to_string(root().join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap()).unwrap();
    let file = if name.ends_with(".json") { root().join(name) } else { root().join(format!("mappings/{name}.json")) };
    Arc::new(Mapping::load(&fs::read_to_string(file).unwrap(), &catalog).unwrap())
}

#[derive(Default)]
struct Recorder(Vec<(String, ControlValue)>);

impl ControlSink for Recorder {
    fn control_set(&mut self, path: &str, value: ControlValue) {
        self.0.push((path.to_string(), value));
    }
}

fn num(v: &ControlValue) -> f64 {
    v.as_number().unwrap_or_else(|| panic!("{v:?} is not a number"))
}

struct Rig {
    d: Dispatcher,
    sink: Recorder,
    t: Instant,
}

impl Rig {
    fn new(mapping: &str) -> Self {
        Self::with_grid(mapping, None)
    }
    fn with_grid(mapping: &str, grid: Option<GridSize>) -> Self {
        Self { d: Dispatcher::new(load(mapping), grid), sink: Recorder::default(), t: Instant::now() }
    }
    fn send(&mut self, bytes: &[u8]) {
        self.d.handle(self.t, bytes, &mut self.sink);
    }
    fn tap(&mut self, ch: u8, note: u8) {
        self.send(&[0x90 | ch, note, 0x7F]);
        self.send(&[0x80 | ch, note, 0x00]);
    }
    fn advance(&mut self, ms: u64) {
        self.t += Duration::from_millis(ms);
        self.d.tick(self.t, &mut self.sink);
    }
    fn take(&mut self) -> Vec<(String, ControlValue)> {
        std::mem::take(&mut self.sink.0)
    }
    fn fired(&mut self) -> Vec<(String, serde_json::Value)> {
        self.d.take_fired().into_iter().map(|f: CommandFire| (f.command, f.params)).collect()
    }
}

/// Feedback for one mapping instance, driven like the runtime drives it.
struct Lights {
    e: OutputEngine,
    t: Instant,
    out: Vec<Vec<u8>>,
}

impl Lights {
    fn new(mapping: &str, rig: &Rig) -> Self {
        let mut lights = Self { e: OutputEngine::new(load(mapping), rig.d.instance()), t: rig.t, out: Vec::new() };
        lights.e.refresh(lights.t, rig.d.instance(), &mut lights.out);
        lights
    }
    fn state(&mut self, rig: &Rig, changes: &[(&str, ControlValue)], ms: u64) {
        self.t += Duration::from_millis(ms);
        let changes: Vec<(String, ControlValue)> = changes.iter().map(|(p, v)| (p.to_string(), v.clone())).collect();
        self.e.apply(self.t, &changes, false, rig.d.instance(), &mut self.out);
    }
    fn refresh(&mut self, rig: &Rig, ms: u64) {
        self.t += Duration::from_millis(ms);
        self.e.refresh(self.t, rig.d.instance(), &mut self.out);
    }
    fn take(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.out)
    }
}

fn text(v: &str) -> ControlValue {
    ControlValue::Text(v.into())
}

#[test]
fn momentary_button_writes_press_and_release() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0x90, 0x01, 0x7F]);
    r.send(&[0x80, 0x01, 0x00]);
    assert_eq!(r.take(), vec![("deck.1.cue".into(), ControlValue::Bool(true)), ("deck.1.cue".into(), ControlValue::Bool(false))]);
    r.send(&[0x91, 0x01, 0x7F]);
    assert_eq!(r.take(), vec![("deck.2.cue".into(), ControlValue::Bool(true))]);
}

#[test]
fn toggle_flips_the_last_known_state() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0x90, 0x00, 0x7F]);
    r.send(&[0x80, 0x00, 0x00]);
    r.send(&[0x90, 0x00, 0x7F]);
    assert_eq!(r.take(), vec![("deck.1.play".into(), ControlValue::Bool(true)), ("deck.1.play".into(), ControlValue::Bool(false))]);
}

#[test]
fn cc14_pairs_msb_and_lsb_in_either_order_and_times_out() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0xB0, 0x01, 0x40]);
    r.send(&[0xB0, 0x21, 0x00]);
    let out = r.take();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "deck.1.tempo");
    assert!((num(&out[0].1) - 1.0).abs() < 1e-3, "detent centres the tempo: {:?}", out[0].1);

    r.send(&[0xB0, 0x21, 0x00]);
    r.send(&[0xB0, 0x01, 0x7F]);
    let out = r.take();
    assert_eq!(out.len(), 1);
    assert!((num(&out[0].1) - 1.08).abs() < 0.01, "{:?}", out[0].1);

    r.send(&[0xB0, 0x01, 0x00]);
    r.advance(50);
    assert!(r.take().len() <= 1, "a lone MSB flushes at most one write after the pairing window");
}

#[test]
fn eq_detent_centres_on_the_flat_value() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0xB0, 0x10, 0x40]);
    r.send(&[0xB0, 0x10, 0x7F]);
    r.send(&[0xB0, 0x10, 0x00]);
    let values: Vec<f64> = r.take().iter().map(|(_, v)| num(v)).collect();
    assert_eq!(values.len(), 3);
    assert!((values[0] - 1.0).abs() < 1e-9 && (values[1] - 1.5).abs() < 1e-9 && values[2].abs() < 1e-9, "{values:?}");
}

#[test]
fn relative_encoder_writes_signed_deltas() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0xB0, 0x24, 0x01]);
    r.send(&[0xB0, 0x24, 0x7F]);
    let out = r.take();
    assert_eq!(out.len(), 2);
    assert!(num(&out[0].1) > 0.0 && num(&out[1].1) < 0.0);
    assert!((num(&out[0].1) + num(&out[1].1)).abs() < 1e-9);
}

#[test]
fn shift_layer_swaps_bindings_while_held() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0x90, 0x30, 0x7F]);
    r.send(&[0x80, 0x30, 0x00]);
    assert_eq!(r.take()[0].0, "deck.1.hotcue.1.trigger");
    r.send(&[0x90, 0x7F, 0x7F]);
    r.send(&[0x90, 0x30, 0x7F]);
    r.send(&[0x80, 0x30, 0x00]);
    r.send(&[0x80, 0x7F, 0x00]);
    assert_eq!(r.take()[0].0, "deck.1.hotcue.1.clear");
    r.send(&[0x90, 0x30, 0x7F]);
    assert_eq!(r.take()[0].0, "deck.1.hotcue.1.trigger");
}

#[test]
fn pickup_ignores_the_fader_until_it_reaches_the_engine_value() {
    let mut r = Rig::new("virtual-controller");
    r.d.on_state(r.t, "deck.1.stem.voice.gain", &ControlValue::Number(1.0));
    r.send(&[0xB0, 0x40, 0x00]);
    r.send(&[0xB0, 0x40, 0x10]);
    assert!(r.take().is_empty(), "far from the engine value: no writes");
    r.send(&[0xB0, 0x40, 0x55]);
    let out = r.take();
    assert_eq!(out.len(), 1);
    assert!((num(&out[0].1) - 85.0 / 127.0 * 1.5).abs() < 1e-6);
}

#[test]
fn disconnect_releases_held_controls() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0x90, 0x01, 0x7F]);
    assert_eq!(r.take().len(), 1);
    r.d.release_all(&mut r.sink);
    let out = r.take();
    assert_eq!(out, vec![("deck.1.cue".into(), ControlValue::Bool(false))]);
    r.d.release_all(&mut r.sink);
    assert!(r.take().is_empty(), "releasing twice writes nothing");
}

#[test]
fn feedback_encodes_values_scale_and_text_and_skips_repeats() {
    let mapping = load("virtual-controller");
    let instance = MappingState::new(&mapping.state, None);
    let mut e = OutputEngine::new(mapping, &instance);
    let t = Instant::now();
    let mut out = Vec::new();
    e.apply(t, &[("deck.1.play".into(), ControlValue::Bool(true))], false, &instance, &mut out);
    assert_eq!(out, vec![vec![0x90, 0x00, 0x7F]]);
    out.clear();
    e.apply(t, &[("deck.1.play".into(), ControlValue::Bool(true))], false, &instance, &mut out);
    assert!(out.is_empty(), "unchanged bytes are not resent");
    e.apply(t + Duration::from_secs(1), &[("deck.1.play".into(), ControlValue::Bool(false))], false, &instance, &mut out);
    assert_eq!(out, vec![vec![0x90, 0x00, 0x00]]);
    out.clear();
    e.apply(t + Duration::from_secs(2), &[("deck.1.level".into(), ControlValue::Number(1.0))], false, &instance, &mut out);
    assert_eq!(out, vec![vec![0xB0, 0x60, 0x7F]]);
    out.clear();
    e.apply(t + Duration::from_secs(3), &[("deck.1.bpm".into(), ControlValue::Number(128.0))], false, &instance, &mut out);
    assert_eq!(out, vec![[&[0xF0u8, 0x7D, 0x10, 0x01][..], b"128.0", &[0xF7]].concat()]);
}

#[test]
fn feedback_rate_limits_to_the_latest_value() {
    let mapping = load("virtual-controller");
    let instance = MappingState::new(&mapping.state, None);
    let mut e = OutputEngine::new(mapping, &instance);
    let t = Instant::now();
    let mut out = Vec::new();
    e.apply(t, &[("deck.1.bpm".into(), ControlValue::Number(120.0))], false, &instance, &mut out);
    assert_eq!(out.len(), 1);
    out.clear();
    e.apply(t + Duration::from_millis(10), &[("deck.1.bpm".into(), ControlValue::Number(121.0))], false, &instance, &mut out);
    e.apply(t + Duration::from_millis(20), &[("deck.1.bpm".into(), ControlValue::Number(122.0))], false, &instance, &mut out);
    assert!(out.is_empty());
    e.flush(e.next_deadline().expect("a pending value has a deadline"), &mut out);
    assert_eq!(out.len(), 1);
    assert!(out[0].ends_with(b"122.0\xF7"));
}

#[derive(Default)]
struct Subs(Arc<Mutex<Vec<(String, usize, u32)>>>);

impl StateSource for Subs {
    fn subscribe(&mut self, id: &str, paths: &[String], rate_hz: u32) {
        self.0.lock().unwrap().push((id.to_string(), paths.len(), rate_hz));
    }
    fn unsubscribe(&mut self, id: &str) {
        self.0.lock().unwrap().push((format!("-{id}"), 0, 0));
    }
}

fn wants(key: u64, path: &str, hz: u32) -> Wants {
    Wants { key, id: format!("mapping.x.{key}"), paths: [path.to_string()].into_iter().collect(), rate_hz: hz }
}

#[test]
fn multiplexer_shares_subscriptions_beyond_the_budget_and_routes() {
    let mut m = Multiplexer::new(2);
    let mut source = Subs::default();
    let calls = source.0.clone();
    m.plan(vec![wants(1, "deck.1.play", 30), wants(2, "deck.2.play", 60), wants(3, "deck.1.play", 10)], &mut source);
    let subs: Vec<_> = calls.lock().unwrap().clone();
    assert!(subs.len() <= 2, "{subs:?}");
    assert!(m.subscription_ids().count() <= 2);
    let id = m.subscription_ids().next().unwrap().to_string();
    let routed = m.route(&StateChange { subscription: id, snapshot: false, changes: vec![("deck.1.play".into(), ControlValue::Bool(true))] });
    assert!(!routed.is_empty());
}

fn catalog() -> Catalog {
    Catalog::from_json(&fs::read_to_string(root().join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap()).unwrap()
}

const PADS: u8 = 2;
const MIXER: u8 = 15;

#[test]
fn pad_grid_page_launches_with_velocity_and_lights_queued_blink_and_playing_colour() {
    let mut r = Rig::with_grid("virtual-controller", GRID_8X8);
    let mut l = Lights::new("virtual-controller", &r);
    let start = l.take();
    for lit in [[0x92, 0x20, 127], [0x92, 0x21, 0], [0x92, 0x22, 0], [0x92, 0x30, 127], [0x92, 0x31, 0], [0x92, 0x32, 0], [0x92, 0x33, 127]] {
        assert!(start.contains(&lit.to_vec()), "connect lights mode, focus and page buttons: {lit:02X?} missing from {start:02X?}");
    }

    r.tap(PADS, 0x21);
    assert!(r.d.take_instance_changed());
    assert!(r.take().is_empty(), "mode buttons never reach the engine");
    l.refresh(&r, 50);
    let lit = l.take();
    assert!(lit.contains(&vec![0x92, 0x21, 127]) && lit.contains(&vec![0x92, 0x20, 0]), "{lit:02X?}");

    // Pad note 6 is view row 2, column 3. Velocity 127 writes the top of the row gain range first.
    r.send(&[0x92, 0x06, 0x7F]);
    r.send(&[0x82, 0x06, 0x00]);
    assert_eq!(
        r.take(),
        vec![("row.2.gain".into(), ControlValue::Number(1.2)), ("clip.2.3.launch".into(), ControlValue::Bool(true)), ("clip.2.3.launch".into(), ControlValue::Bool(false))]
    );
    r.send(&[0x92, 0x06, 0x01]);
    let soft = r.take();
    let gain = num(&soft[0].1);
    assert!(gain > 0.5 && gain < 0.6, "a soft hit stays near the bottom of the log range: {gain}");
    r.send(&[0x82, 0x06, 0x00]);
    r.take();

    l.state(&r, &[("clip.2.3.state", text("queued"))], 100);
    assert_eq!(l.take(), vec![vec![0x92, 0x06, 0], vec![0x93, 0x06, 21]], "queued: off on ch3, then green on the flash channel ch4");
    l.state(&r, &[("clip.2.3.state", text("playing"))], 100);
    assert_eq!(l.take(), vec![vec![0x92, 0x06, 21]], "playing: steady green ends the blink");
    l.state(&r, &[("clip.2.3.state", text("stopping")), ("clip.6.3.state", text("loaded"))], 100);
    assert_eq!(l.take(), vec![vec![0x94, 0x06, 21]], "stopping: green on the pulse channel ch5");

    // Page down: the same pad now launches row 6 and lights from it.
    r.tap(PADS, 0x33);
    assert!(r.d.take_instance_changed());
    r.send(&[0x92, 0x06, 0x7F]);
    assert_eq!(r.take()[1], ("clip.6.3.launch".into(), ControlValue::Bool(true)));
    l.refresh(&r, 100);
    let paged = l.take();
    for lit in [[0x92, 0x06, 13], [0x92, 0x32, 127], [0x92, 0x33, 0]] {
        assert!(paged.contains(&lit.to_vec()), "{lit:02X?} missing from {paged:02X?}");
    }
    r.send(&[0x82, 0x06, 0x00]);
    assert_eq!(r.take(), vec![("clip.6.3.launch".into(), ControlValue::Bool(false))]);
}

#[test]
fn pad_modes_switch_bindings_follow_focus_and_release_held_pads() {
    let mut r = Rig::with_grid("virtual-controller", GRID_8X8);
    r.tap(PADS, 0x00);
    assert_eq!(r.take(), vec![("deck.1.hotcue.1.trigger".into(), ControlValue::Bool(true)), ("deck.1.hotcue.1.trigger".into(), ControlValue::Bool(false))]);

    r.tap(PADS, 0x30);
    assert_eq!(r.d.instance().focus(), Some(2));
    r.tap(PADS, 0x00);
    assert_eq!(r.take()[0], ("deck.2.hotcue.1.trigger".into(), ControlValue::Bool(true)), "deck.focused follows the focus button");

    // Roll on deck 2: held, then the mode changes under the finger.
    r.tap(PADS, 0x22);
    r.send(&[0x92, 0x01, 0x7F]);
    assert_eq!(r.fired(), vec![("deck.loop.roll".into(), json!({"deck": 2, "beats": 0.5, "action": "press"}))]);
    r.tap(PADS, 0x21);
    assert_eq!(r.fired(), vec![("deck.loop.roll".into(), json!({"deck": 2, "beats": 0.5, "action": "release"}))], "a mode change releases the held roll");
    r.send(&[0x82, 0x01, 0x00]);
    assert!(r.fired().is_empty() && r.take().is_empty(), "the physical release does nothing more");

    // Each deck keeps its own mode: deck 1 is still on hot cues.
    r.tap(PADS, 0x30);
    assert_eq!((r.d.instance().pad_mode(1), r.d.instance().pad_mode(2)), (Some("hotcue"), Some("grid")));
    let mut l = Lights::new("virtual-controller", &r);
    let lit = l.take();
    assert!(lit.contains(&vec![0x92, 0x20, 127]) && lit.contains(&vec![0x92, 0x21, 0]), "mode lights show the focused deck's mode: {lit:02X?}");
    l.state(&r, &[("deck.1.hotcue.1.active", ControlValue::Bool(true)), ("deck.2.hotcue.1.active", ControlValue::Bool(false))], 50);
    let pad: Vec<Vec<u8>> = l.take().into_iter().filter(|m| m[..2] == [0x92, 0x00]).collect();
    assert_eq!(pad, vec![vec![0x92, 0x00, 45]], "the pad lights blue from deck 1's hot cue 1 only");
    r.tap(PADS, 0x30);
    r.tap(PADS, 0x22);
    l.refresh(&r, 50);
    let lit = l.take();
    assert!(lit.contains(&vec![0x92, 0x00, 0]), "deck 2 is now in roll mode, which lights no pad: the pad goes off once: {lit:02X?}");
    l.refresh(&r, 50);
    assert!(!l.take().contains(&vec![0x92, 0x00, 0]), "the off value is sent once");
}

#[test]
fn command_bindings_fire_with_focus_and_carry_encoder_sums() {
    let mut r = Rig::new("virtual-controller");
    r.tap(MIXER, 0x20);
    assert_eq!(r.fired(), vec![("deck.load_selected".into(), json!({"deck": 1}))]);
    r.tap(PADS, 0x30);
    r.tap(MIXER, 0x20);
    assert_eq!(r.fired(), vec![("deck.load_selected".into(), json!({"deck": 2}))]);
    r.tap(MIXER, 0x22);
    assert_eq!(r.fired(), vec![("view.workspace.toggle".into(), json!({}))]);
    assert!(r.take().is_empty(), "commands never become control writes");

    r.send(&[0xBF, 0x21, 0x03]);
    assert_eq!(r.fired(), vec![("view.browse.scroll".into(), json!({"rows": 3}))]);
    r.send(&[0xBF, 0x21, 0x7E]);
    r.send(&[0xBF, 0x21, 0x7F]);
    assert!(r.fired().is_empty(), "within 1/30 s the sum is carried");
    r.advance(40);
    assert_eq!(r.fired(), vec![("view.browse.scroll".into(), json!({"rows": -3}))]);
    assert_eq!(r.d.next_deadline(), None, "nothing left to send");
}

#[test]
fn booth_drops_studio_only_commands_and_integer_deltas_carry_remainders() {
    let doc = json!({
        "schema": 1.1, "id": "org.mint.mapping.cmd-test", "name": "Command test", "version": "1.0.0",
        "match": {"midi": {"in": "^Command Test$"}},
        "inputs": [
            {"on": "midi:note:ch1:0x00", "command": "deck.beatgrid.tap", "params": {"deck": 1}},
            {"on": "midi:note:ch1:0x01", "command": "deck.load_selected", "params": {"deck": 2}},
            {"on": "midi:cc:ch1:0x10", "command": "view.browse.scroll", "mode": "relative-twos", "sensitivity": 0.5, "delta": {"param": "rows"}}
        ]
    });
    let mapping = Arc::new(Mapping::load(&doc.to_string(), &catalog()).unwrap());
    let mut d = Dispatcher::new(mapping, None);
    let mut sink = Recorder::default();
    let mut t = Instant::now();
    let names = |d: &mut Dispatcher| d.take_fired().into_iter().map(|f| f.command).collect::<Vec<_>>();
    d.set_booth(true);
    d.handle(t, &[0x90, 0x00, 0x7F], &mut sink);
    d.handle(t, &[0x90, 0x01, 0x7F], &mut sink);
    assert_eq!(names(&mut d), vec!["deck.load_selected"], "deck.beatgrid.tap is Studio only");
    d.set_booth(false);
    d.handle(t, &[0x80, 0x00, 0x00], &mut sink);
    d.handle(t, &[0x90, 0x00, 0x7F], &mut sink);
    assert_eq!(names(&mut d), vec!["deck.beatgrid.tap"]);

    // Half a row per tick: one tick fires nothing, the second completes a row.
    d.handle(t, &[0xB0, 0x10, 0x01], &mut sink);
    assert!(d.take_fired().is_empty());
    t += Duration::from_millis(40);
    d.handle(t, &[0xB0, 0x10, 0x01], &mut sink);
    let fired = d.take_fired();
    assert_eq!(fired.len(), 1);
    assert_eq!((fired[0].binding.as_str(), &fired[0].params), ("/inputs/2", &json!({"rows": 1})));
    assert!(sink.0.is_empty());
}

#[test]
fn jog_nudges_the_focused_deck_and_shifted_jog_nudges_the_clock() {
    let mut r = Rig::new("virtual-controller");
    r.send(&[0xB2, 0x24, 0x02]);
    assert_eq!(r.take(), vec![("deck.1.jog".into(), ControlValue::Number(2.0))]);
    r.send(&[0x92, 0x7F, 0x7F]);
    r.send(&[0xB2, 0x24, 0x7F]);
    r.send(&[0xB2, 0x24, 0x3F]);
    let out = r.take();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].0, "clock.nudge");
    assert!((num(&out[0].1) + 0.01).abs() < 1e-9 && (num(&out[1].1) - 0.63).abs() < 1e-9, "{out:?}");
}

#[test]
fn host_timed_blink_follows_the_clock_and_respects_blink_max_hz() {
    let fixture = "schemas/fixtures/mapping/valid/example-pads-1-1.json";
    let mut r = Rig::with_grid(fixture, GRID_8X8);
    r.tap(0, 0x23);
    let mut l = Lights::new(fixture, &r);
    l.take();
    let green = vec![0xF0, 0x7D, 0x10, 0x10, 0, 127, 0, 0xF7];
    let dark = vec![0xF0, 0x7D, 0x10, 0x10, 0, 0, 0, 0xF7];
    l.state(&r, &[("clock.bpm", ControlValue::Number(120.0)), ("clock.beat.phase", ControlValue::Number(0.1)), ("clip.1.1.state", text("queued"))], 0);
    assert_eq!(l.take(), vec![green.clone()]);
    l.state(&r, &[("clock.beat.phase", ControlValue::Number(0.6))], 250);
    assert_eq!(l.take(), vec![dark.clone()], "second half of the beat is off");
    l.state(&r, &[("clock.beat.phase", ControlValue::Number(0.1))], 250);
    assert_eq!(l.take(), vec![green]);

    // 300 bpm needs 10 sends a second; blinkMaxHz 6 doubles the period to two beats.
    l.state(&r, &[("clock.bpm", ControlValue::Number(300.0))], 0);
    let mut phase = 0.1;
    let mut sends = 0;
    for _ in 0..60 {
        phase = (phase + 300.0 / 60.0 / 30.0) % 1.0;
        l.state(&r, &[("clock.beat.phase", ControlValue::Number(phase))], 33);
        l.e.flush(l.t, &mut l.out);
        sends += l.take().len();
    }
    assert!((4..=12).contains(&sends), "{sends} sends in two seconds at 300 bpm, cap 6/s");

    // Pulse scales the rgb colour by a triangle over two beats.
    l.state(&r, &[("clip.1.1.state", text("stopping")), ("clock.beat.phase", ControlValue::Number(0.5))], 500);
    let pulse = l.take();
    assert_eq!(pulse.len(), 1);
    assert!(pulse[0][4] > 0 && pulse[0][4] < 127 && pulse[0][6] == 0, "amber dimmed: {:?}", pulse[0]);
}

#[test]
fn a_shared_output_with_no_live_variant_goes_dark_once_and_release_values_apply() {
    let fixture = "schemas/fixtures/mapping/valid/example-pads-1-1.json";
    let mut r = Rig::with_grid(fixture, GRID_8X8);
    let mut l = Lights::new(fixture, &r);
    l.take();
    l.state(&r, &[("deck.1.hotcue.1.active", ControlValue::Bool(true))], 0);
    assert_eq!(l.take(), vec![vec![0xF0, 0x7D, 0x10, 0x10, 0, 0, 127, 0xF7]]);
    r.tap(0, 0x21);
    l.refresh(&r, 100);
    assert!(l.take().contains(&vec![0xF0, 0x7D, 0x10, 0x10, 0, 0, 0, 0xF7]), "loop mode has no pad light: off once");
    l.refresh(&r, 100);
    assert!(l.take().is_empty());

    r.send(&[0x90, 0x3F, 0x7F]);
    r.send(&[0x90, 0x10, 0x7F]);
    r.send(&[0x80, 0x10, 0x00]);
    assert_eq!(r.take(), vec![("deck.1.loop.beats".into(), ControlValue::Number(0.25)), ("deck.1.loop.beats".into(), ControlValue::Number(0.0))]);
}

#[test]
fn launchpad_programmer_mode_trace() {
    let fixture = "schemas/fixtures/mapping/valid/launchpad-mini-mk3.json";
    let mapping = load(fixture);
    assert_eq!(mapping.init[0].to.encode(0, &[]), vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x0D, 0x0E, 0x01, 0xF7]);
    assert_eq!(mapping.reset[0].to.encode(0, &[]), vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x0D, 0x0E, 0x00, 0xF7]);
    let mut r = Rig::with_grid(fixture, GRID_8X8);
    r.send(&[0x90, 81, 0x7F]);
    r.send(&[0x90, 81, 0x00]);
    r.send(&[0x90, 18, 0x7F]);
    r.send(&[0xB0, 91, 0x7F]);
    r.send(&[0xB0, 91, 0x00]);
    r.send(&[0xB0, 19, 0x7F]);
    assert_eq!(
        r.take(),
        vec![
            ("clip.1.1.launch".into(), ControlValue::Bool(true)),
            ("clip.1.1.launch".into(), ControlValue::Bool(false)),
            ("clip.8.8.launch".into(), ControlValue::Bool(true)),
            ("column.1.launch".into(), ControlValue::Bool(true)),
            ("row.8.stop".into(), ControlValue::Bool(true)),
        ]
    );
    let mut l = Lights::new(fixture, &r);
    l.take();
    l.state(&r, &[("clip.1.1.state", text("loaded"))], 0);
    l.state(&r, &[("clip.1.1.state", text("queued"))], 100);
    l.state(&r, &[("clip.1.1.state", text("playing"))], 100);
    l.state(&r, &[("clip.1.1.state", text("stopping"))], 100);
    l.state(&r, &[("row.1.mute", ControlValue::Bool(true))], 100);
    assert_eq!(l.take(), vec![vec![0x90, 81, 13], vec![0x90, 81, 0], vec![0x91, 81, 21], vec![0x90, 81, 21], vec![0x92, 81, 21], vec![0xB0, 89, 5]]);

    let mut inert = Rig::with_grid(fixture, None);
    inert.send(&[0x90, 81, 0x7F]);
    assert!(inert.take().is_empty(), "without an engine pad grid every view cell is inert");
    let mut l = Lights::new(fixture, &inert);
    assert!(l.take().contains(&vec![0x90, 81, 0]), "inert cells show their off colour");
}

#[test]
fn a_long_press_binding_keeps_the_deck_focused_at_press_time() {
    let doc = json!({
        "schema": 1.1, "id": "org.mint.mapping.long-focus", "name": "Long focus test", "version": "1.0.0",
        "match": {"midi": {"in": "^Long Focus Test$"}},
        "focus": {"decks": [1, 2], "default": 1},
        "inputs": [
            {"on": "midi:note:ch1:0x00", "control": "deck.focused.play", "button": "press", "longPress": {"ms": 500, "control": "deck.focused.keylock", "button": "press"}},
            {"on": "midi:note:ch1:0x30", "control": "mapping.focus.cycle"}
        ]
    });
    let mapping = Arc::new(Mapping::load(&doc.to_string(), &catalog()).unwrap());
    let mut d = Dispatcher::new(mapping, None);
    let mut sink = Recorder::default();
    let mut t = Instant::now();
    let cycle = |d: &mut Dispatcher, sink: &mut Recorder, t: Instant| {
        d.handle(t, &[0x90, 0x30, 0x7F], sink);
        d.handle(t, &[0x80, 0x30, 0x00], sink);
    };

    // Short press: pressed on deck 1, focus moves to deck 2, the release still plays deck 1.
    d.handle(t, &[0x90, 0x00, 0x7F], &mut sink);
    cycle(&mut d, &mut sink, t);
    assert_eq!(d.instance().focus(), Some(2));
    t += Duration::from_millis(100);
    d.handle(t, &[0x80, 0x00, 0x00], &mut sink);
    assert_eq!(std::mem::take(&mut sink.0), vec![("deck.1.play".into(), ControlValue::Bool(true))]);

    // Long press: pressed on deck 2, focus moves to deck 1 before it fires, keylock goes to deck 2.
    d.handle(t, &[0x90, 0x00, 0x7F], &mut sink);
    cycle(&mut d, &mut sink, t);
    assert_eq!(d.instance().focus(), Some(1));
    t += Duration::from_millis(600);
    d.tick(t, &mut sink);
    d.handle(t, &[0x80, 0x00, 0x00], &mut sink);
    assert_eq!(std::mem::take(&mut sink.0), vec![("deck.2.keylock".into(), ControlValue::Bool(true))]);
}

#[test]
fn a_1_0_shared_to_drives_each_output_on_its_own() {
    let doc = json!({
        "schema": 1, "id": "org.mint.mapping.shared-to", "name": "Shared to test", "version": "1.0.0",
        "match": {"midi": {"in": "^Shared To Test$"}},
        "inputs": [{"on": "midi:note:ch1:0x01", "control": "deck.1.play", "button": "toggle"}],
        "outputs": [
            {"state": "deck.1.play", "to": "midi:note-on:ch1:0x01", "values": {"true": 127, "false": 0}},
            {"state": "deck.1.cue", "to": "midi:note-on:ch1:0x01", "values": {"true": 64, "false": 0}}
        ]
    });
    let mapping = Arc::new(Mapping::load(&doc.to_string(), &catalog()).unwrap());
    let instance = MappingState::new(&mapping.state, None);
    let mut e = OutputEngine::new(Arc::clone(&mapping), &instance);
    let mut out = Vec::new();
    let t = Instant::now();
    e.apply(t, &[("deck.1.play".into(), ControlValue::Bool(true)), ("deck.1.cue".into(), ControlValue::Bool(false))], true, &instance, &mut out);
    assert_eq!(out, vec![vec![0x90, 0x01, 127], vec![0x90, 0x01, 0]], "each output sends its own value");
    out.clear();
    e.apply(t + Duration::from_millis(100), &[("deck.1.cue".into(), ControlValue::Bool(true))], false, &instance, &mut out);
    assert_eq!(out, vec![vec![0x90, 0x01, 64]], "a change to one output does not wait on or resend the other");
}

#[test]
fn host_timed_blink_samples_the_clock_faster_than_a_low_max_rate() {
    let doc = json!({
        "schema": 1.1, "id": "org.mint.mapping.slow-blink", "name": "Slow blink test", "version": "1.0.0",
        "match": {"midi": {"in": "^Slow Blink Test$"}},
        "palettes": {"p": {"type": "index", "colors": {"off": 0, "green": 21}}},
        "inputs": [{"on": "midi:note:ch1:0x01", "control": "deck.1.play", "button": "toggle"}],
        "outputs": [{"state": "deck.1.play", "to": "midi:note-on:ch1:0x01", "maxRateHz": 2,
            "color": {"palette": "p", "map": {"true": {"color": "green", "blink": "flash"}, "false": "off"}}}]
    });
    let mapping = Arc::new(Mapping::load(&doc.to_string(), &catalog()).unwrap());
    let instance = MappingState::new(&mapping.state, None);
    let mut e = OutputEngine::new(Arc::clone(&mapping), &instance);
    let rate = e.rate_hz();
    assert!(rate >= 30, "the clock phase is read at {rate} Hz although sends are capped at 2");

    // The engine samples a 120 bpm clock at the subscription rate for 4 s; the light must alternate.
    let start = Instant::now();
    let mut out = Vec::new();
    e.apply(start, &[("clock.bpm".into(), ControlValue::Number(120.0)), ("deck.1.play".into(), ControlValue::Bool(true))], true, &instance, &mut out);
    let samples = 4 * rate;
    for k in 1..=samples {
        let t = start + Duration::from_secs_f64(f64::from(k) / f64::from(rate));
        let phase = (f64::from(k) / f64::from(rate) * 2.0).fract();
        e.apply(t, &[("clock.beat.phase".into(), ControlValue::Number(phase))], false, &instance, &mut out);
        e.flush(t, &mut out);
    }
    let on = out.iter().filter(|m| **m == [0x90, 0x01, 21]).count();
    let off = out.iter().filter(|m| **m == [0x90, 0x01, 0]).count();
    assert!(on >= 2 && off >= 2, "flash turns on and off: {out:?}");
    assert!(out.len() <= 9, "{} sends in 4 s at maxRateHz 2", out.len());
}
