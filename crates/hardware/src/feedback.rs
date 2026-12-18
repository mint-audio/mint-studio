//! Turns published engine state and the instance's mapping state into LED, meter and display messages
//! for one mapping instance. Outputs that share a `to` (pad-mode variants) form one group: at most one
//! of them is live, and the group remembers what it last sent.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::mapping::{Blink, ColorEncoding, ColorSpec, Encoding, Mapping, Output, Paint, TextFormat};
use crate::message::OutMsg;
use crate::state::{MappingState, Resolved};
use crate::value::ControlValue;

const BEAT_PHASE: &str = "clock.beat.phase";
const CLOCK_BPM: &str = "clock.bpm";
/// How often host-timed blink reads `clock.beat.phase`: over 4 samples per beat at the catalog's
/// fastest tempo (400 bpm), so beat wraps are seen and flash does not alias. Sends stay capped by
/// `maxRateHz` and `blinkMaxHz`.
const BLINK_SAMPLE_HZ: u32 = 30;

type Messages = Vec<Vec<u8>>;

#[derive(Default)]
struct Slot {
    last: Option<Messages>,
    last_sent: Option<Instant>,
    pending: Option<(Messages, Duration)>,
}

struct Group {
    outputs: Vec<usize>,
    /// The output that was live last; its off value is sent once when no output is live any more.
    last_live: Option<usize>,
    slot: Slot,
}

/// The master clock as host-timed blink reads it.
#[derive(Default)]
struct Clock {
    phase: Option<f64>,
    bpm: Option<f64>,
    beats: u64,
}

impl Clock {
    fn on_phase(&mut self, phase: f64) {
        if self.phase.is_some_and(|p| phase < p - 0.5) {
            self.beats += 1;
        }
        self.phase = Some(phase);
    }

    /// Flash: the colour for the first half of each period and off for the second. The period is one
    /// beat, doubled until two sends per period fit in `max_hz`.
    fn flash_on(&self, max_hz: f64) -> bool {
        let Some(phase) = self.phase else { return true };
        let per_second = 2.0 * self.bpm.unwrap_or(120.0).max(1.0) / 60.0;
        let mut period = 1u64;
        while per_second / period as f64 > max_hz && period < 64 {
            period *= 2;
        }
        ((self.beats % period) as f64 + phase) / (period as f64) < 0.5
    }

    /// Pulse: brightness falls and rises over two beats (full on the first beat of each pair).
    fn pulse_level(&self) -> f64 {
        let Some(phase) = self.phase else { return 1.0 };
        let x = ((self.beats % 2) as f64 + phase) / 2.0;
        (1.0 - 2.0 * x).abs()
    }
}

pub struct OutputEngine {
    mapping: Arc<Mapping>,
    groups: Vec<Group>,
    by_path: HashMap<String, Vec<usize>>,
    blinking: Vec<usize>,
    paths: BTreeSet<String>,
    cache: HashMap<String, ControlValue>,
    clock: Clock,
}

fn host_blink(output: &Output) -> bool {
    let Encoding::Color(enc) = &output.encoding else { return false };
    enc.map.values().chain(enc.otherwise.iter()).any(|spec| match spec.blink {
        Some(Blink::Flash) => enc.native_flash.is_none(),
        Some(Blink::Pulse) => enc.native_pulse.is_none(),
        None => false,
    })
}

impl OutputEngine {
    /// `instance` gives the focus decks and grid sizes that decide which engine paths an output can read.
    pub fn new(mapping: Arc<Mapping>, instance: &MappingState) -> Self {
        let mut groups: Vec<Group> = Vec::new();
        // `when` variants on one message share a slot; any other output keeps its own, as in 1.0.
        for (i, o) in mapping.outputs.iter().enumerate() {
            let shared = |g: &&mut Group| o.when.is_some() && mapping.outputs[g.outputs[0]].when.is_some() && mapping.outputs[g.outputs[0]].to == o.to;
            match groups.iter_mut().find(shared) {
                Some(g) => g.outputs.push(i),
                None => groups.push(Group { outputs: vec![i], last_live: None, slot: Slot::default() }),
            }
        }
        let mut by_path: HashMap<String, Vec<usize>> = HashMap::new();
        let mut blinking = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            for &i in &group.outputs {
                for path in mapping.outputs[i].state.reachable(instance) {
                    let entry = by_path.entry(path).or_default();
                    if !entry.contains(&g) {
                        entry.push(g);
                    }
                }
            }
            if group.outputs.iter().any(|i| host_blink(&mapping.outputs[*i])) {
                blinking.push(g);
            }
        }
        let mut paths: BTreeSet<String> = by_path.keys().cloned().collect();
        if !blinking.is_empty() {
            paths.extend([BEAT_PHASE.to_string(), CLOCK_BPM.to_string()]);
        }
        Self { mapping, groups, by_path, blinking, paths, cache: HashMap::new(), clock: Clock::default() }
    }

    /// Engine paths to subscribe to.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.paths.iter().map(String::as_str)
    }

    /// The highest `maxRateHz` this mapping uses, or the default 30 when it has no outputs. With
    /// host-timed blink at least `BLINK_SAMPLE_HZ`, so the clock phase is read often enough whatever
    /// the outputs' send caps.
    pub fn rate_hz(&self) -> u32 {
        let sends = self.mapping.outputs.iter().map(|o| o.max_rate_hz).max().unwrap_or(30);
        if self.blinking.is_empty() {
            sends
        } else {
            sends.max(BLINK_SAMPLE_HZ)
        }
    }

    /// Applies published values. A snapshot sends at once; later changes honour each output's rate.
    pub fn apply(&mut self, now: Instant, changes: &[(String, ControlValue)], snapshot: bool, instance: &MappingState, out: &mut Vec<Vec<u8>>) {
        let mut touched: Vec<usize> = Vec::new();
        for (path, value) in changes {
            match (path.as_str(), value.as_number()) {
                (BEAT_PHASE, Some(phase)) => {
                    self.clock.on_phase(phase);
                    touched.extend(&self.blinking);
                }
                (CLOCK_BPM, Some(bpm)) => self.clock.bpm = Some(bpm),
                _ => {}
            }
            self.cache.insert(path.clone(), value.clone());
            touched.extend(self.by_path.get(path).into_iter().flatten());
        }
        touched.sort_unstable();
        touched.dedup();
        for g in touched {
            self.update(g, now, snapshot, instance, out);
        }
    }

    /// Re-sends every output whose bytes changed because focus, a pad mode or a grid offset changed (and
    /// on connect, for outputs of mapping state).
    pub fn refresh(&mut self, now: Instant, instance: &MappingState, out: &mut Vec<Vec<u8>>) {
        for g in 0..self.groups.len() {
            self.update(g, now, false, instance, out);
        }
    }

    /// Sends the latest value of every output whose rate limit has elapsed.
    pub fn flush(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        for group in &mut self.groups {
            let slot = &mut group.slot;
            let due = |interval: Duration| slot.last_sent.is_none_or(|at| now.duration_since(at) >= interval);
            if let Some((messages, _)) = slot.pending.take_if(|(_, interval)| due(*interval)) {
                out.extend(messages.iter().cloned());
                slot.last = Some(messages);
                slot.last_sent = Some(now);
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.groups.iter().filter_map(|g| g.slot.pending.as_ref().and_then(|(_, interval)| g.slot.last_sent.map(|at| at + *interval))).min()
    }

    fn update(&mut self, g: usize, now: Instant, force: bool, instance: &MappingState, out: &mut Vec<Vec<u8>>) {
        let live = self.groups[g].outputs.iter().copied().find(|i| {
            self.mapping.outputs[*i].when.as_ref().is_none_or(|w| instance.mode_of(w.deck).is_some_and(|m| w.modes.contains(&m)))
        });
        let (messages, interval) = match live {
            Some(i) => {
                self.groups[g].last_live = Some(i);
                let o = &self.mapping.outputs[i];
                let value = match o.state.resolve(instance) {
                    Resolved::Inert => None,
                    Resolved::Engine(p) => self.cache.get(&p).cloned(),
                    Resolved::Mapping(m) => instance.value(m),
                };
                let messages = match value {
                    Some(v) => self.encode(o, &v),
                    None if o.state.resolve(instance) == Resolved::Inert => off(o),
                    None => None,
                };
                (messages, self.interval(o))
            }
            None => match self.groups[g].last_live {
                Some(i) => (off(&self.mapping.outputs[i]), self.interval(&self.mapping.outputs[i])),
                None => (None, Duration::ZERO),
            },
        };
        let Some(messages) = messages else { return };
        let slot = &mut self.groups[g].slot;
        if slot.last.as_ref() == Some(&messages) {
            slot.pending = None;
        } else if force || slot.last_sent.is_none_or(|at| now.duration_since(at) >= interval) {
            out.extend(messages.iter().cloned());
            slot.last = Some(messages);
            slot.last_sent = Some(now);
            slot.pending = None;
        } else {
            slot.pending = Some((messages, interval));
        }
    }

    /// `maxRateHz`, and while the output can blink host-timed also `blinkMaxHz`.
    fn interval(&self, o: &Output) -> Duration {
        let mut hz = f64::from(o.max_rate_hz.max(1));
        if host_blink(o) {
            hz = hz.min(f64::from(self.mapping.blink_max_hz.max(1)));
        }
        Duration::from_secs_f64(1.0 / hz)
    }

    fn encode(&self, output: &Output, value: &ControlValue) -> Option<Messages> {
        let to = &output.to;
        let key = |v: &ControlValue| match v {
            ControlValue::Bool(b) => Some(if *b { "true".to_string() } else { "false".to_string() }),
            ControlValue::Text(t) => Some(t.clone()),
            ControlValue::Number(_) => None,
        };
        Some(match (&output.encoding, value) {
            (Encoding::Values { map, otherwise }, v) => vec![to.encode(*map.get(&key(v)?).or(otherwise.as_ref())?, &[])],
            (Encoding::Scale { input, output: range, curve }, ControlValue::Number(x)) => vec![to.encode(curve_scale(*curve, *input, *range, *x), &[])],
            (Encoding::Text { format, width }, v) => vec![to.encode(0, &format_text(*format, *width, v)?)],
            (Encoding::Color(enc), v) => {
                let spec = enc.map.get(&key(v)?).or(enc.otherwise.as_ref())?;
                self.paint_spec(to, enc, spec, f64::from(output.max_rate_hz.min(self.mapping.blink_max_hz).max(1)))
            }
            _ => return None,
        })
    }

    /// The messages for one colour: steady, device-timed blink, or the current step of host-timed blink.
    fn paint_spec(&self, to: &OutMsg, enc: &ColorEncoding, spec: &ColorSpec, max_hz: f64) -> Messages {
        match (spec.blink, enc.native_flash, enc.native_pulse) {
            (None, _, _) => vec![paint(to, spec.paint)],
            (Some(Blink::Flash), Some(ch), _) => vec![paint(to, enc.off), paint(&to.on_channel(ch), spec.paint)],
            (Some(Blink::Pulse), _, Some(ch)) => vec![paint(&to.on_channel(ch), spec.paint)],
            (Some(Blink::Pulse), _, None) if matches!(spec.paint, Paint::Rgb(_)) => {
                let Paint::Rgb(rgb) = spec.paint else { return vec![paint(to, spec.paint)] };
                let level = self.clock.pulse_level();
                vec![paint(to, Paint::Rgb(rgb.map(|c| (f64::from(c) * level).round() as u8)))]
            }
            (Some(_), _, _) => vec![paint(to, if self.clock.flash_on(max_hz) { spec.paint } else { enc.off })],
        }
    }
}

fn paint(to: &OutMsg, paint: Paint) -> Vec<u8> {
    match paint {
        Paint::Index(i) => to.encode(i, &[]),
        Paint::Rgb(rgb) => to.encode_rgb(rgb),
    }
}

/// The encoding's off value: palette `off`, the `false`/`otherwise` byte, or `scale.out[0]`.
fn off(output: &Output) -> Option<Messages> {
    let byte = match &output.encoding {
        Encoding::Values { map, otherwise } => *map.get("false").or(otherwise.as_ref())?,
        Encoding::Scale { output: range, .. } => range.0,
        Encoding::Text { .. } => return None,
        Encoding::Color(enc) => return Some(vec![paint(&output.to, enc.off)]),
    };
    Some(vec![output.to.encode(byte, &[])])
}

fn curve_scale(curve: crate::curve::Curve, input: (f64, f64), output: (u8, u8), x: f64) -> u8 {
    let t = ((x - input.0) / (input.1 - input.0)).clamp(0.0, 1.0);
    let v = f64::from(output.0) + curve.apply(t, 0.0, 0.5) * (f64::from(output.1) - f64::from(output.0));
    v.round().clamp(0.0, 127.0) as u8
}

fn format_text(format: TextFormat, width: usize, value: &ControlValue) -> Option<Vec<u8>> {
    let text = match (format, value) {
        (TextFormat::Decimal0, ControlValue::Number(n)) => format!("{n:.0}"),
        (TextFormat::Decimal1, ControlValue::Number(n)) => format!("{n:.1}"),
        (TextFormat::Decimal2, ControlValue::Number(n)) => format!("{n:.2}"),
        (TextFormat::Integer, ControlValue::Number(n)) => format!("{}", n.round() as i64),
        (TextFormat::Text, ControlValue::Text(t)) => t.clone(),
        _ => return None,
    };
    let ascii: Vec<u8> = text.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' }).collect();
    let mut padded = vec![b' '; width.saturating_sub(ascii.len())];
    padded.extend_from_slice(&ascii[ascii.len().saturating_sub(width)..]);
    Some(padded)
}
