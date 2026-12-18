//! The master clock (docs/engine-protocol.md, Master clock): a tempo and a beat and bar counter that is not a deck,
//! derived from the engine's sample counter. The audio callback owns it and moves it one 64-frame block at a time; the
//! control side reads what the callback publishes through a sequence lock and never writes it.
//!
//! Within a block the clock is linear: `beat(frame) = anchor_beat + slope × (frame − anchor_frame)`, which is what lets
//! a pad start and a clock-keyed command fire on the exact frame where the clock reaches their beat.
use crate::protocol::{Quantize, RampCurve};
use crate::render::BLOCK;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};

/// The clock's tempo at start, and its bar.
pub const START_BPM: f64 = 120.0;
pub const START_BEATS_PER_BAR: u8 = 4;
/// A nudge runs the clock this much faster or slower until it is consumed.
const NUDGE_SPEED: f64 = 0.04;
/// Differences of the master deck's phase up to this many beats are followed without a jump; they come from the
/// deck's own 64-frame blocks not lining up with the engine's.
const TRACKING: f64 = 0.02;
/// How far a computed beat may sit below a boundary and still count as on it.
const EPSILON: f64 = 1e-7;

/// When a scheduled command fires: an engine frame, a beat of the clock or the start of a bar of the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Frame(u64),
    Beat(f64),
    Bar(u64),
}

/// What the callback reads of the master deck at the start of a block.
#[derive(Clone, Copy, Debug)]
pub struct Follow {
    pub deck: usize,
    /// The deck's beat at the block's start, and where it will be at its end.
    pub beat: f64,
    pub next: f64,
    /// The grid's downbeat index and its bar.
    pub downbeat: f64,
    pub beats_per_bar: u8,
}

struct Ramp {
    from: f64,
    to: f64,
    frames: f64,
    curve: RampCurve,
    start: u64,
}

pub struct Clock {
    rate: f64,
    /// The tempo the clock reports; a nudge runs the clock faster or slower than this without changing it.
    pub bpm: f64,
    anchor_frame: u64,
    anchor_beat: f64,
    /// Beats per frame in the current block.
    slope: f64,
    pub bar: u64,
    bar_start: f64,
    pub beats_per_bar: u8,
    pending_bar: Option<u8>,
    pub internal: bool,
    pub pinned: Option<usize>,
    pub master: Option<usize>,
    /// The deck the clock followed in the last block, if it followed one.
    followed: Option<usize>,
    pub epoch: u64,
    ramp: Option<Ramp>,
    nudge: f64,
}

/// `value` wrapped into `[-period / 2, period / 2)`.
fn wrapped(value: f64, period: f64) -> f64 {
    (value + period / 2.0).rem_euclid(period) - period / 2.0
}

impl Clock {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f64;
        Self {
            rate,
            bpm: START_BPM,
            anchor_frame: 0,
            anchor_beat: 0.0,
            slope: START_BPM / (60.0 * rate),
            bar: 0,
            bar_start: 0.0,
            beats_per_bar: START_BEATS_PER_BAR,
            pending_bar: None,
            internal: false,
            pinned: None,
            master: None,
            followed: None,
            epoch: 0,
            ramp: None,
            nudge: 0.0,
        }
    }

    /// A new sample rate keeps the tempo and the phase.
    pub fn set_rate(&mut self, rate: u32, frame: u64) {
        self.reanchor(frame);
        self.rate = rate as f64;
        self.slope = self.bpm / (60.0 * self.rate);
    }

    /// The clock's beat at an engine frame of the current block.
    pub fn beat_at(&self, frame: u64) -> f64 {
        self.anchor_beat + self.slope * (frame as f64 - self.anchor_frame as f64)
    }

    /// Beats per frame in the current block.
    pub fn slope(&self) -> f64 {
        self.slope
    }

    fn reanchor(&mut self, frame: u64) {
        self.anchor_beat = self.beat_at(frame);
        self.anchor_frame = frame;
    }

    /// Counts the bars that have started by `beat`; a waiting `beats_per_bar` change takes effect at the first.
    fn roll_bars(&mut self, beat: f64) {
        while beat - self.bar_start >= self.beats_per_bar as f64 - EPSILON {
            self.bar_start += self.beats_per_bar as f64;
            self.bar += 1;
            if let Some(next) = self.pending_bar.take() {
                self.beats_per_bar = next;
            }
        }
        while beat < self.bar_start - EPSILON && self.bar > 0 {
            self.bar -= 1;
            self.bar_start -= self.beats_per_bar as f64;
        }
    }

    /// Moves the counters by `delta` beats at `frame` (a phase jump): the epoch bumps.
    fn jump(&mut self, frame: u64, delta: f64) {
        self.reanchor(frame);
        let mut delta = delta;
        if self.anchor_beat + delta < 0.0 {
            // The clock never counts below zero; the same phase a bar later does.
            delta += self.beats_per_bar as f64;
        }
        self.anchor_beat += delta;
        self.epoch += 1;
        self.roll_bars(self.anchor_beat);
    }

    /// Starts the block at `frame`: follows the master deck when there is one to follow, else runs free on its own
    /// tempo, ramp and nudge. Returns the beats the counters jumped by (0 without a jump).
    pub fn tick(&mut self, frame: u64, follow: Option<Follow>) -> f64 {
        self.reanchor(frame);
        self.roll_bars(self.anchor_beat);
        let followed = std::mem::replace(&mut self.followed, follow.map(|f| f.deck));
        let Some(f) = follow else {
            self.run_free(frame);
            return 0.0;
        };
        let per_frame = (f.next - f.beat) / BLOCK as f64;
        self.bpm = (per_frame * 60.0 * self.rate).clamp(20.0, 400.0);
        self.slope = self.bpm / (60.0 * self.rate);
        self.ramp = None;
        self.nudge = 0.0;
        let adopting = followed != Some(f.deck);
        if adopting {
            // A new master brings its bar at once.
            self.beats_per_bar = f.beats_per_bar;
            self.pending_bar = None;
        } else if f.beats_per_bar != self.beats_per_bar {
            self.pending_bar = Some(f.beats_per_bar);
        }
        let current = self.anchor_beat - self.bar_start;
        let delta = if self.pending_bar.is_some() {
            // Until the new bar takes effect only the beat fraction can be matched.
            wrapped((f.beat - f.downbeat) - current, 1.0)
        } else {
            let per_bar = self.beats_per_bar as f64;
            wrapped((f.beat - f.downbeat).rem_euclid(per_bar) - current, per_bar)
        };
        if adopting || delta.abs() > TRACKING {
            self.jump(frame, delta);
            return delta;
        }
        self.anchor_beat += delta;
        self.roll_bars(self.anchor_beat);
        0.0
    }

    fn run_free(&mut self, frame: u64) {
        if let Some(ramp) = &self.ramp {
            let elapsed = frame.saturating_sub(ramp.start) as f64;
            if elapsed >= ramp.frames {
                self.bpm = ramp.to;
                self.ramp = None;
            } else {
                let t = ((elapsed + BLOCK as f64 / 2.0) / ramp.frames).clamp(0.0, 1.0);
                let shaped = match ramp.curve {
                    RampCurve::Linear => t,
                    RampCurve::Smooth => t * t * (3.0 - 2.0 * t),
                };
                self.bpm = ramp.from + (ramp.to - ramp.from) * shaped;
            }
        }
        let base = self.bpm / (60.0 * self.rate);
        let step = base * NUDGE_SPEED * BLOCK as f64;
        let extra = self.nudge.clamp(-step, step);
        self.nudge -= extra;
        self.slope = base + extra / BLOCK as f64;
    }

    /// `clock.set_tempo`: a new tempo, at once or by a ramp from the current one, and a bar that starts with the next.
    pub fn set_tempo(&mut self, frame: u64, bpm: Option<f64>, beats_per_bar: Option<u8>, ramp: Option<(u64, RampCurve)>) {
        if let Some(bpm) = bpm {
            match ramp {
                Some((frames, curve)) => self.ramp = Some(Ramp { from: self.bpm, to: bpm, frames: frames as f64, curve, start: frame - frame % BLOCK as u64 }),
                None => {
                    self.ramp = None;
                    self.bpm = bpm;
                    if self.followed.is_none() {
                        self.reanchor(frame);
                        self.slope = bpm / (60.0 * self.rate);
                    }
                }
            }
        }
        if let Some(per_bar) = beats_per_bar.filter(|per_bar| *per_bar != self.beats_per_bar) {
            self.pending_bar = Some(per_bar);
        }
    }

    /// `clock.tap`: the tempo of the taps, with a beat on the tap at engine frame `at` (at or before `frame`).
    pub fn tap(&mut self, frame: u64, bpm: f64, at: u64) {
        self.reanchor(frame);
        let then = self.anchor_beat - self.slope * frame.saturating_sub(at) as f64;
        self.ramp = None;
        self.nudge = 0.0;
        self.bpm = bpm;
        self.slope = bpm / (60.0 * self.rate);
        let now = then.round() + self.slope * frame.saturating_sub(at) as f64;
        self.jump(frame, now - self.anchor_beat);
    }

    pub fn nudge(&mut self, beats: f64) {
        self.nudge += beats;
    }

    /// `clock.source`: internal keeps the tempo and the phase; deck adopts the master deck's at the next block.
    pub fn set_source(&mut self, internal: bool, pinned: Option<usize>) {
        self.internal = internal;
        self.pinned = pinned;
        self.followed = None;
        if !internal {
            self.ramp = None;
            self.nudge = 0.0;
        }
        self.epoch += 1;
    }

    /// The beat at which bar `bar` starts, as the bars are counted now.
    pub fn bar_beat_of(&self, bar: u64) -> Option<f64> {
        bar_start_beat(self.bar_start, self.bar, self.beats_per_bar, self.pending_bar, bar)
    }

    /// The first boundary of `quantize` at or after `beat`, as a clock beat; `None` for `off`.
    pub fn boundary(&self, beat: f64, quantize: Quantize) -> Option<f64> {
        let every = match quantize {
            Quantize::Off => return None,
            Quantize::Beat => return Some((beat - EPSILON).ceil().max(0.0)),
            Quantize::Bar => 1,
            Quantize::TwoBars => 2,
            Quantize::FourBars => 4,
        };
        let (mut start, mut index, mut per_bar, mut pending) = (self.bar_start, self.bar, self.beats_per_bar, self.pending_bar);
        loop {
            if start >= beat - EPSILON && index % every == 0 {
                return Some(start);
            }
            start += per_bar as f64;
            index += 1;
            if let Some(next) = pending.take() {
                per_bar = next;
            }
        }
    }

    /// The beat a key names; `None` for a frame key.
    pub fn beat_of(&self, key: Key) -> Option<f64> {
        match key {
            Key::Frame(_) => None,
            Key::Beat(beat) => Some(beat),
            Key::Bar(bar) => Some(self.bar_beat_of(bar).unwrap_or(f64::NEG_INFINITY)),
        }
    }

    /// The first frame of the block starting at `block_start` at which the clock has reached `beat`; `None` when it
    /// reaches it in a later block. A beat already passed gives the block's start.
    pub fn frame_in_block(&self, block_start: u64, beat: f64) -> Option<u64> {
        let ahead = (beat - self.beat_at(block_start)) / self.slope;
        if ahead <= EPSILON {
            return Some(block_start);
        }
        let k = (ahead - 1e-6).ceil().max(0.0) as u64;
        // Lazily: a beat far ahead gives a `k` that would overflow the sum.
        (k < BLOCK as u64).then(|| block_start + k)
    }
}

/// What the callback publishes of the clock, read by the control side without locks.
#[derive(Default)]
pub struct ClockShared {
    sequence: AtomicU64,
    frame: AtomicU64,
    beat: AtomicU64,
    bpm: AtomicU64,
    bar: AtomicU64,
    bar_start: AtomicU64,
    beats_per_bar: AtomicU8,
    pending_bar: AtomicU8,
    internal: AtomicBool,
    master: AtomicU8,
    pinned: AtomicU8,
    epoch: AtomicU64,
}

/// The clock at one engine frame, as the callback published it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapshot {
    pub frame: u64,
    pub beat: f64,
    pub bpm: f64,
    pub bar: u64,
    pub bar_start: f64,
    pub beats_per_bar: u8,
    pub pending_bar: Option<u8>,
    pub internal: bool,
    pub master: Option<usize>,
    pub pinned: Option<usize>,
    pub epoch: u64,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self { frame: 0, beat: 0.0, bpm: START_BPM, bar: 0, bar_start: 0.0, beats_per_bar: START_BEATS_PER_BAR, pending_bar: None, internal: false, master: None, pinned: None, epoch: 0 }
    }
}

fn deck_code(deck: Option<usize>) -> u8 {
    deck.map_or(0, |deck| deck as u8 + 1)
}

fn deck_of_code(code: u8) -> Option<usize> {
    code.checked_sub(1).map(usize::from)
}

impl ClockShared {
    /// Writes the clock at `frame` (callback side).
    pub fn publish(&self, clock: &Clock, frame: u64) {
        let s = |atomic: &AtomicU64, value: u64| atomic.store(value, Ordering::Relaxed);
        self.sequence.fetch_add(1, Ordering::AcqRel);
        s(&self.frame, frame);
        s(&self.beat, clock.beat_at(frame).to_bits());
        s(&self.bpm, clock.bpm.to_bits());
        s(&self.bar, clock.bar);
        s(&self.bar_start, clock.bar_start.to_bits());
        self.beats_per_bar.store(clock.beats_per_bar, Ordering::Relaxed);
        self.pending_bar.store(clock.pending_bar.unwrap_or(0), Ordering::Relaxed);
        self.internal.store(clock.internal, Ordering::Relaxed);
        self.master.store(deck_code(clock.master), Ordering::Relaxed);
        self.pinned.store(deck_code(clock.pinned), Ordering::Relaxed);
        s(&self.epoch, clock.epoch);
        self.sequence.fetch_add(1, Ordering::Release);
    }

    /// A consistent copy (control side); it retries while the callback is writing.
    pub fn read(&self) -> Snapshot {
        loop {
            let before = self.sequence.load(Ordering::Acquire);
            if before % 2 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let l = |atomic: &AtomicU64| atomic.load(Ordering::Relaxed);
            let snapshot = Snapshot {
                frame: l(&self.frame),
                beat: f64::from_bits(l(&self.beat)),
                bpm: f64::from_bits(l(&self.bpm)),
                bar: l(&self.bar),
                bar_start: f64::from_bits(l(&self.bar_start)),
                beats_per_bar: self.beats_per_bar.load(Ordering::Relaxed),
                pending_bar: Some(self.pending_bar.load(Ordering::Relaxed)).filter(|per_bar| *per_bar > 0),
                internal: self.internal.load(Ordering::Relaxed),
                master: deck_of_code(self.master.load(Ordering::Relaxed)),
                pinned: deck_of_code(self.pinned.load(Ordering::Relaxed)),
                epoch: l(&self.epoch),
            };
            std::sync::atomic::fence(Ordering::Acquire);
            if self.sequence.load(Ordering::Relaxed) == before {
                return if snapshot.beats_per_bar == 0 { Snapshot::default() } else { snapshot };
            }
        }
    }
}

impl Snapshot {
    /// The engine frame the clock reaches `beat` at, at `rate`, if its tempo stays as it is.
    pub fn frame_of(&self, beat: f64, rate: u32) -> u64 {
        let ahead = (beat - self.beat) * 60.0 * rate as f64 / self.bpm;
        self.frame.saturating_add_signed(ahead.round() as i64)
    }

    /// The beat bar `bar` starts at, as the bars are counted now; `None` for a bar already started.
    pub fn bar_beat_of(&self, bar: u64) -> Option<f64> {
        bar_start_beat(self.bar_start, self.bar, self.beats_per_bar, self.pending_bar, bar)
    }

    /// Beats into the bar.
    pub fn bar_beat(&self) -> f64 {
        (self.beat - self.bar_start).clamp(0.0, self.beats_per_bar as f64 - 1e-9)
    }
}

/// The beat bar `bar` starts at, given the current bar `index` starting at `start` with `per_bar` beats and the
/// `pending` bar length that takes effect from the next bar; `None` for a bar already started. Constant time, so
/// the audio callback can call it with any bar number.
fn bar_start_beat(start: f64, index: u64, per_bar: u8, pending: Option<u8>, bar: u64) -> Option<f64> {
    if bar < index {
        return None;
    }
    if bar == index {
        return Some(start);
    }
    let after = pending.unwrap_or(per_bar) as f64;
    Some(start + per_bar as f64 + (bar - index - 1) as f64 * after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_far_bar_is_found_in_constant_time_with_a_pending_bar_length() {
        let mut clock = Clock::new(48_000);
        clock.set_tempo(0, None, Some(3), None);
        // Bar 0 keeps four beats; every bar after it has three.
        assert_eq!(clock.bar_beat_of(0), Some(0.0));
        assert_eq!(clock.bar_beat_of(1), Some(4.0));
        assert_eq!(clock.bar_beat_of(3), Some(10.0));
        let started = std::time::Instant::now();
        assert_eq!(clock.bar_beat_of(100_000_000_000_000), Some(4.0 + 99_999_999_999_999.0 * 3.0));
        assert_eq!(clock.bar_beat_of(u64::MAX).map(f64::is_finite), Some(true));
        assert!(started.elapsed() < std::time::Duration::from_millis(5));
        // The control and callback sides agree.
        let snapshot = Snapshot { bar_start: 0.0, bar: 0, beats_per_bar: 4, pending_bar: Some(3), ..Snapshot::default() };
        assert_eq!(snapshot.bar_beat_of(3), Some(10.0));
        assert_eq!(snapshot.bar_beat_of(100_000_000_000_000), clock.bar_beat_of(100_000_000_000_000));
    }
}
