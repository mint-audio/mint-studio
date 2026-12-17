//! Turns inbound MIDI into `control.set` writes for one mapping instance.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::curve::{around_centre, from_start};
use crate::mapping::{Action, Binding, ButtonAction, ButtonMode, Continuous, EncoderMode, Mapping, Neutral};
use crate::message::{InKind, InMsg, Msg, SysexIn};
use crate::sink::ControlSink;
use crate::value::ControlValue;

const CC14_WINDOW: Duration = Duration::from_millis(5);
const WRITTEN_MEMORY: Duration = Duration::from_secs(1);
const WRITTEN_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Press,
    Release,
    /// A message with no release (program change, note-off): press and release at once.
    Pulse,
}

struct Sample {
    position: f64,
    raw: u8,
    edge: Edge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BindingRef {
    layer: Option<usize>,
    index: usize,
}

/// The physical control a press came from, so its release finds it even after bindings changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Source {
    class: u8,
    ch: u8,
    n: u8,
}

type Write = (String, ControlValue);

struct Press {
    binding: BindingRef,
    source: Source,
    /// Written on a physical release and when the press is cancelled (the `false` of a momentary control).
    undo: Vec<Write>,
    /// Written on a physical release only (`button: release`).
    on_release: Vec<Write>,
    long_at: Option<Instant>,
    long_fired: bool,
}

#[derive(Default)]
struct Pair {
    msb: Option<(u8, Instant)>,
    lsb: Option<(u8, Instant)>,
    waiting: bool,
}

#[derive(Default)]
struct Pickup {
    armed: bool,
    prev: Option<f64>,
    written: VecDeque<(Instant, f64)>,
}

fn source_of(msg: &Msg) -> Source {
    let (class, ch, n) = match msg {
        Msg::NoteOn { ch, n, .. } | Msg::NoteOff { ch, n, .. } => (0, *ch, *n),
        Msg::Cc { ch, n, .. } => (1, *ch, *n),
        Msg::Cc14 { ch, n, .. } => (2, *ch, *n),
        Msg::PitchBend { ch, .. } => (3, *ch, 0),
        Msg::Aftertouch { ch, .. } => (4, *ch, 0),
        Msg::Program { ch, n } => (5, *ch, *n),
        Msg::Sysex(_) => (6, 0, 0),
    };
    Source { class, ch, n }
}

fn edge_of(position: f64) -> Edge {
    if position > 0.0 {
        Edge::Press
    } else {
        Edge::Release
    }
}

fn sample(on: &InMsg, msg: &Msg) -> Option<Sample> {
    let hit = |ch: u8, n: Option<u8>| on.channel.matches(ch) && n.is_none_or(|n| n == on.number);
    let level = |v: u8, max: f64| Sample { position: f64::from(v) / max, raw: v, edge: edge_of(f64::from(v)) };
    match (&on.kind, msg) {
        (InKind::Note, Msg::NoteOn { ch, n, vel }) if hit(*ch, Some(*n)) => {
            Some(Sample { position: f64::from(*vel) / 127.0, raw: *vel, edge: edge_of(f64::from(*vel)) })
        }
        (InKind::Note, Msg::NoteOff { ch, n, vel }) if hit(*ch, Some(*n)) => Some(Sample { position: 0.0, raw: *vel, edge: Edge::Release }),
        (InKind::NoteOn, Msg::NoteOn { ch, n, vel }) if hit(*ch, Some(*n)) => Some(level(*vel, 127.0)),
        (InKind::NoteOff, Msg::NoteOff { ch, n, vel }) if hit(*ch, Some(*n)) => {
            Some(Sample { position: f64::from(*vel) / 127.0, raw: *vel, edge: Edge::Pulse })
        }
        (InKind::Cc, Msg::Cc { ch, n, v }) if hit(*ch, Some(*n)) => Some(level(*v, 127.0)),
        (InKind::Cc14, Msg::Cc14 { ch, n, v, fine }) if hit(*ch, Some(*n)) => {
            let position = if *fine { f64::from(*v) / 16383.0 } else { f64::from(*v >> 7) / 127.0 };
            Some(Sample { position, raw: (*v >> 7) as u8, edge: edge_of(position) })
        }
        (InKind::PitchBend, Msg::PitchBend { ch, v }) if hit(*ch, None) => {
            let position = f64::from(*v) / 16383.0;
            Some(Sample { position, raw: (*v >> 7) as u8, edge: edge_of(position) })
        }
        (InKind::Aftertouch, Msg::Aftertouch { ch, v }) if hit(*ch, None) => Some(level(*v, 127.0)),
        (InKind::Program, Msg::Program { ch, n }) if hit(*ch, Some(*n)) => Some(Sample { position: 1.0, raw: 127, edge: Edge::Pulse }),
        (InKind::Sysex(pattern), Msg::Sysex(bytes)) if pattern.len() == bytes.len() => {
            let mut value = None;
            for (p, b) in pattern.iter().zip(bytes) {
                match p {
                    SysexIn::Lit(l) if l != b => return None,
                    SysexIn::Value => value = Some(*b),
                    _ => {}
                }
            }
            Some(match value {
                Some(v) => level(v, 127.0),
                None => Sample { position: 1.0, raw: 127, edge: Edge::Pulse },
            })
        }
        _ => None,
    }
}

fn decode_relative(mode: EncoderMode, raw: u8) -> f64 {
    let v = i32::from(raw);
    f64::from(match mode {
        EncoderMode::RelativeTwos if v < 64 => v,
        EncoderMode::RelativeTwos => v - 128,
        EncoderMode::RelativeSigned if v < 64 => v,
        EncoderMode::RelativeSigned => -(v - 64),
        EncoderMode::RelativeOffset => v - 64,
        EncoderMode::Absolute => 0,
    })
}

fn pipeline(c: &Continuous, position: f64) -> f64 {
    let mut t = if c.invert { 1.0 - position } else { position };
    if c.deadzone > 0.0 {
        t = match c.neutral {
            Neutral::Centre => around_centre(t, c.deadzone),
            Neutral::Start => from_start(t, c.deadzone),
        };
    }
    let value = c.range.0 + c.curve.apply(t, c.detent, c.centre) * (c.range.1 - c.range.0);
    if c.round {
        value.round()
    } else {
        value
    }
}

/// Dispatches the messages of one device against one mapping instance.
pub struct Dispatcher {
    mapping: Arc<Mapping>,
    state: HashMap<String, ControlValue>,
    /// Active layers with their activation order; the highest order wins a conflict.
    active: Vec<(usize, u64)>,
    activations: u64,
    presses: Vec<Press>,
    pairs: HashMap<(u8, u8), Pair>,
    pickups: HashMap<BindingRef, Pickup>,
    cc14: Vec<InMsg>,
}

impl Dispatcher {
    pub fn new(mapping: Arc<Mapping>) -> Self {
        let cc14 = mapping.binding_sets().flatten().filter(|b| b.on.kind == InKind::Cc14).map(|b| b.on.clone()).collect();
        let mut dispatcher = Self {
            mapping,
            state: HashMap::new(),
            active: Vec::new(),
            activations: 0,
            presses: Vec::new(),
            pairs: HashMap::new(),
            pickups: HashMap::new(),
            cc14,
        };
        dispatcher.rearm_pickups();
        dispatcher
    }

    /// Paths whose published values this mapping reads: `toggle` and `pickup` targets.
    pub fn watched_paths(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for b in self.mapping.binding_sets().flatten() {
            match &b.action {
                Action::Continuous(c) if c.pickup.is_some() => {
                    paths.insert(b.control.clone());
                }
                Action::Button { action, long } => {
                    if action.button == ButtonMode::Toggle {
                        paths.insert(b.control.clone());
                    }
                    if let Some(l) = long.as_ref().filter(|l| l.action.button == ButtonMode::Toggle) {
                        paths.insert(l.control.clone());
                    }
                }
                _ => {}
            }
        }
        paths
    }

    /// Records a value published by the engine; a pickup control re-arms when it changed from elsewhere.
    pub fn on_state(&mut self, now: Instant, path: &str, value: &ControlValue) {
        self.state.insert(path.to_string(), value.clone());
        let Some(engine) = value.as_number() else { return };
        let mapping = Arc::clone(&self.mapping);
        for (i, b) in mapping.inputs.iter().enumerate() {
            self.rearm_if_foreign(now, BindingRef { layer: None, index: i }, b, path, engine);
        }
        for (l, layer) in mapping.layers.iter().enumerate() {
            for (i, b) in layer.inputs.iter().enumerate() {
                self.rearm_if_foreign(now, BindingRef { layer: Some(l), index: i }, b, path, engine);
            }
        }
    }

    fn rearm_if_foreign(&mut self, now: Instant, bref: BindingRef, b: &Binding, path: &str, engine: f64) {
        let Action::Continuous(c) = &b.action else { return };
        if c.pickup.is_none() || b.control != path {
            return;
        }
        let tolerance = (c.range.1 - c.range.0).abs() * 1e-3;
        if let Some(p) = self.pickups.get_mut(&bref).filter(|p| !p.armed) {
            p.written.retain(|(at, _)| now.duration_since(*at) < WRITTEN_MEMORY);
            if !p.written.iter().any(|(_, w)| (w - engine).abs() <= tolerance) {
                p.armed = true;
                p.prev = None;
            }
        }
    }

    fn rearm_pickups(&mut self) {
        self.pickups.clear();
        let mut refs = Vec::new();
        for (i, b) in self.mapping.inputs.iter().enumerate() {
            refs.push((BindingRef { layer: None, index: i }, b));
        }
        for (l, layer) in self.mapping.layers.iter().enumerate() {
            refs.extend(layer.inputs.iter().enumerate().map(|(i, b)| (BindingRef { layer: Some(l), index: i }, b)));
        }
        for (bref, b) in refs {
            if matches!(&b.action, Action::Continuous(c) if c.pickup.is_some()) {
                self.pickups.insert(bref, Pickup { armed: true, ..Pickup::default() });
            }
        }
    }

    pub fn handle(&mut self, now: Instant, bytes: &[u8], sink: &mut dyn ControlSink) {
        self.tick(now, sink);
        let Some(msg) = Msg::decode(bytes) else { return };
        match msg {
            Msg::Cc { ch, n, v } if self.is_cc14_half(ch, n) => self.feed_cc14(now, ch, n, v, sink),
            msg => self.process(now, &msg, sink),
        }
    }

    /// Fires long presses and applies MSB-only cc14 values whose time has come.
    pub fn tick(&mut self, now: Instant, sink: &mut dyn ControlSink) {
        let expired: Vec<(u8, u8, u8)> = self
            .pairs
            .iter()
            .filter_map(|(&(ch, n), p)| p.msb.filter(|(_, at)| p.waiting && now.duration_since(*at) >= CC14_WINDOW).map(|(v, _)| (ch, n, v)))
            .collect();
        for (ch, n, msb) in expired {
            if let Some(p) = self.pairs.get_mut(&(ch, n)) {
                p.waiting = false;
                p.msb = None;
            }
            self.process(now, &Msg::Cc14 { ch, n, v: u16::from(msb) << 7, fine: false }, sink);
        }
        for i in 0..self.presses.len() {
            if self.presses[i].long_at.is_some_and(|at| at <= now) && !self.presses[i].long_fired {
                self.fire_long(i, sink);
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let pairs = self.pairs.values().filter(|p| p.waiting).filter_map(|p| p.msb.map(|(_, at)| at + CC14_WINDOW));
        let longs = self.presses.iter().filter(|p| !p.long_fired).filter_map(|p| p.long_at);
        pairs.chain(longs).min()
    }

    /// Releases everything this device holds: momentary controls get their `false`, hold layers drop,
    /// pending long presses cancel. Engine state is left as it is.
    pub fn release_all(&mut self, sink: &mut dyn ControlSink) {
        for press in self.presses.drain(..) {
            for (path, value) in press.undo {
                sink.control_set(&path, value);
            }
        }
        self.active.retain(|(l, _)| self.mapping.layers[*l].latch);
        self.pairs.clear();
        self.rearm_pickups();
    }

    fn is_cc14_half(&self, ch: u8, n: u8) -> bool {
        self.cc14.iter().any(|c| c.channel.matches(ch) && (c.number == n || (n >= 32 && c.number == n - 32)))
    }

    fn feed_cc14(&mut self, now: Instant, ch: u8, n: u8, v: u8, sink: &mut dyn ControlSink) {
        let is_msb = self.cc14.iter().any(|c| c.channel.matches(ch) && c.number == n);
        let key = (ch, if is_msb { n } else { n - 32 });
        let pair = self.pairs.entry(key).or_default();
        let completed = if is_msb {
            pair.msb = Some((v, now));
            match pair.lsb.take().filter(|(_, at)| now.duration_since(*at) <= CC14_WINDOW) {
                Some((lsb, _)) => Some((v, lsb)),
                None => {
                    pair.waiting = true;
                    None
                }
            }
        } else {
            match pair.msb.filter(|(_, at)| pair.waiting && now.duration_since(*at) <= CC14_WINDOW) {
                Some((msb, _)) => Some((msb, v)),
                None => {
                    pair.lsb = Some((v, now));
                    None
                }
            }
        };
        if let Some((msb, lsb)) = completed {
            pair.msb = None;
            pair.waiting = false;
            self.process(now, &Msg::Cc14 { ch, n: key.1, v: (u16::from(msb) << 7) | u16::from(lsb), fine: true }, sink);
        }
    }

    fn process(&mut self, now: Instant, msg: &Msg, sink: &mut dyn ControlSink) {
        for (l, layer) in self.mapping.layers.iter().enumerate() {
            if let Some(s) = sample(&layer.modifier, msg) {
                self.modifier(l, s.edge, sink);
                return;
            }
        }
        let source = source_of(msg);
        if self.release(source, msg, sink) {
            return;
        }
        let Some((bref, s)) = self.resolve(msg) else { return };
        let mapping = Arc::clone(&self.mapping);
        let binding = match bref.layer {
            Some(l) => &mapping.layers[l].inputs[bref.index],
            None => &mapping.inputs[bref.index],
        };
        match &binding.action {
            Action::Continuous(c) => self.continuous(now, bref, binding, c, s.position, sink),
            Action::Relative { mode, sensitivity } => {
                let delta = decode_relative(*mode, s.raw) * sensitivity;
                if delta != 0.0 {
                    sink.control_set(&binding.control, ControlValue::Number(delta));
                }
            }
            Action::Button { long, .. } if s.edge != Edge::Release => {
                let mut press = Press { binding: bref, source, undo: Vec::new(), on_release: Vec::new(), long_at: None, long_fired: false };
                if let Some(l) = long {
                    press.long_at = Some(now + Duration::from_millis(l.ms));
                    self.presses.push(press);
                } else {
                    self.press_writes(binding, &mut press, sink);
                    if s.edge == Edge::Pulse {
                        Self::finish(press, sink);
                    } else if !press.undo.is_empty() || !press.on_release.is_empty() {
                        self.presses.push(press);
                    }
                }
            }
            Action::Button { .. } => {}
        }
    }

        fn resolve(&self, msg: &Msg) -> Option<(BindingRef, Sample)> {
        let mut order: Vec<(usize, u64)> = self.active.clone();
        order.sort_by_key(|(_, o)| std::cmp::Reverse(*o));
        for (l, _) in order {
            for (i, b) in self.mapping.layers[l].inputs.iter().enumerate() {
                if let Some(s) = sample(&b.on, msg) {
                    return Some((BindingRef { layer: Some(l), index: i }, s));
                }
            }
        }
        self.mapping.inputs.iter().enumerate().find_map(|(i, b)| sample(&b.on, msg).map(|s| (BindingRef { layer: None, index: i }, s)))
    }

    fn modifier(&mut self, layer: usize, edge: Edge, sink: &mut dyn ControlSink) {
        let latch = self.mapping.layers[layer].latch;
        let active = self.active.iter().any(|(l, _)| *l == layer);
        let change = match (edge, latch, active) {
            (Edge::Press, _, false) => Some(true),
            (Edge::Release, false, true) | (Edge::Press, true, true) => Some(false),
            _ => None,
        };
        let Some(on) = change else { return };
        if on {
            self.activations += 1;
            self.active.push((layer, self.activations));
        } else {
            self.active.retain(|(l, _)| *l != layer);
        }
        for press in self.presses.drain(..) {
            for (path, value) in press.undo {
                sink.control_set(&path, value);
            }
        }
        self.rearm_pickups();
    }

    /// Completes the press this release belongs to. False when no held control matches.
    fn release(&mut self, source: Source, msg: &Msg, sink: &mut dyn ControlSink) -> bool {
        let mapping = Arc::clone(&self.mapping);
        let Some(i) = self.presses.iter().position(|p| {
            let on = match p.binding.layer {
                Some(l) => &mapping.layers[l].inputs[p.binding.index].on,
                None => &mapping.inputs[p.binding.index].on,
            };
            p.source == source && sample(on, msg).is_some_and(|s| s.edge == Edge::Release)
        }) else {
            return false;
        };
        let press = self.presses.remove(i);
        if press.long_at.is_some() && !press.long_fired {
            let binding = match press.binding.layer {
                Some(l) => &mapping.layers[l].inputs[press.binding.index],
                None => &mapping.inputs[press.binding.index],
            };
            let mut short = Press { long_at: None, undo: Vec::new(), on_release: Vec::new(), ..press };
            self.press_writes(binding, &mut short, sink);
            Self::finish(short, sink);
        } else {
            Self::finish(press, sink);
        }
        true
    }

    fn finish(press: Press, sink: &mut dyn ControlSink) {
        for (path, value) in press.undo.into_iter().chain(press.on_release) {
            sink.control_set(&path, value);
        }
    }

    fn fire_long(&mut self, index: usize, sink: &mut dyn ControlSink) {
        let mapping = Arc::clone(&self.mapping);
        let bref = self.presses[index].binding;
        let binding = match bref.layer {
            Some(l) => &mapping.layers[l].inputs[bref.index],
            None => &mapping.inputs[bref.index],
        };
        let Action::Button { long: Some(long), .. } = &binding.action else { return };
        let (now_write, undo, on_release) = self.button_writes(&long.control, &long.action);
        let press = &mut self.presses[index];
        press.long_fired = true;
        press.undo = undo.into_iter().collect();
        press.on_release = on_release.into_iter().collect();
        if let Some(value) = now_write {
            sink.control_set(&long.control, value);
        }
    }

    fn press_writes(&mut self, binding: &Binding, press: &mut Press, sink: &mut dyn ControlSink) {
        let Action::Button { action, .. } = &binding.action else { return };
        let (now_write, undo, on_release) = self.button_writes(&binding.control, action);
        press.undo = undo.into_iter().collect();
        press.on_release = on_release.into_iter().collect();
        if let Some(value) = now_write {
            sink.control_set(&binding.control, value);
        }
    }

    /// What a press writes now, what undoes it, and what a release writes (`button` semantics).
    fn button_writes(&mut self, path: &str, action: &ButtonAction) -> (Option<ControlValue>, Option<Write>, Option<Write>) {
        use crate::catalog::ControlType::Bool;
        let pressed = action.value.clone().unwrap_or(ControlValue::Bool(true));
        match action.button {
            ButtonMode::Momentary => {
                let undo = (action.ty == Bool).then(|| (path.to_string(), invert(&pressed)));
                (Some(pressed), undo, None)
            }
            ButtonMode::Press => (Some(pressed), None, None),
            ButtonMode::Release => (None, None, Some((path.to_string(), pressed))),
            ButtonMode::Toggle => {
                let next = ControlValue::Bool(!matches!(self.state.get(path), Some(ControlValue::Bool(true))));
                self.state.insert(path.to_string(), next.clone());
                (Some(next), None, None)
            }
        }
    }

    fn continuous(&mut self, now: Instant, bref: BindingRef, binding: &Binding, c: &Continuous, position: f64, sink: &mut dyn ControlSink) {
        let value = pipeline(c, position);
        if let Some(threshold) = c.pickup {
            let Some(engine) = self.state.get(&binding.control).and_then(ControlValue::as_number) else { return };
            let pickup = self.pickups.entry(bref).or_insert_with(|| Pickup { armed: true, ..Pickup::default() });
            if pickup.armed {
                let span = (c.range.1 - c.range.0).abs();
                let crossed = pickup.prev.is_some_and(|p| (p - engine) * (value - engine) <= 0.0);
                if (value - engine).abs() / span > threshold && !crossed {
                    pickup.prev = Some(value);
                    return;
                }
                pickup.armed = false;
            }
            pickup.written.push_back((now, value));
            if pickup.written.len() > WRITTEN_CAP {
                pickup.written.pop_front();
            }
        }
        sink.control_set(&binding.control, ControlValue::Number(value));
    }
}

fn invert(value: &ControlValue) -> ControlValue {
    ControlValue::Bool(!matches!(value, ControlValue::Bool(true)))
}
