//! The built-in units of protocol 1.2 (docs/engine-protocol.md, Effects): `echo`, `delay`, `reverb`, `flanger`,
//! `phaser`, `bitcrush`, `gate` and `filter-sweep`. Each keeps its feedback paths free of denormals, glides its
//! continuous parameters and owns all its memory from the moment it is made.
use super::{flush, glide, Effect, FxContext, Line, Range, Smooth, Spec, UnitSpec};
use crate::protocol::ParamUnit;
use std::f32::consts::{PI, TAU};

/// How long a continuous parameter takes to glide to a new value.
const PARAM_GLIDE: f32 = 0.02;
/// The longest delay a unit's line holds; a beat-synced time longer than this at a slow tempo is held at it.
const LONGEST_DELAY: f32 = 4.0;
/// The share of the way a delay time moves to a new value per frame: slow enough to bend the repeats, not click.
const TIME_GLIDE: f32 = 0.0005;

const fn spec(name: &'static str, unit: ParamUnit, range: Range, default: f64, beat_synced: bool) -> Spec {
    Spec { name, unit, range, default, beat_synced }
}

const ECHO: [Spec; 3] = [
    spec("Time", ParamUnit::Beats, Range::Steps(&[0.125, 0.25, 0.5, 0.75, 1.0, 2.0]), 0.4, true),
    spec("Feedback", ParamUnit::None, Range::Linear(0.0, 0.92), 0.5, false),
    spec("Tone", ParamUnit::None, Range::Linear(0.0, 1.0), 0.5, false),
];
const DELAY: [Spec; 3] = [
    spec("Time", ParamUnit::Beats, Range::Steps(&[0.0625, 0.125, 0.25, 0.5, 0.75, 1.0, 2.0, 4.0]), 0.45, true),
    spec("Feedback", ParamUnit::None, Range::Linear(0.0, 0.95), 0.4, false),
    spec("Ping-pong", ParamUnit::None, Range::Linear(0.0, 1.0), 0.5, false),
];
const REVERB: [Spec; 3] = [
    spec("Size", ParamUnit::None, Range::Linear(0.0, 1.0), 0.5, false),
    spec("Damping", ParamUnit::None, Range::Linear(0.0, 1.0), 0.5, false),
    spec("Width", ParamUnit::None, Range::Linear(0.0, 1.0), 1.0, false),
];
const FLANGER: [Spec; 3] = [
    spec("Rate", ParamUnit::Hz, Range::Log(0.05, 5.0), 0.4, false),
    spec("Depth", ParamUnit::None, Range::Linear(0.0, 1.0), 0.7, false),
    spec("Feedback", ParamUnit::None, Range::Linear(0.0, 1.0), 0.5, false),
];
const PHASER: [Spec; 3] = [
    spec("Rate", ParamUnit::Beats, Range::Steps(&[0.5, 1.0, 2.0, 4.0, 8.0, 16.0]), 0.5, true),
    spec("Depth", ParamUnit::None, Range::Linear(0.0, 1.0), 0.7, false),
    spec("Feedback", ParamUnit::None, Range::Linear(0.0, 0.9), 0.5, false),
];
const BITCRUSH: [Spec; 2] = [spec("Bits", ParamUnit::Bits, Range::Linear(2.0, 16.0), 0.5, false), spec("Downsample", ParamUnit::Times, Range::Log(1.0, 32.0), 0.4, false)];
const GATE: [Spec; 3] = [
    spec("Rate", ParamUnit::Beats, Range::Steps(&[0.0625, 0.125, 0.25, 0.5, 1.0]), 0.5, true),
    spec("Duty", ParamUnit::None, Range::Linear(0.0, 1.0), 0.5, false),
    spec("Depth", ParamUnit::None, Range::Linear(0.0, 1.0), 1.0, false),
];
const FILTER_SWEEP: [Spec; 3] = [
    spec("Rate", ParamUnit::Beats, Range::Steps(&[1.0, 2.0, 4.0, 8.0, 16.0]), 0.5, true),
    spec("Depth", ParamUnit::None, Range::Linear(0.0, 1.0), 0.8, false),
    spec("Resonance", ParamUnit::None, Range::Linear(0.0, 1.0), 0.4, false),
];

pub(crate) const BUILT_IN: [UnitSpec; 8] = [
    UnitSpec { id: "echo", name: "Echo", release: true, params: &ECHO, make: |rate| Box::new(Echo::new(rate)) },
    UnitSpec { id: "delay", name: "Delay", release: true, params: &DELAY, make: |rate| Box::new(Delay::new(rate)) },
    UnitSpec { id: "reverb", name: "Reverb", release: true, params: &REVERB, make: |rate| Box::new(Reverb::new(rate)) },
    UnitSpec { id: "flanger", name: "Flanger", release: false, params: &FLANGER, make: |rate| Box::new(Flanger::new(rate)) },
    UnitSpec { id: "phaser", name: "Phaser", release: false, params: &PHASER, make: |rate| Box::new(Phaser::new(rate)) },
    UnitSpec { id: "bitcrush", name: "Bitcrush", release: false, params: &BITCRUSH, make: |rate| Box::new(Bitcrush::new(rate)) },
    UnitSpec { id: "gate", name: "Gate", release: false, params: &GATE, make: |rate| Box::new(Gate::new(rate)) },
    UnitSpec { id: "filter-sweep", name: "Filter sweep", release: false, params: &FILTER_SWEEP, make: |rate| Box::new(FilterSweep::new(rate)) },
];

/// Where in a sweep of `period` beats the beat `beat` is, 0 to 1.
fn phase(beat: f64, period: f32) -> f32 {
    (beat / period as f64).rem_euclid(1.0) as f32
}

/// A raised cosine over one period: 0 at its start and end, 1 halfway.
fn sweep(phase: f32) -> f32 {
    0.5 - 0.5 * (phase * TAU).cos()
}

/// A delay time in frames that glides to the wanted one; it lands at once on the first frame after a reset.
struct Time {
    frames: f32,
}

impl Time {
    fn next(&mut self, wanted: f32) -> f32 {
        if self.frames == 0.0 {
            self.frames = wanted;
        }
        self.frames += (wanted - self.frames) * TIME_GLIDE;
        self.frames
    }
}

/// A beat-synced echo with a darkening repeat. Parameters: 1 time, 2 feedback, 3 tone.
struct Echo {
    lines: [Line; 2],
    division: f32,
    time: Time,
    feedback: Smooth,
    tone: Smooth,
    low: [f32; 2],
    step: f32,
}

impl Echo {
    fn new(rate: u32) -> Self {
        let frames = (rate as f32 * LONGEST_DELAY) as usize;
        Self { lines: [Line::new(frames), Line::new(frames)], division: 0.5, time: Time { frames: 0.0 }, feedback: Smooth::new(0.0), tone: Smooth::new(0.5), low: [0.0; 2], step: glide(rate, PARAM_GLIDE) }
    }
}

impl Effect for Echo {
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2] {
        let delay = self.time.next((self.division * context.beat_frames).clamp(1.0, self.lines[0].longest()));
        let (feedback, tone) = (self.feedback.next(self.step), self.tone.next(self.step));
        let cutoff = 0.05 + 0.9 * tone * tone;
        let mut out = [0.0; 2];
        for side in 0..2 {
            let echoed = self.lines[side].read(delay);
            self.low[side] = flush(self.low[side] + (echoed - self.low[side]) * cutoff);
            self.lines[side].push(frame[side] + self.low[side] * feedback);
            out[side] = echoed;
        }
        out
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.division = ECHO[0].value(value),
            1 => self.feedback.set(ECHO[1].value(value)),
            2 => self.tone.set(ECHO[2].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Line::clear);
        self.low = [0.0; 2];
        self.time.frames = 0.0;
        self.feedback.land();
        self.tone.land();
    }
}

/// A beat-synced stereo delay whose repeats can bounce between the sides. Parameters: 1 time, 2 feedback, 3 ping-pong.
struct Delay {
    lines: [Line; 2],
    division: f32,
    time: Time,
    feedback: Smooth,
    bounce: Smooth,
    step: f32,
}

impl Delay {
    fn new(rate: u32) -> Self {
        let frames = (rate as f32 * LONGEST_DELAY) as usize;
        Self { lines: [Line::new(frames), Line::new(frames)], division: 0.5, time: Time { frames: 0.0 }, feedback: Smooth::new(0.0), bounce: Smooth::new(0.0), step: glide(rate, PARAM_GLIDE) }
    }
}

impl Effect for Delay {
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2] {
        let delay = self.time.next((self.division * context.beat_frames).clamp(1.0, self.lines[0].longest()));
        let (feedback, bounce) = (self.feedback.next(self.step), self.bounce.next(self.step));
        let (left, right) = (self.lines[0].read(delay), self.lines[1].read(delay));
        // Ping-pong sends the input in on the left and crosses every repeat to the other side; the feedback matrix
        // keeps its rows summing to one, so the loop gain is the feedback whatever the bounce.
        let mono = (frame[0] + frame[1]) * 0.5;
        let straight = 1.0 - bounce;
        self.lines[0].push(frame[0] * straight + mono * bounce + feedback * (left * straight + right * bounce));
        self.lines[1].push(frame[1] * straight + feedback * (right * straight + left * bounce));
        [left, right]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.division = DELAY[0].value(value),
            1 => self.feedback.set(DELAY[1].value(value)),
            2 => self.bounce.set(DELAY[2].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Line::clear);
        self.time.frames = 0.0;
        self.feedback.land();
        self.bounce.land();
    }
}

struct Comb {
    line: Vec<f32>,
    at: usize,
    store: f32,
}

struct Allpass {
    line: Vec<f32>,
    at: usize,
}

/// A small Freeverb: four combs and two all-passes per side. Parameters: 1 size, 2 damping, 3 width.
struct Reverb {
    combs: [[Comb; 4]; 2],
    allpasses: [[Allpass; 2]; 2],
    size: Smooth,
    damping: Smooth,
    width: Smooth,
    step: f32,
}

impl Reverb {
    fn new(rate: u32) -> Self {
        let scale = rate as f32 / 44_100.0;
        let tuned = |frames: usize, side: usize| (((frames + side * 23) as f32 * scale) as usize).max(1);
        let comb = |frames, side| Comb { line: vec![0.0; tuned(frames, side)], at: 0, store: 0.0 };
        let allpass = |frames, side| Allpass { line: vec![0.0; tuned(frames, side)], at: 0 };
        Self {
            combs: [0, 1].map(|side| [1116, 1188, 1277, 1356].map(|frames| comb(frames, side))),
            allpasses: [0, 1].map(|side| [556, 441].map(|frames| allpass(frames, side))),
            size: Smooth::new(0.5),
            damping: Smooth::new(0.5),
            width: Smooth::new(1.0),
            step: glide(rate, PARAM_GLIDE),
        }
    }
}

impl Effect for Reverb {
    fn process(&mut self, frame: [f32; 2], _: &FxContext) -> [f32; 2] {
        let input = (frame[0] + frame[1]) * 0.5 * 0.05;
        let feedback = 0.7 + self.size.next(self.step) * 0.28;
        let damping = self.damping.next(self.step) * 0.8;
        let width = self.width.next(self.step);
        let mut wet = [0.0; 2];
        for side in 0..2 {
            let mut sum = 0.0;
            for comb in &mut self.combs[side] {
                let out = comb.line[comb.at];
                comb.store = flush(out * (1.0 - damping) + comb.store * damping);
                comb.line[comb.at] = flush(input + comb.store * feedback);
                comb.at = (comb.at + 1) % comb.line.len();
                sum += out;
            }
            for allpass in &mut self.allpasses[side] {
                let buffered = allpass.line[allpass.at];
                allpass.line[allpass.at] = flush(sum + buffered * 0.5);
                allpass.at = (allpass.at + 1) % allpass.line.len();
                sum = buffered - sum;
            }
            wet[side] = sum * 3.0;
        }
        let (mid, side) = ((wet[0] + wet[1]) * 0.5, (wet[0] - wet[1]) * 0.5 * width);
        [mid + side, mid - side]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.size.set(REVERB[0].value(value)),
            1 => self.damping.set(REVERB[1].value(value)),
            2 => self.width.set(REVERB[2].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        for comb in self.combs.iter_mut().flatten() {
            comb.line.fill(0.0);
            comb.store = 0.0;
        }
        for allpass in self.allpasses.iter_mut().flatten() {
            allpass.line.fill(0.0);
        }
        self.size.land();
        self.damping.land();
        self.width.land();
    }
}

/// A flanger on its own clock. Parameters: 1 rate (0.05 to 5 Hz), 2 depth, 3 feedback.
struct Flanger {
    lines: [Line; 2],
    phase: f32,
    rate: f32,
    speed: f32,
    depth: Smooth,
    feedback: Smooth,
    last: [f32; 2],
    step: f32,
}

impl Flanger {
    fn new(rate: u32) -> Self {
        let frames = rate as usize / 100;
        Self { lines: [Line::new(frames), Line::new(frames)], phase: 0.0, rate: rate as f32, speed: 0.3, depth: Smooth::new(0.7), feedback: Smooth::new(0.5), last: [0.0; 2], step: glide(rate, PARAM_GLIDE) }
    }
}

impl Effect for Flanger {
    fn process(&mut self, frame: [f32; 2], _: &FxContext) -> [f32; 2] {
        self.phase = (self.phase + self.speed / self.rate).fract();
        let (depth, feedback) = (self.depth.next(self.step), self.feedback.next(self.step) * 0.9);
        let delay = (0.0005 + sweep(self.phase) * depth * 0.005) * self.rate;
        let mut out = [0.0; 2];
        for side in 0..2 {
            self.lines[side].push(frame[side] + self.last[side] * feedback);
            out[side] = self.lines[side].read(delay);
            self.last[side] = flush(out[side]);
        }
        out
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.speed = FLANGER[0].value(value),
            1 => self.depth.set(FLANGER[1].value(value)),
            2 => self.feedback.set(FLANGER[2].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Line::clear);
        self.last = [0.0; 2];
        self.depth.land();
        self.feedback.land();
    }
}

const PHASER_STAGES: usize = 6;
/// The lowest notch of the phaser, which a full sweep at full depth moves up by `PHASER_SPAN` times.
const PHASER_LOW_HZ: f32 = 200.0;
const PHASER_SPAN: f32 = 20.0;

/// A six-stage phaser whose sweep runs over a number of beats. Parameters: 1 rate, 2 depth, 3 feedback.
struct Phaser {
    stages: [[f32; PHASER_STAGES]; 2],
    last: [f32; 2],
    period: f32,
    depth: Smooth,
    feedback: Smooth,
    rate: f32,
    step: f32,
}

impl Phaser {
    fn new(rate: u32) -> Self {
        Self { stages: [[0.0; PHASER_STAGES]; 2], last: [0.0; 2], period: 4.0, depth: Smooth::new(0.7), feedback: Smooth::new(0.45), rate: rate as f32, step: glide(rate, PARAM_GLIDE) }
    }
}

impl Effect for Phaser {
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2] {
        let (depth, feedback) = (self.depth.next(self.step), self.feedback.next(self.step));
        let hz = (PHASER_LOW_HZ * PHASER_SPAN.powf(depth * sweep(phase(context.beat, self.period)))).min(self.rate * 0.45);
        let t = (PI * hz / self.rate).tan();
        let a = (t - 1.0) / (t + 1.0);
        let mut out = [0.0; 2];
        for side in 0..2 {
            let mut x = frame[side] + feedback * self.last[side];
            for state in &mut self.stages[side] {
                let y = a * x + *state;
                *state = flush(x - a * y);
                x = y;
            }
            self.last[side] = flush(x);
            out[side] = 0.5 * (frame[side] + x);
        }
        out
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.period = PHASER[0].value(value),
            1 => self.depth.set(PHASER[1].value(value)),
            2 => self.feedback.set(PHASER[2].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.stages = [[0.0; PHASER_STAGES]; 2];
        self.last = [0.0; 2];
        self.depth.land();
        self.feedback.land();
    }
}

/// Fewer bits and a lower sample rate. Parameters: 1 bits (2 to 16, rounded), 2 downsample (1 to 32 times).
struct Bitcrush {
    /// The quantizer's step for the rounded bit depth.
    quantum: f32,
    factor: Smooth,
    /// Frames until the next sample is taken.
    wait: f32,
    held: [f32; 2],
    step: f32,
}

impl Bitcrush {
    fn new(rate: u32) -> Self {
        Self { quantum: quantum(9.0), factor: Smooth::new(4.0), wait: 0.0, held: [0.0; 2], step: glide(rate, PARAM_GLIDE) }
    }
}

/// The step of a quantizer of `bits` bits over -1 to 1.
fn quantum(bits: f32) -> f32 {
    2f32.powi(1 - bits.round() as i32)
}

impl Effect for Bitcrush {
    fn process(&mut self, frame: [f32; 2], _: &FxContext) -> [f32; 2] {
        let factor = self.factor.next(self.step);
        self.wait -= 1.0;
        if self.wait <= 0.0 {
            self.wait += factor;
            self.held = frame.map(|sample| (sample / self.quantum).round() * self.quantum);
        }
        self.held
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.quantum = quantum(BITCRUSH[0].value(value)),
            1 => self.factor.set(BITCRUSH[1].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.wait = 0.0;
        self.held = [0.0; 2];
        self.factor.land();
    }
}

/// How quickly the gate opens and closes: fast enough to chop, slow enough not to click.
const GATE_EDGE: f32 = 0.001;

/// A beat-synced trance gate: open for the first `duty` of every period. Parameters: 1 rate, 2 duty, 3 depth.
struct Gate {
    period: f32,
    duty: Smooth,
    depth: Smooth,
    gain: f32,
    step: f32,
    edge: f32,
}

impl Gate {
    fn new(rate: u32) -> Self {
        Self { period: 0.25, duty: Smooth::new(0.5), depth: Smooth::new(1.0), gain: 1.0, step: glide(rate, PARAM_GLIDE), edge: glide(rate, GATE_EDGE) }
    }
}

impl Effect for Gate {
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2] {
        let (duty, depth) = (self.duty.next(self.step), self.depth.next(self.step));
        let target = if phase(context.beat, self.period) < duty { 1.0 } else { 1.0 - depth };
        self.gain = flush(self.gain + (target - self.gain) * self.edge);
        [frame[0] * self.gain, frame[1] * self.gain]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.period = GATE[0].value(value),
            1 => self.duty.set(GATE[1].value(value)),
            2 => self.depth.set(GATE[2].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.gain = 1.0;
        self.duty.land();
        self.depth.land();
    }
}

/// The open end of the filter sweep and how far down full depth takes it.
const SWEEP_TOP_HZ: f32 = 18_000.0;
const SWEEP_BOTTOM_HZ: f32 = 90.0;

/// A resonant low-pass that sweeps down and back up over a number of beats (a state-variable filter, stable however
/// fast its cutoff moves). Parameters: 1 rate, 2 depth, 3 resonance.
struct FilterSweep {
    state: [[f32; 2]; 2],
    period: f32,
    depth: Smooth,
    resonance: Smooth,
    rate: f32,
    step: f32,
}

impl FilterSweep {
    fn new(rate: u32) -> Self {
        Self { state: [[0.0; 2]; 2], period: 4.0, depth: Smooth::new(0.8), resonance: Smooth::new(0.4), rate: rate as f32, step: glide(rate, PARAM_GLIDE) }
    }
}

impl Effect for FilterSweep {
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2] {
        let (depth, resonance) = (self.depth.next(self.step), self.resonance.next(self.step));
        let hz = (SWEEP_TOP_HZ * (SWEEP_BOTTOM_HZ / SWEEP_TOP_HZ).powf(depth * sweep(phase(context.beat, self.period)))).min(self.rate * 0.45);
        let g = (PI * hz / self.rate).tan();
        let k = 2.0 - 1.9 * resonance;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let (a2, a3) = (g * a1, g * g * a1);
        let mut out = [0.0; 2];
        for side in 0..2 {
            let [ic1, ic2] = self.state[side];
            let v3 = frame[side] - ic2;
            let v1 = a1 * ic1 + a2 * v3;
            let v2 = ic2 + a2 * ic1 + a3 * v3;
            self.state[side] = [flush(2.0 * v1 - ic1), flush(2.0 * v2 - ic2)];
            out[side] = v2;
        }
        out
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.period = FILTER_SWEEP[0].value(value),
            1 => self.depth.set(FILTER_SWEEP[1].value(value)),
            2 => self.resonance.set(FILTER_SWEEP[2].value(value)),
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.state = [[0.0; 2]; 2];
        self.depth.land();
        self.resonance.land();
    }
}
