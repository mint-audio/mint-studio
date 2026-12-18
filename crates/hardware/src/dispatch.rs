//! Turns inbound MIDI into `control.set` writes, mapping state changes and registry command fires
//! for one mapping instance.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::catalog::ControlType;
use crate::curve::{around_centre, from_start};
use crate::mapping::{Action, Binding, ButtonAction, ButtonMode, CommandBinding, Continuous, EncoderMode, Mapping, Neutral, When};
use crate::message::{InKind, InMsg, Msg, SysexIn};
use crate::sink::ControlSink;
use crate::state::{GridSize, MappingState, PathRef, Resolved};
use crate::value::ControlValue;

const CC14_WINDOW: Duration = Duration::from_millis(5);
const WRITTEN_MEMORY: Duration = Duration::from_secs(1);
const WRITTEN_CAP: usize = 64;
/// A `delta` encoder fires its command at most this often per input; sums in between are carried.
const COMMAND_RATE_HZ: f64 = 30.0;

/// A registry command a binding fired, for the host to run through the control executor as client
/// kind `hardware` named by `mapping`.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandFire {
    /// The mapping id (the client name).
    pub mapping: String,
    /// JSON pointer of the binding in the mapping file, e.g. `/inputs/12`.
    pub binding: String,
    pub command: String,
    /// The params to send. `mapping.focus` is already filled; `{"$from": "focus.deck" | "selection.tracks"
    /// | "selection.crate"}` values are left for the host to fill from UI state (no selection: do not run).
    pub params: Value,
}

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

/// What a press does later: a write (resolved at press time) or a command fire.
#[derive(Clone, Debug)]
enum Effect {
    Set(Resolved, ControlValue),
    Fire(CommandFire),
}

struct Press {
    binding: BindingRef,
    source: Source,
    /// Applied on a physical release and when the press is cancelled (the `false` of a momentary control,
    /// a `releaseValue`, a momentary command's release).
    undo: Vec<Effect>,
    /// Applied on a physical release only (`button: release`).
    on_release: Vec<Effect>,
    long_at: Option<Instant>,
    long_fired: bool,
    /// For a `longPress` binding: the short and the long target, both resolved at press time.
    targets: Option<(Resolved, Resolved)>,
}

#[derive(Default)]
struct DeltaSum {
    sum: f64,
    last: Option<Instant>,
}

/// Dispatches the messages of one device against one mapping instance.
pub struct Dispatcher {
    mapping: Arc<Mapping>,
    state: HashMap<String, ControlValue>,
    instance: MappingState,
    instance_changed: bool,
    /// Active layers with their activation order; the highest order wins a conflict.
    active: Vec<(usize, u64)>,
    activations: u64,
    presses: Vec<Press>,
    pairs: HashMap<(u8, u8), Pair>,
    pickups: HashMap<BindingRef, Pickup>,
    deltas: HashMap<BindingRef, DeltaSum>,
    cc14: Vec<InMsg>,
    fired: Vec<CommandFire>,
    booth: bool,
}

impl Dispatcher {
    /// `engine_grid` is the engine's pad grid (`hello.grid`), `None` when it has no `pad_grid`.
    pub fn new(mapping: Arc<Mapping>, engine_grid: Option<GridSize>) -> Self {
        let instance = MappingState::new(&mapping.state, engine_grid);
        Self::with_state(mapping, instance)
    }

    /// Starts from a kept instance state (the same device reconnecting).
    pub fn with_state(mapping: Arc<Mapping>, instance: MappingState) -> Self {
        let cc14 = mapping.binding_sets().flatten().filter(|b| b.on.kind == InKind::Cc14).map(|b| b.on.clone()).collect();
        let mut dispatcher = Self {
            mapping,
            state: HashMap::new(),
            instance,
            instance_changed: false,
            active: Vec::new(),
            activations: 0,
            presses: Vec::new(),
            pairs: HashMap::new(),
            pickups: HashMap::new(),
            deltas: HashMap::new(),
            cc14,
            fired: Vec::new(),
            booth: false,
        };
        dispatcher.rearm_pickups();
        dispatcher
    }

    /// Focus, pad modes and grid offsets of this instance.
    pub fn instance(&self) -> &MappingState {
        &self.instance
    }

    /// True once after the instance state changed (outputs re-send, the UI echoes it).
    pub fn take_instance_changed(&mut self) -> bool {
        std::mem::take(&mut self.instance_changed)
    }

    /// Commands fired since the last call, in order.
    pub fn take_fired(&mut self) -> Vec<CommandFire> {
        std::mem::take(&mut self.fired)
    }

    /// While the workspace is Booth, commands the registry does not offer in Booth do nothing.
    pub fn set_booth(&mut self, booth: bool) {
        self.booth = booth;
    }

    fn binding(&self, bref: BindingRef) -> &Binding {
        match bref.layer {
            Some(l) => &self.mapping.layers[l].inputs[bref.index],
            None => &self.mapping.inputs[bref.index],
        }
    }

    fn all_refs(&self) -> Vec<BindingRef> {
        let mut refs: Vec<BindingRef> = (0..self.mapping.inputs.len()).map(|index| BindingRef { layer: None, index }).collect();
        for (l, layer) in self.mapping.layers.iter().enumerate() {
            refs.extend((0..layer.inputs.len()).map(|index| BindingRef { layer: Some(l), index }));
        }
        refs
    }

    /// Engine paths whose published values this mapping reads: `toggle` and `pickup` targets, for every
    /// deck and grid cell an alias can reach.
    pub fn watched_paths(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for b in self.mapping.binding_sets().flatten() {
            match &b.action {
                Action::Continuous { path, c } if c.pickup.is_some() => paths.extend(path.reachable(&self.instance)),
                Action::Button { path, action, long } => {
                    if action.button == ButtonMode::Toggle {
                        paths.extend(path.reachable(&self.instance));
                    }
                    if let Some(l) = long.as_ref().filter(|l| l.action.button == ButtonMode::Toggle) {
                        paths.extend(l.path.reachable(&self.instance));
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
        for bref in self.all_refs() {
            let Action::Continuous { path: target, c } = &self.binding(bref).action else { continue };
            if c.pickup.is_none() || target.resolve(&self.instance) != Resolved::Engine(path.to_string()) {
                continue;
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
    }

    fn rearm_pickups(&mut self) {
        self.pickups.clear();
        for bref in self.all_refs() {
            if matches!(&self.binding(bref).action, Action::Continuous { c, .. } if c.pickup.is_some()) {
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

    /// Fires long presses, applies MSB-only cc14 values whose time has come and sends carried encoder
    /// command sums.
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
            if self.presses.get(i).is_some_and(|p| p.long_at.is_some_and(|at| at <= now) && !p.long_fired) {
                self.fire_long(i, sink);
            }
        }
        let pending: Vec<BindingRef> = self.deltas.keys().copied().collect();
        for bref in pending {
            self.flush_delta(now, bref);
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let pairs = self.pairs.values().filter(|p| p.waiting).filter_map(|p| p.msb.map(|(_, at)| at + CC14_WINDOW));
        let longs = self.presses.iter().filter(|p| !p.long_fired).filter_map(|p| p.long_at);
        let deltas = self.deltas.iter().filter(|(bref, d)| self.delta_amount(**bref, d.sum) != 0.0).filter_map(|(_, d)| d.last.map(|at| at + command_interval()));
        pairs.chain(longs).chain(deltas).min()
    }

    /// Releases everything this device holds: momentary controls get their `false` (or `releaseValue`),
    /// momentary commands their release, hold layers drop, pending long presses cancel. Engine state is
    /// left as it is.
    pub fn release_all(&mut self, sink: &mut dyn ControlSink) {
        for press in std::mem::take(&mut self.presses) {
            for effect in press.undo {
                self.apply(effect, sink);
            }
        }
        let mapping = Arc::clone(&self.mapping);
        self.active.retain(|(l, _)| mapping.layers[*l].latch);
        self.pairs.clear();
        self.deltas.clear();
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

    /// Whether a `when` condition holds now.
    fn live(&self, when: Option<&When>) -> bool {
        when.is_none_or(|w| self.instance.mode_of(w.deck).is_some_and(|m| w.modes.contains(&m)))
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
        if let Some(v) = binding.velocity.as_ref().filter(|_| s.edge != Edge::Release) {
            let u = v.curve.apply(f64::from(s.raw) / 127.0, 0.0, 0.5);
            self.write(&v.path.resolve(&self.instance), ControlValue::Number(v.range.0 + u * (v.range.1 - v.range.0)), sink);
        }
        match &binding.action {
            Action::Continuous { path, c } => self.continuous(now, bref, path, c, s.position, sink),
            Action::Relative { path, mode, sensitivity } => {
                let delta = decode_relative(*mode, s.raw) * sensitivity;
                if delta != 0.0 {
                    self.write(&path.resolve(&self.instance), ControlValue::Number(delta), sink);
                }
            }
            Action::Button { path, long, .. } if s.edge != Edge::Release => {
                let mut press = Press { binding: bref, source, undo: Vec::new(), on_release: Vec::new(), long_at: None, long_fired: false, targets: None };
                if let Some(l) = long {
                    press.long_at = Some(now + Duration::from_millis(l.ms));
                    press.targets = Some((path.resolve(&self.instance), l.path.resolve(&self.instance)));
                    self.presses.push(press);
                } else {
                    let Action::Button { action, .. } = &binding.action else { return };
                    self.press_writes(&path.resolve(&self.instance), action, &mut press, sink);
                    if s.edge == Edge::Pulse {
                        self.finish(press, sink);
                    } else if !press.undo.is_empty() || !press.on_release.is_empty() {
                        self.presses.push(press);
                    }
                }
            }
            Action::Button { .. } => {}
            Action::Command(cmd) => self.command(now, bref, binding, cmd, &s, source),
        }
    }

    /// The binding a message reaches: the most recent active layer that binds it, else the base set.
    /// Within that set the `when` variant live now wins; with none live the message does nothing.
    fn resolve(&self, msg: &Msg) -> Option<(BindingRef, Sample)> {
        let mut order: Vec<(usize, u64)> = self.active.clone();
        order.sort_by_key(|(_, o)| std::cmp::Reverse(*o));
        let sets = order.into_iter().map(|(l, _)| (Some(l), self.mapping.layers[l].inputs.as_slice())).chain(std::iter::once((None, self.mapping.inputs.as_slice())));
        for (layer, set) in sets {
            let mut hit = false;
            for (index, b) in set.iter().enumerate() {
                if let Some(s) = sample(&b.on, msg) {
                    hit = true;
                    if self.live(b.when.as_ref()) {
                        return Some((BindingRef { layer, index }, s));
                    }
                }
            }
            if hit {
                return None;
            }
        }
        None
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
        for press in std::mem::take(&mut self.presses) {
            for effect in press.undo {
                self.apply(effect, sink);
            }
        }
        self.rearm_pickups();
    }

    /// Completes the press this release belongs to. False when no held control matches.
    fn release(&mut self, source: Source, msg: &Msg, sink: &mut dyn ControlSink) -> bool {
        let Some(i) = self.presses.iter().position(|p| p.source == source && sample(&self.binding(p.binding).on, msg).is_some_and(|s| s.edge == Edge::Release)) else {
            return false;
        };
        let press = self.presses.remove(i);
        if let Some((target, _)) = press.targets.clone().filter(|_| !press.long_fired) {
            let mapping = Arc::clone(&self.mapping);
            let binding = match press.binding.layer {
                Some(l) => &mapping.layers[l].inputs[press.binding.index],
                None => &mapping.inputs[press.binding.index],
            };
            let Action::Button { action, .. } = &binding.action else { return true };
            let mut short = Press { long_at: None, undo: Vec::new(), on_release: Vec::new(), targets: None, ..press };
            self.press_writes(&target, action, &mut short, sink);
            self.finish(short, sink);
        } else {
            self.finish(press, sink);
        }
        true
    }

    fn finish(&mut self, press: Press, sink: &mut dyn ControlSink) {
        for effect in press.undo.into_iter().chain(press.on_release) {
            self.apply(effect, sink);
        }
    }

    fn apply(&mut self, effect: Effect, sink: &mut dyn ControlSink) {
        match effect {
            Effect::Set(target, value) => self.write(&target, value, sink),
            Effect::Fire(fire) => self.fired.push(fire),
        }
    }

    /// The one place writes leave the dispatcher: mapping state stays here, engine paths go to `sink`.
    fn write(&mut self, target: &Resolved, value: ControlValue, sink: &mut dyn ControlSink) {
        match target {
            Resolved::Inert => {}
            Resolved::Mapping(path) => {
                if self.instance.write(*path, &value) {
                    self.instance_changed = true;
                    self.after_instance_change(sink);
                }
            }
            Resolved::Engine(path) if path.starts_with("deck.") && path.ends_with(".jog.touch") => {}
            Resolved::Engine(path) if path == "clock.nudge" => {
                let beats = value.as_number().unwrap_or(0.0).clamp(-1.0, 1.0);
                if beats != 0.0 {
                    sink.control_set(path, ControlValue::Number(beats));
                }
            }
            Resolved::Engine(path) => sink.control_set(path, value),
        }
    }

    /// A pad mode or focus change acts like a layer change for the bindings it switches off: held
    /// presses get their release and pending long presses cancel. Pickup re-arms.
    fn after_instance_change(&mut self, sink: &mut dyn ControlSink) {
        let mut i = 0;
        while i < self.presses.len() {
            let when = self.binding(self.presses[i].binding).when.clone();
            if when.is_some() && !self.live(when.as_ref()) {
                let press = self.presses.remove(i);
                for effect in press.undo {
                    self.apply(effect, sink);
                }
            } else {
                i += 1;
            }
        }
        self.rearm_pickups();
    }

    fn fire_long(&mut self, index: usize, sink: &mut dyn ControlSink) {
        let mapping = Arc::clone(&self.mapping);
        let bref = self.presses[index].binding;
        let binding = match bref.layer {
            Some(l) => &mapping.layers[l].inputs[bref.index],
            None => &mapping.inputs[bref.index],
        };
        let Action::Button { long: Some(long), .. } = &binding.action else { return };
        let Some((_, target)) = self.presses[index].targets.clone() else { return };
        let (now_write, undo, on_release) = self.button_writes(&target, &long.action);
        let press = &mut self.presses[index];
        press.long_fired = true;
        press.undo = undo.into_iter().collect();
        press.on_release = on_release.into_iter().collect();
        if let Some(value) = now_write {
            self.write(&target, value, sink);
        }
    }

    fn press_writes(&mut self, target: &Resolved, action: &ButtonAction, press: &mut Press, sink: &mut dyn ControlSink) {
        let (now_write, undo, on_release) = self.button_writes(target, action);
        press.undo = undo.into_iter().collect();
        press.on_release = on_release.into_iter().collect();
        if let Some(value) = now_write {
            self.write(target, value, sink);
        }
    }

    /// What a press writes now, what undoes it, and what a release writes (`button` semantics). The
    /// target is resolved at press time, so focus or offset changes do not move the release.
    fn button_writes(&mut self, target: &Resolved, action: &ButtonAction) -> (Option<ControlValue>, Option<Effect>, Option<Effect>) {
        let pressed = action.value.clone().unwrap_or(ControlValue::Bool(true));
        match action.button {
            ButtonMode::Momentary => {
                let undo = match action.ty {
                    ControlType::Bool => Some(Effect::Set(target.clone(), invert(&pressed))),
                    _ => action.release_value.clone().map(|v| Effect::Set(target.clone(), v)),
                };
                (Some(pressed), undo, None)
            }
            ButtonMode::Press => (Some(pressed), None, None),
            ButtonMode::Release => (None, None, Some(Effect::Set(target.clone(), pressed))),
            ButtonMode::Toggle => {
                let Resolved::Engine(path) = target else { return (None, None, None) };
                let next = ControlValue::Bool(!matches!(self.state.get(path), Some(ControlValue::Bool(true))));
                self.state.insert(path.clone(), next.clone());
                (Some(next), None, None)
            }
        }
    }

    fn continuous(&mut self, now: Instant, bref: BindingRef, path: &PathRef, c: &Continuous, position: f64, sink: &mut dyn ControlSink) {
        let value = pipeline(c, position);
        let target = path.resolve(&self.instance);
        if let Some(threshold) = c.pickup {
            let Resolved::Engine(p) = &target else { return };
            let Some(engine) = self.state.get(p).and_then(ControlValue::as_number) else { return };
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
        self.write(&target, ControlValue::Number(value), sink);
    }

    /// `params` with `mapping.focus` filled in and, for a momentary command, `action`.
    fn params(&self, cmd: &CommandBinding, action: Option<&str>) -> Map<String, Value> {
        let mut params = cmd.params.clone();
        for value in params.values_mut() {
            if value.get("$from").and_then(Value::as_str) == Some("mapping.focus") {
                *value = self.instance.focus().map_or(Value::Null, |d| Value::from(d));
            }
        }
        if let Some(action) = action {
            params.insert("action".into(), Value::String(action.into()));
        }
        params
    }

    fn fire(&self, binding: &Binding, cmd: &CommandBinding, params: Map<String, Value>) -> Option<CommandFire> {
        if self.booth && !cmd.booth {
            return None;
        }
        Some(CommandFire { mapping: self.mapping.id.clone(), binding: binding.pointer.clone(), command: cmd.id.clone(), params: Value::Object(params) })
    }

    fn command(&mut self, now: Instant, bref: BindingRef, binding: &Binding, cmd: &CommandBinding, s: &Sample, source: Source) {
        if let Some(delta) = &cmd.delta {
            let ticks = decode_relative(delta.mode, s.raw);
            self.deltas.entry(bref).or_default().sum += ticks * delta.sensitivity * delta.step;
            self.flush_delta(now, bref);
            return;
        }
        if s.edge == Edge::Release {
            return;
        }
        if !cmd.momentary {
            let params = self.params(cmd, None);
            self.fired.extend(self.fire(binding, cmd, params));
            return;
        }
        let (press, release) = (self.params(cmd, Some("press")), self.params(cmd, Some("release")));
        let (Some(press), Some(release)) = (self.fire(binding, cmd, press), self.fire(binding, cmd, release)) else { return };
        self.fired.push(press);
        if s.edge == Edge::Pulse {
            self.fired.push(release);
        } else {
            self.presses.push(Press { binding: bref, source, undo: vec![Effect::Fire(release)], on_release: Vec::new(), long_at: None, long_fired: false, targets: None });
        }
    }

    /// The part of an encoder sum that can be sent now: whole units for an integer param.
    fn delta_amount(&self, bref: BindingRef, sum: f64) -> f64 {
        match &self.binding(bref).action {
            Action::Command(CommandBinding { delta: Some(d), .. }) if d.numeric.integer => sum.trunc(),
            _ => sum,
        }
    }

    /// Sends the carried sum of a `delta` encoder when its rate allows, clamped to the param's bounds.
    fn flush_delta(&mut self, now: Instant, bref: BindingRef) {
        let Some(d) = self.deltas.get(&bref) else { return };
        if d.last.is_some_and(|at| now.duration_since(at) < command_interval()) {
            return;
        }
        let amount = self.delta_amount(bref, d.sum);
        if amount == 0.0 {
            return;
        }
        if let Some(d) = self.deltas.get_mut(&bref) {
            d.sum -= amount;
            d.last = Some(now);
        }
        let mapping = Arc::clone(&self.mapping);
        let binding = match bref.layer {
            Some(l) => &mapping.layers[l].inputs[bref.index],
            None => &mapping.inputs[bref.index],
        };
        let Action::Command(cmd) = &binding.action else { return };
        let Some(delta) = &cmd.delta else { return };
        let value = amount.clamp(delta.numeric.min.unwrap_or(f64::MIN), delta.numeric.max.unwrap_or(f64::MAX));
        if value == 0.0 {
            return;
        }
        let mut params = self.params(cmd, None);
        params.insert(delta.param.clone(), if delta.numeric.integer { Value::from(value as i64) } else { Value::from(value) });
        self.fired.extend(self.fire(binding, cmd, params));
    }
}

fn command_interval() -> Duration {
    Duration::from_secs_f64(1.0 / COMMAND_RATE_HZ)
}

fn invert(value: &ControlValue) -> ControlValue {
    ControlValue::Bool(!matches!(value, ControlValue::Bool(true)))
}
