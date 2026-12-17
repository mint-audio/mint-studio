//! Turns published engine state into LED, meter and display messages for one mapping instance.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::mapping::{Encoding, Mapping, Output, TextFormat};
use crate::value::ControlValue;

struct Slot {
    interval: Duration,
    last_bytes: Option<Vec<u8>>,
    last_sent: Option<Instant>,
    pending: Option<Vec<u8>>,
}

pub struct OutputEngine {
    mapping: Arc<Mapping>,
    by_path: HashMap<String, Vec<usize>>,
    slots: Vec<Slot>,
}

impl OutputEngine {
    pub fn new(mapping: Arc<Mapping>) -> Self {
        let mut by_path: HashMap<String, Vec<usize>> = HashMap::new();
        let mut slots = Vec::new();
        for (i, o) in mapping.outputs.iter().enumerate() {
            by_path.entry(o.state.clone()).or_default().push(i);
            slots.push(Slot { interval: Duration::from_secs_f64(1.0 / f64::from(o.max_rate_hz.max(1))), last_bytes: None, last_sent: None, pending: None });
        }
        Self { mapping, by_path, slots }
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.by_path.keys().map(String::as_str)
    }

    /// The highest `maxRateHz` this mapping uses, or the default 30 when it has no outputs.
    pub fn rate_hz(&self) -> u32 {
        self.mapping.outputs.iter().map(|o| o.max_rate_hz).max().unwrap_or(30)
    }

    /// Applies published values. A snapshot sends at once; later changes honour each output's rate.
    pub fn apply(&mut self, now: Instant, changes: &[(String, ControlValue)], snapshot: bool, out: &mut Vec<Vec<u8>>) {
        for (path, value) in changes {
            for &i in self.by_path.get(path).into_iter().flatten() {
                let Some(bytes) = encode(&self.mapping.outputs[i], value) else { continue };
                let slot = &mut self.slots[i];
                if slot.last_bytes.as_ref() == Some(&bytes) {
                    slot.pending = None;
                } else if snapshot || slot.last_sent.is_none_or(|at| now.duration_since(at) >= slot.interval) {
                    slot.last_bytes = Some(bytes.clone());
                    slot.last_sent = Some(now);
                    slot.pending = None;
                    out.push(bytes);
                } else {
                    slot.pending = Some(bytes);
                }
            }
        }
    }

    /// Sends the latest value of every output whose rate limit has elapsed.
    pub fn flush(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        for slot in &mut self.slots {
            let due = slot.last_sent.is_none_or(|at| now.duration_since(at) >= slot.interval);
            if let Some(bytes) = slot.pending.take_if(|_| due) {
                slot.last_bytes = Some(bytes.clone());
                slot.last_sent = Some(now);
                out.push(bytes);
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.slots.iter().filter(|s| s.pending.is_some()).filter_map(|s| s.last_sent.map(|at| at + s.interval)).min()
    }
}

fn curve_scale(curve: crate::curve::Curve, input: (f64, f64), output: (u8, u8), x: f64) -> u8 {
    let t = ((x - input.0) / (input.1 - input.0)).clamp(0.0, 1.0);
    let v = f64::from(output.0) + curve.apply(t, 0.0, 0.5) * (f64::from(output.1) - f64::from(output.0));
    v.round().clamp(0.0, 127.0) as u8
}

fn encode(output: &Output, value: &ControlValue) -> Option<Vec<u8>> {
    let (byte, text): (u8, Vec<u8>) = match (&output.encoding, value) {
        (Encoding::Values(map), ControlValue::Bool(b)) => (*map.get(if *b { "true" } else { "false" })?, Vec::new()),
        (Encoding::Values(map), ControlValue::Text(t)) => (*map.get(t)?, Vec::new()),
        (Encoding::Scale { input, output: out, curve }, ControlValue::Number(x)) => (curve_scale(*curve, *input, *out, *x), Vec::new()),
        (Encoding::Text { format, width }, value) => (0, format_text(*format, *width, value)?),
        _ => return None,
    };
    Some(output.to.encode(byte, &text))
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
