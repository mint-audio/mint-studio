use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_hardware::catalog::Catalog;
use mint_studio_hardware::mux::{Multiplexer, Wants};
use mint_studio_hardware::{ControlSink, ControlValue, Dispatcher, Mapping, OutputEngine, StateChange, StateSource};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(name: &str) -> Arc<Mapping> {
    let catalog = Catalog::from_json(&fs::read_to_string(root().join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap()).unwrap();
    Arc::new(Mapping::load(&fs::read_to_string(root().join(format!("mappings/{name}.json"))).unwrap(), &catalog).unwrap())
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
        Self { d: Dispatcher::new(load(mapping)), sink: Recorder::default(), t: Instant::now() }
    }
    fn send(&mut self, bytes: &[u8]) {
        self.d.handle(self.t, bytes, &mut self.sink);
    }
    fn advance(&mut self, ms: u64) {
        self.t += Duration::from_millis(ms);
        self.d.tick(self.t, &mut self.sink);
    }
    fn take(&mut self) -> Vec<(String, ControlValue)> {
        std::mem::take(&mut self.sink.0)
    }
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
    r.send(&[0x90, 0x20, 0x7F]);
    r.send(&[0x90, 0x01, 0x7F]);
    assert_eq!(r.take().len(), 2);
    r.d.release_all(&mut r.sink);
    let out = r.take();
    assert!(out.contains(&("deck.1.jog.touch".into(), ControlValue::Bool(false))), "{out:?}");
    assert!(out.contains(&("deck.1.cue".into(), ControlValue::Bool(false))), "{out:?}");
    r.d.release_all(&mut r.sink);
    assert!(r.take().is_empty(), "releasing twice writes nothing");
}

#[test]
fn feedback_encodes_values_scale_and_text_and_skips_repeats() {
    let mut e = OutputEngine::new(load("virtual-controller"));
    let t = Instant::now();
    let mut out = Vec::new();
    e.apply(t, &[("deck.1.play".into(), ControlValue::Bool(true))], false, &mut out);
    assert_eq!(out, vec![vec![0x90, 0x00, 0x7F]]);
    out.clear();
    e.apply(t, &[("deck.1.play".into(), ControlValue::Bool(true))], false, &mut out);
    assert!(out.is_empty(), "unchanged bytes are not resent");
    e.apply(t + Duration::from_secs(1), &[("deck.1.play".into(), ControlValue::Bool(false))], false, &mut out);
    assert_eq!(out, vec![vec![0x90, 0x00, 0x00]]);
    out.clear();
    e.apply(t + Duration::from_secs(2), &[("deck.1.level".into(), ControlValue::Number(1.0))], false, &mut out);
    assert_eq!(out, vec![vec![0xB0, 0x60, 0x7F]]);
    out.clear();
    e.apply(t + Duration::from_secs(3), &[("deck.1.bpm".into(), ControlValue::Number(128.0))], false, &mut out);
    assert_eq!(out, vec![[&[0xF0u8, 0x7D, 0x10, 0x01][..], b"128.0", &[0xF7]].concat()]);
}

#[test]
fn feedback_rate_limits_to_the_latest_value() {
    let mut e = OutputEngine::new(load("virtual-controller"));
    let t = Instant::now();
    let mut out = Vec::new();
    e.apply(t, &[("deck.1.bpm".into(), ControlValue::Number(120.0))], false, &mut out);
    assert_eq!(out.len(), 1);
    out.clear();
    e.apply(t + Duration::from_millis(10), &[("deck.1.bpm".into(), ControlValue::Number(121.0))], false, &mut out);
    e.apply(t + Duration::from_millis(20), &[("deck.1.bpm".into(), ControlValue::Number(122.0))], false, &mut out);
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
