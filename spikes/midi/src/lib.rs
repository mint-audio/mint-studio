//! Spike: MIDI message decoding, declarative mapping dispatch, learn mode, hot-plug diffing.
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Msg {
    NoteOn { ch: u8, note: u8, vel: u8 },
    NoteOff { ch: u8, note: u8 },
    Cc { ch: u8, cc: u8, val: u8 },
    /// 14-bit CC assembled from MSB (cc 0-31) and LSB (cc+32).
    Cc14 { ch: u8, cc: u8, val: u16 },
    PitchBend { ch: u8, val: u16 },
    Clock,
    Start,
    Stop,
    Continue,
}

/// Stateful decoder: raw bytes in, `Msg` out. Pairs 14-bit CCs (MSB then LSB).
#[derive(Default)]
pub struct Decoder {
    msb: HashMap<(u8, u8), u8>,
}

impl Decoder {
    pub fn decode(&mut self, b: &[u8]) -> Vec<Msg> {
        let Some(&s) = b.first() else { return vec![] };
        let ch = s & 0x0F;
        match (s & 0xF0, b.len()) {
            (0x90, 3) if b[2] > 0 => vec![Msg::NoteOn { ch, note: b[1], vel: b[2] }],
            (0x90, 3) | (0x80, 3) => vec![Msg::NoteOff { ch, note: b[1] }],
            (0xE0, 3) => vec![Msg::PitchBend { ch, val: (b[1] as u16) | ((b[2] as u16) << 7) }],
            (0xB0, 3) => {
                let (cc, val) = (b[1], b[2]);
                let mut out = vec![Msg::Cc { ch, cc, val }];
                if cc < 32 {
                    self.msb.insert((ch, cc), val);
                } else if cc < 64 {
                    if let Some(&m) = self.msb.get(&(ch, cc - 32)) {
                        out.push(Msg::Cc14 { ch, cc: cc - 32, val: ((m as u16) << 7) | val as u16 });
                    }
                }
                out
            }
            _ => match s {
                0xF8 => vec![Msg::Clock],
                0xFA => vec![Msg::Start],
                0xFB => vec![Msg::Continue],
                0xFC => vec![Msg::Stop],
                _ => vec![],
            },
        }
    }
}

/// Turns 24ppqn clock ticks into BPM from tick timestamps (microseconds).
#[derive(Default)]
pub struct ClockTracker {
    last: Option<u64>,
    avg_us: f64,
}
impl ClockTracker {
    pub fn tick(&mut self, t_us: u64) -> Option<f64> {
        if let Some(l) = self.last {
            let d = (t_us - l) as f64;
            self.avg_us = if self.avg_us == 0.0 { d } else { self.avg_us * 0.9 + d * 0.1 };
        }
        self.last = Some(t_us);
        (self.avg_us > 0.0).then(|| 60e6 / (self.avg_us * 24.0))
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct Mapping {
    pub schema: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub r#match: MatchSpec,
    pub inputs: Vec<Input>,
}
#[derive(Debug, Deserialize, Clone, Default)]
pub struct MatchSpec {
    pub midi: Option<MidiMatch>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct MidiMatch {
    pub name: String,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Input {
    pub on: String,
    pub r#do: String,
    #[serde(default)]
    pub args: Value,
    pub scale: Option<Scale>,
    pub mode: Option<String>,
    pub shift: Option<String>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Scale {
    pub range: [f64; 2],
    pub curve: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub name: String,
    pub args: Value,
    pub value: Option<f64>,
}

/// Key is `<kind>:<ch>:<number>`; pitch-bend uses number 0. Returns the key and the raw value.
fn key_of(m: &Msg) -> Option<(String, f64)> {
    Some(match *m {
        Msg::NoteOn { ch, note, vel } => (format!("note-on:{}:{}", ch, note), vel as f64 / 127.0),
        Msg::NoteOff { ch, note } => (format!("note-off:{}:{}", ch, note), 0.0),
        Msg::Cc { ch, cc, val } => (format!("cc:{}:{}", ch, cc), val as f64),
        Msg::Cc14 { ch, cc, val } => (format!("cc14:{}:{}", ch, cc), val as f64 / 16383.0),
        Msg::PitchBend { ch, val } => (format!("pitch-bend:{}:0", ch), val as f64 / 16383.0),
        _ => return None,
    })
}

/// Parse `midi:<kind>:ch<1-16>[:<number>]` into the canonical key (0-based channel).
pub fn parse_on(s: &str) -> Result<String, String> {
    let p: Vec<&str> = s.split(':').collect();
    if p.len() < 3 || p[0] != "midi" {
        return Err(format!("bad `on` {s:?}"));
    }
    let ch: u8 = p[2]
        .strip_prefix("ch")
        .and_then(|c| c.parse().ok())
        .filter(|c| (1..=16).contains(c))
        .ok_or(format!("bad channel in {s:?}"))?;
    let num: u8 = match p.get(3) {
        Some(n) => match n.strip_prefix("0x") {
            Some(h) => u8::from_str_radix(h, 16),
            None => n.parse(),
        }
        .map_err(|_| format!("bad number in {s:?}"))?,
        None => 0,
    };
    match p[1] {
        "note-on" | "note-off" | "cc" | "cc14" | "pitch-bend" => Ok(format!("{}:{}:{}", p[1], ch - 1, num)),
        k => Err(format!("unknown kind {k:?} in {s:?}")),
    }
}

/// Inverse of `parse_on`, used by learn mode to write an `on` string.
pub fn on_string(m: &Msg) -> Option<String> {
    let (k, _) = key_of(m)?;
    let p: Vec<&str> = k.split(':').collect();
    let ch: u8 = p[1].parse().ok()?;
    Some(if p[0] == "pitch-bend" {
        format!("midi:pitch-bend:ch{}", ch + 1)
    } else {
        format!("midi:{}:ch{}:0x{:02X}", p[0], ch + 1, p[2].parse::<u8>().ok()?)
    })
}

pub struct Dispatcher {
    table: HashMap<String, Input>,
    pub shift: bool,
    learn: bool,
    pub learned: Option<Msg>,
}

impl Dispatcher {
    /// Validates everything up front: a failing mapping is rejected with the failing path, never half-applied.
    pub fn new(m: &Mapping) -> Result<Self, String> {
        if m.schema != 1 {
            return Err("schema: unsupported".into());
        }
        let mut table = HashMap::new();
        for (i, inp) in m.inputs.iter().enumerate() {
            let k = parse_on(&inp.on).map_err(|e| format!("inputs[{i}].on: {e}"))?;
            if let Some(mode) = &inp.mode {
                if !["absolute", "relative-twos", "relative-binary", "relative-signed"].contains(&mode.as_str()) {
                    return Err(format!("inputs[{i}].mode: unknown {mode:?}"));
                }
            }
            if let Some(c) = inp.scale.as_ref().and_then(|s| s.curve.as_deref()) {
                if !["linear", "log", "detent"].contains(&c) {
                    return Err(format!("inputs[{i}].scale.curve: unknown {c:?}"));
                }
            }
            if table.insert(k, inp.clone()).is_some() {
                return Err(format!("inputs[{i}].on: duplicate {:?}", inp.on));
            }
        }
        Ok(Self { table, shift: false, learn: false, learned: None })
    }

    pub fn start_learn(&mut self) {
        self.learn = true;
        self.learned = None;
    }
    pub fn learning(&self) -> bool {
        self.learn
    }

    pub fn dispatch(&mut self, m: &Msg) -> Option<Command> {
        if self.learn {
            // Raw 7-bit CC is captured; its Cc14 companion is ignored by the first-hit rule.
            if key_of(m).is_some() && !matches!(m, Msg::NoteOff { .. }) {
                self.learned = Some(*m);
                self.learn = false;
            }
            return None;
        }
        let (k, raw) = key_of(m)?;
        let inp = self.table.get(&k)?;
        let name = if self.shift { inp.shift.clone().unwrap_or_else(|| inp.r#do.clone()) } else { inp.r#do.clone() };
        let value = match inp.mode.as_deref() {
            Some("relative-twos") => Some(if raw >= 64.0 { raw - 128.0 } else { raw }),
            Some("relative-binary") => Some(if raw >= 64.0 { -(raw - 64.0) } else { raw }),
            Some("relative-signed") => Some(if raw >= 64.0 { 64.0 - raw } else { raw }),
            _ => match m {
                Msg::Cc { .. } => Some(scale(raw / 127.0, inp.scale.as_ref())),
                Msg::Cc14 { .. } | Msg::PitchBend { .. } => Some(scale(raw, inp.scale.as_ref())),
                _ => None,
            },
        };
        Some(Command { name, args: inp.args.clone(), value })
    }
}

fn scale(n: f64, s: Option<&Scale>) -> f64 {
    let Some(s) = s else { return n };
    let c = match s.curve.as_deref() {
        Some("log") => n * n,
        Some("detent") if (n - 0.5).abs() < 0.02 => 0.5,
        _ => n,
    };
    s.range[0] + c * (s.range[1] - s.range[0])
}

pub fn load_mapping(json: &str) -> Result<Mapping, String> {
    serde_json::from_str(json).map_err(|e| format!("{e} (line {}, col {})", e.line(), e.column()))
}

pub fn mapping_matches(m: &Mapping, port: &str) -> bool {
    m.r#match.midi.as_ref().map_or(false, |x| Regex::new(&x.name).map_or(false, |r| r.is_match(port)))
}

#[derive(Debug, PartialEq)]
pub enum PortEvent {
    Added(String),
    Removed(String),
}

/// midir has no hot-plug notifications; callers poll the port list and diff it here.
#[derive(Default)]
pub struct PortWatcher {
    known: BTreeSet<String>,
}
impl PortWatcher {
    pub fn diff(&mut self, now: Vec<String>) -> Vec<PortEvent> {
        let now: BTreeSet<String> = now.into_iter().collect();
        let mut ev: Vec<_> = now.difference(&self.known).cloned().map(PortEvent::Added).collect();
        ev.extend(self.known.difference(&now).cloned().map(PortEvent::Removed));
        self.known = now;
        ev
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const EX: &str = include_str!("../example-2ch.json");

    fn disp() -> Dispatcher {
        Dispatcher::new(&load_mapping(EX).unwrap()).unwrap()
    }

    #[test]
    fn parses_example_and_matches_port() {
        let m = load_mapping(EX).unwrap();
        assert!(mapping_matches(&m, "Example DJ Controller MIDI 1"));
        assert!(!mapping_matches(&m, "Other"));
    }

    #[test]
    fn note_and_cc_scale() {
        let mut d = disp();
        let mut dec = Decoder::default();
        let c = d.dispatch(&dec.decode(&[0x90, 0x0B, 100])[0]).unwrap();
        assert_eq!(c.name, "deck.play");
        let c = d.dispatch(&dec.decode(&[0xB0, 0x1F, 127])[0]).unwrap();
        assert!((c.value.unwrap() - 1.5).abs() < 1e-9);
    }

    #[test]
    fn cc14_and_pitch_bend() {
        let mut d = disp();
        let mut dec = Decoder::default();
        dec.decode(&[0xB0, 0x07, 0x7F]);
        let out = dec.decode(&[0xB0, 0x27, 0x7F]);
        assert_eq!(out[1], Msg::Cc14 { ch: 0, cc: 7, val: 16383 });
        assert!((d.dispatch(&out[1]).unwrap().value.unwrap() - 1.0).abs() < 1e-9);
        let pb = dec.decode(&[0xE0, 0x00, 0x00]);
        assert!((d.dispatch(&pb[0]).unwrap().value.unwrap() + 0.08).abs() < 1e-9);
    }

    #[test]
    fn relative_modes() {
        let mut d = disp();
        let mut dec = Decoder::default();
        let mut v = |cc: u8, val: u8| d.dispatch(&dec.decode(&[0xB0, cc, val])[0]).unwrap().value.unwrap();
        assert_eq!(v(0x21, 0x7F), -1.0);
        assert_eq!(v(0x21, 3), 3.0);
        assert_eq!(v(0x22, 0x41), -1.0);
        assert_eq!(v(0x23, 0x41), -1.0);
    }

    #[test]
    fn shift_layer() {
        let mut d = disp();
        d.shift = true;
        assert_eq!(d.dispatch(&Msg::NoteOn { ch: 0, note: 0x40, vel: 1 }).unwrap().name, "deck.hotcue.clear");
    }

    #[test]
    fn learn_records_next_message() {
        let mut d = disp();
        d.start_learn();
        assert!(d.dispatch(&Msg::Clock).is_none());
        assert!(d.learning());
        assert!(d.dispatch(&Msg::Cc { ch: 2, cc: 0x10, val: 5 }).is_none());
        assert_eq!(on_string(&d.learned.unwrap()).unwrap(), "midi:cc:ch3:0x10");
        assert!(!d.learning());
    }

    #[test]
    fn invalid_mapping_reports_path() {
        let bad = EX.replace("midi:cc:ch1:0x21", "midi:cc:ch99:0x21");
        let e = Dispatcher::new(&load_mapping(&bad).unwrap()).err().unwrap();
        assert!(e.starts_with("inputs[3].on"), "{e}");
    }

    #[test]
    fn watcher_diffs() {
        let mut w = PortWatcher::default();
        assert_eq!(w.diff(vec!["A".into()]), vec![PortEvent::Added("A".into())]);
        assert_eq!(w.diff(vec![]), vec![PortEvent::Removed("A".into())]);
    }

    #[test]
    fn clock_bpm() {
        let mut c = ClockTracker::default();
        let mut bpm = 0.0;
        for i in 0..48u64 {
            bpm = c.tick(i * 20_833).unwrap_or(0.0);
        }
        assert!((bpm - 120.0).abs() < 0.1, "{bpm}");
    }
}
