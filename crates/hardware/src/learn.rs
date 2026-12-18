//! Learn mode: capture a control from live input, and write mappings back as plain files.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::catalog::Catalog;
use crate::mapping::{EncoderMode, LoadError, Mapping};
use crate::message::{InMsg, Msg};
use crate::state::PathRef;

/// Capture waits this long after the first message, then takes the control that moved most.
pub const CAPTURE_WINDOW: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq)]
pub enum Captured {
    Button { on: String },
    Continuous { on: String },
    /// A 7-bit encoder; `values` are the raw bytes seen, for [`infer_relative_mode`].
    Relative { on: String, values: Vec<u8> },
}

impl Captured {
    pub fn on(&self) -> &str {
        match self {
            Self::Button { on } | Self::Continuous { on } | Self::Relative { on, .. } => on,
        }
    }

    /// The `inputs` entry for `control`. A relative capture needs its `mode` (see [`infer_relative_mode`]).
    pub fn input_entry(&self, control: &str, mode: Option<EncoderMode>) -> Value {
        let mut entry = json!({ "on": self.on(), "control": control });
        if let (Self::Relative { .. }, Some(mode)) = (self, mode) {
            entry["mode"] = json!(mode_name(mode));
        }
        entry
    }
}

fn mode_name(mode: EncoderMode) -> &'static str {
    match mode {
        EncoderMode::Absolute => "absolute",
        EncoderMode::RelativeTwos => "relative-twos",
        EncoderMode::RelativeSigned => "relative-signed",
        EncoderMode::RelativeOffset => "relative-offset",
    }
}

#[derive(Default)]
struct Stat {
    first: usize,
    values: Vec<u8>,
    wide: Vec<u16>,
}

impl Stat {
    fn movement(&self, max: f64) -> f64 {
        let (lo, hi) = self.wide.iter().fold((u16::MAX, 0), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        f64::from(hi.saturating_sub(lo)) / max
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Note,
    Cc,
    PitchBend,
    Aftertouch,
    Program,
}

/// Captures the control the user moves, for one device.
#[derive(Default)]
pub struct Learner {
    started: Option<Instant>,
    seen: usize,
    stats: HashMap<(Kind, u8, u8), Stat>,
}

impl Learner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one raw message. Clock, active sensing, note-offs and sysex are ignored.
    pub fn feed(&mut self, now: Instant, bytes: &[u8]) {
        let (key, value, wide) = match Msg::decode(bytes) {
            Some(Msg::NoteOn { ch, n, vel }) if vel > 0 => ((Kind::Note, ch, n), vel, u16::from(vel)),
            Some(Msg::Cc { ch, n, v }) => ((Kind::Cc, ch, n), v, u16::from(v)),
            Some(Msg::PitchBend { ch, v }) => ((Kind::PitchBend, ch, 0), (v >> 7) as u8, v),
            Some(Msg::Aftertouch { ch, v }) => ((Kind::Aftertouch, ch, 0), v, u16::from(v)),
            Some(Msg::Program { ch, n }) => ((Kind::Program, ch, n), 127, 127),
            _ => return,
        };
        self.started.get_or_insert(now);
        let first = self.seen;
        self.seen += 1;
        let stat = self.stats.entry(key).or_insert_with(|| Stat { first, ..Stat::default() });
        stat.values.push(value);
        stat.wide.push(wide);
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.started.map(|at| at + CAPTURE_WINDOW)
    }

    /// The capture, once the window after the first message has elapsed.
    pub fn poll(&mut self, now: Instant) -> Option<Captured> {
        if self.next_deadline().is_none_or(|d| now < d) {
            return None;
        }
        let stats = std::mem::take(&mut self.stats);
        self.started = None;
        self.seen = 0;
        // CC n paired with CC n + 32 is one 14-bit control.
        let pairs: Vec<(u8, u8)> = stats.keys().filter(|(k, ch, n)| *k == Kind::Cc && *n < 32 && stats.contains_key(&(Kind::Cc, *ch, n + 32))).map(|(_, ch, n)| (*ch, *n)).collect();
        let mut best: Option<(f64, usize, Captured)> = None;
        for ((kind, ch, n), stat) in &stats {
            if *kind == Kind::Cc && *n >= 32 && pairs.contains(&(*ch, n - 32)) {
                continue;
            }
            let on = |kind: &str, number: Option<u8>| match number {
                Some(n) => format!("midi:{kind}:ch{}:0x{n:02X}", ch + 1),
                None => format!("midi:{kind}:ch{}", ch + 1),
            };
            let (score, captured) = match kind {
                Kind::Note => (1.0, Captured::Button { on: on("note", Some(*n)) }),
                Kind::Program => (1.0, Captured::Button { on: on("program", Some(*n)) }),
                Kind::PitchBend => (stat.movement(16383.0), Captured::Continuous { on: on("pitch-bend", None) }),
                Kind::Aftertouch => (stat.movement(127.0), Captured::Continuous { on: on("aftertouch", None) }),
                Kind::Cc if pairs.contains(&(*ch, *n)) => (stat.movement(127.0), Captured::Continuous { on: on("cc14", Some(*n)) }),
                Kind::Cc if looks_relative(&stat.values) => (0.5, Captured::Relative { on: on("cc", Some(*n)), values: stat.values.clone() }),
                Kind::Cc => (stat.movement(127.0), Captured::Continuous { on: on("cc", Some(*n)) }),
            };
            if best.as_ref().is_none_or(|(s, f, _)| score > *s || (score == *s && stat.first < *f)) {
                best = Some((score, stat.first, captured));
            }
        }
        best.map(|(_, _, c)| c)
    }
}

/// A stream that wraps at 0/127 or sits around 64 and has no mid-travel values is an encoder.
fn looks_relative(values: &[u8]) -> bool {
    values.len() >= 3 && values.iter().all(|v| *v <= 16 || (48..=80).contains(v) || *v >= 112) && values.iter().any(|v| *v >= 48)
}

/// Picks the encoder variant from raw values seen while the user turns it both ways; `None` when the
/// values do not tell the variants apart yet.
pub fn infer_relative_mode(values: &[u8]) -> Option<EncoderMode> {
    let any = |f: &dyn Fn(u8) -> bool| values.iter().any(|v| f(*v));
    let small = any(&|v| (1..=16).contains(&v));
    let high = any(&|v| v >= 112);
    let below = any(&|v| (48..=63).contains(&v));
    let above = any(&|v| (65..=80).contains(&v));
    if small && high {
        Some(EncoderMode::RelativeTwos)
    } else if below && above {
        Some(EncoderMode::RelativeOffset)
    } else if small && above && !high && !below {
        Some(EncoderMode::RelativeSigned)
    } else {
        None
    }
}

/// Steps note numbers on one channel so the user can confirm which one lights a control.
pub struct OutputProbe {
    channel: u8,
    note: u8,
}

impl OutputProbe {
    /// `channel` is 1-based.
    pub fn new(channel: u8) -> Self {
        Self { channel: channel.clamp(1, 16) - 1, note: 0 }
    }

    pub fn light(&self) -> Vec<u8> {
        vec![0x90 | self.channel, self.note, 127]
    }

    pub fn dark(&self) -> Vec<u8> {
        vec![0x90 | self.channel, self.note, 0]
    }

    /// Moves to the next note; false after note 127.
    pub fn step(&mut self) -> bool {
        if self.note == 127 {
            return false;
        }
        self.note += 1;
        true
    }

    pub fn message(&self) -> String {
        format!("midi:note-on:ch{}:0x{:02X}", self.channel + 1, self.note)
    }

    /// The `outputs` entry once the user confirmed the light.
    pub fn output_entry(&self, state: &str, true_false: Option<(u8, u8)>) -> Value {
        let (on, off) = true_false.unwrap_or((127, 0));
        json!({ "state": state, "to": self.message(), "values": { "true": on, "false": off } })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum AddOutcome {
    Added,
    /// `on` is already bound at this pointer; the caller asks to replace or cancel.
    Conflict { pointer: String },
}

/// Adds `entry` to `inputs` (or the layer `layer`) unless its `on` overlaps an existing binding that is
/// not a `when` variant of it (same deck, disjoint pad modes). An entry that needs format 1.1 (a
/// command, `when`, `velocity`, `releaseValue`, or a `deck.focused.*`, grid view or `mapping.*` path)
/// sets the copy's `schema` to 1.1.
pub fn add_input(doc: &mut Value, layer: Option<&str>, entry: Value) -> Result<AddOutcome, String> {
    let v1_1 = needs_1_1(&entry);
    let (set_ptr, set) = binding_set(doc, layer)?;
    let on = InMsg::parse(entry["on"].as_str().ok_or("entry has no on")?)?;
    for (i, existing) in set.iter().enumerate() {
        let overlaps = existing["on"].as_str().and_then(|t| InMsg::parse(t).ok()).is_some_and(|e| e.overlaps(&on));
        if overlaps && !when_variants(&existing["when"], &entry["when"]) {
            return Ok(AddOutcome::Conflict { pointer: format!("{set_ptr}/{i}") });
        }
    }
    set.push(entry);
    if v1_1 {
        doc["schema"] = json!(1.1);
    }
    Ok(AddOutcome::Added)
}

fn needs_1_1(entry: &Value) -> bool {
    let keys = ["command", "params", "delta", "releaseValue", "when", "velocity"];
    let path_1_1 = |p: &Value| p.as_str().is_some_and(|p| PathRef::parse(p).needs_1_1());
    keys.iter().any(|k| entry.get(k).is_some()) || path_1_1(&entry["control"]) || path_1_1(&entry["longPress"]["control"])
}

/// Two `when` objects on one deck selector with disjoint pad modes.
fn when_variants(a: &Value, b: &Value) -> bool {
    let modes = |w: &Value| -> Option<Vec<String>> {
        match &w["padMode"] {
            Value::String(m) => Some(vec![m.clone()]),
            Value::Array(ms) => Some(ms.iter().filter_map(|m| m.as_str().map(String::from)).collect()),
            _ => None,
        }
    };
    let deck = |w: &Value| w.get("deck").cloned().unwrap_or(json!("focused"));
    match (modes(a), modes(b)) {
        (Some(ma), Some(mb)) => deck(a) == deck(b) && !ma.iter().any(|m| mb.contains(m)),
        _ => false,
    }
}

/// Replaces the binding at `pointer` (as reported by [`AddOutcome::Conflict`]). Like [`add_input`], an
/// entry that needs format 1.1 sets the copy's `schema` to 1.1.
pub fn replace_input(doc: &mut Value, pointer: &str, entry: Value) -> Result<(), String> {
    let v1_1 = needs_1_1(&entry);
    *doc.pointer_mut(pointer).ok_or_else(|| format!("{pointer} does not exist"))? = entry;
    if v1_1 {
        doc["schema"] = json!(1.1);
    }
    Ok(())
}

fn binding_set<'a>(doc: &'a mut Value, layer: Option<&str>) -> Result<(String, &'a mut Vec<Value>), String> {
    let (ptr, array) = match layer {
        None => ("/inputs".to_string(), doc.get_mut("inputs")),
        Some(id) => {
            let index = doc["layers"].as_array().and_then(|l| l.iter().position(|x| x["id"] == id)).ok_or_else(|| format!("no layer {id:?}"))?;
            (format!("/layers/{index}/inputs"), doc.pointer_mut(&format!("/layers/{index}/inputs")))
        }
    };
    Ok((ptr, array.and_then(Value::as_array_mut).ok_or("no inputs array")?))
}

/// Learning on a shipped or plugin mapping forks it: new `id`, version `1.0.0`.
pub fn fork(doc: &mut Value, new_id: &str) {
    doc["id"] = json!(new_id);
    doc["version"] = json!("1.0.0");
}

#[derive(Debug)]
pub enum SaveError {
    Invalid(Vec<LoadError>),
    Io(std::io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(errors) => {
                write!(f, "mapping is invalid: ")?;
                errors.iter().enumerate().try_for_each(|(i, e)| write!(f, "{}{e}", if i > 0 { "; " } else { "" }))
            }
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<std::io::Error> for SaveError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Validates `doc`, then writes `<dir>/<id>.json` through a temp file in the same folder and a rename,
/// so a crash never leaves a half-written mapping.
pub fn save_user_copy(dir: &Path, doc: &Value, catalog: &Catalog) -> Result<PathBuf, SaveError> {
    let text = serde_json::to_string_pretty(doc).map_err(|e| SaveError::Invalid(vec![LoadError { pointer: String::new(), reason: e.to_string() }]))? + "\n";
    let mapping = Mapping::load(&text, catalog).map_err(SaveError::Invalid)?;
    fs::create_dir_all(dir)?;
    let target = dir.join(format!("{}.json", mapping.id));
    let temp = dir.join(format!(".{}.json.tmp", mapping.id));
    let mut file = fs::File::create(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, &target).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })?;
    Ok(target)
}
