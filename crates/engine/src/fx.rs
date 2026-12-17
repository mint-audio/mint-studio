//! Effect units. A unit is a `Effect` behind a trait object, built from a registry by id, so that plugins can add more
//! next to the built-in ones. Units are made on the control side and handed to the audio callback; `process` never
//! allocates.
use std::collections::HashMap;
use std::f32::consts::TAU;

/// What a unit may need to know about the deck it sits on.
pub struct FxContext {
    pub rate: f32,
    /// Output frames in one beat of the deck at its current tempo.
    pub beat_frames: f32,
}

pub trait Effect: Send {
    /// The wet signal for one stereo frame; the slot's mix blends it with the dry one.
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2];
    /// `value` is 0 to 1, `index` 0 to 7.
    fn set_param(&mut self, index: usize, value: f32);
    /// Clears the tail, as when the slot is switched on.
    fn reset(&mut self);
}

type Factory = Box<dyn Fn(u32) -> Box<dyn Effect> + Send + Sync>;

/// Effect units by id.
pub struct Registry {
    units: HashMap<String, Factory>,
}

impl Registry {
    /// The built-in units: `echo`, `reverb` and `flanger`.
    pub fn new() -> Self {
        let mut registry = Self { units: HashMap::new() };
        registry.register("echo", |rate| Box::new(Echo::new(rate)));
        registry.register("reverb", |rate| Box::new(Reverb::new(rate)));
        registry.register("flanger", |rate| Box::new(Flanger::new(rate)));
        registry
    }

    /// Adds a unit, or replaces the one with this id. The factory gets the output sample rate.
    pub fn register(&mut self, id: &str, factory: impl Fn(u32) -> Box<dyn Effect> + Send + Sync + 'static) {
        self.units.insert(id.to_owned(), Box::new(factory));
    }

    pub fn create(&self, id: &str, rate: u32) -> Option<Box<dyn Effect>> {
        self.units.get(id).map(|factory| factory(rate))
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

struct Line {
    data: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(frames: usize) -> Self {
        Self { data: vec![0.0; frames.max(2)], at: 0 }
    }

    fn push(&mut self, value: f32) {
        self.data[self.at] = value;
        self.at = (self.at + 1) % self.data.len();
    }

    /// The sample pushed `delay` frames ago, interpolated.
    fn read(&self, delay: f32) -> f32 {
        let delay = delay.clamp(1.0, (self.data.len() - 2) as f32);
        let whole = delay as usize;
        let fraction = delay - whole as f32;
        let len = self.data.len();
        let a = self.data[(self.at + len - whole) % len];
        let b = self.data[(self.at + len - whole - 1) % len];
        a + (b - a) * fraction
    }

    fn clear(&mut self) {
        self.data.fill(0.0);
    }
}

/// A beat-synced echo. Parameters: 1 time (an eighth to two beats), 2 feedback, 3 tone.
struct Echo {
    lines: [Line; 2],
    division: f32,
    feedback: f32,
    tone: f32,
    delay: f32,
    low: [f32; 2],
}

const ECHO_DIVISIONS: [f32; 6] = [0.125, 0.25, 0.5, 0.75, 1.0, 2.0];

impl Echo {
    fn new(rate: u32) -> Self {
        let frames = rate as usize * 4;
        Self { lines: [Line::new(frames), Line::new(frames)], division: 0.5, feedback: 0.5, tone: 0.5, delay: 0.0, low: [0.0; 2] }
    }
}

impl Effect for Echo {
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2] {
        let wanted = (self.division * context.beat_frames).min(context.rate * 3.9);
        self.delay += (wanted - self.delay) * 0.0005;
        let cutoff = 0.05 + 0.9 * self.tone * self.tone;
        let mut out = [0.0; 2];
        for side in 0..2 {
            let echoed = self.lines[side].read(self.delay);
            self.low[side] += (echoed - self.low[side]) * cutoff;
            self.lines[side].push(frame[side] + self.low[side] * self.feedback);
            out[side] = echoed;
        }
        out
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.division = ECHO_DIVISIONS[((value * ECHO_DIVISIONS.len() as f32) as usize).min(ECHO_DIVISIONS.len() - 1)],
            1 => self.feedback = value * 0.92,
            2 => self.tone = value,
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Line::clear);
        self.low = [0.0; 2];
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
    size: f32,
    damping: f32,
    width: f32,
}

impl Reverb {
    fn new(rate: u32) -> Self {
        let scale = rate as f32 / 44_100.0;
        let tuned = |frames: usize, side: usize| ((frames + side * 23) as f32 * scale) as usize;
        let comb = |frames, side| Comb { line: vec![0.0; tuned(frames, side)], at: 0, store: 0.0 };
        let allpass = |frames, side| Allpass { line: vec![0.0; tuned(frames, side)], at: 0 };
        Self {
            combs: [0, 1].map(|side| [1116, 1188, 1277, 1356].map(|frames| comb(frames, side))),
            allpasses: [0, 1].map(|side| [556, 441].map(|frames| allpass(frames, side))),
            size: 0.5,
            damping: 0.5,
            width: 1.0,
        }
    }
}

impl Effect for Reverb {
    fn process(&mut self, frame: [f32; 2], _: &FxContext) -> [f32; 2] {
        let input = (frame[0] + frame[1]) * 0.5 * 0.05;
        let feedback = 0.7 + self.size * 0.28;
        let mut wet = [0.0; 2];
        for side in 0..2 {
            let mut sum = 0.0;
            for comb in &mut self.combs[side] {
                let out = comb.line[comb.at];
                comb.store = out * (1.0 - self.damping * 0.8) + comb.store * self.damping * 0.8;
                comb.line[comb.at] = input + comb.store * feedback;
                comb.at = (comb.at + 1) % comb.line.len();
                sum += out;
            }
            for allpass in &mut self.allpasses[side] {
                let buffered = allpass.line[allpass.at];
                allpass.line[allpass.at] = sum + buffered * 0.5;
                allpass.at = (allpass.at + 1) % allpass.line.len();
                sum = buffered - sum;
            }
            wet[side] = sum * 3.0;
        }
        let (mid, side) = ((wet[0] + wet[1]) * 0.5, (wet[0] - wet[1]) * 0.5 * self.width);
        [mid + side, mid - side]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.size = value,
            1 => self.damping = value,
            2 => self.width = value,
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
    }
}

/// A flanger. Parameters: 1 rate (0.05 to 5 Hz), 2 depth, 3 feedback.
struct Flanger {
    lines: [Line; 2],
    phase: f32,
    rate: f32,
    speed: f32,
    depth: f32,
    feedback: f32,
    last: [f32; 2],
}

impl Flanger {
    fn new(rate: u32) -> Self {
        Self { lines: [Line::new(rate as usize / 100), Line::new(rate as usize / 100)], phase: 0.0, rate: rate as f32, speed: 0.3, depth: 0.7, feedback: 0.5, last: [0.0; 2] }
    }
}

impl Effect for Flanger {
    fn process(&mut self, frame: [f32; 2], _: &FxContext) -> [f32; 2] {
        self.phase = (self.phase + self.speed / self.rate).fract();
        let sweep = 0.5 - 0.5 * (self.phase * TAU).cos();
        let delay = (0.0005 + sweep * self.depth * 0.005) * self.rate;
        let mut out = [0.0; 2];
        for side in 0..2 {
            self.lines[side].push(frame[side] + self.last[side] * self.feedback * 0.9);
            out[side] = self.lines[side].read(delay);
            self.last[side] = out[side];
        }
        out
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.speed = 0.05 * 100f32.powf(value),
            1 => self.depth = value,
            2 => self.feedback = value,
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Line::clear);
        self.last = [0.0; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_echo_repeats_an_impulse_one_division_later() {
        let mut echo = Registry::new().create("echo", 44_100).expect("echo is built in");
        echo.set_param(0, 0.45);
        echo.set_param(1, 0.5);
        let context = FxContext { rate: 44_100.0, beat_frames: 22_050.0 };
        let mut heard = Vec::new();
        for i in 0..30_000 {
            heard.push(echo.process(if i == 0 { [1.0, 1.0] } else { [0.0, 0.0] }, &context)[0].abs());
        }
        let peak = heard.iter().enumerate().skip(100).fold((0, 0.0f32), |best, (i, v)| if *v > best.1 { (i, *v) } else { best });
        assert!(peak.0.abs_diff(11_025) < 200 && peak.1 > 0.5, "the echo came at {} with {}", peak.0, peak.1);
    }

    #[test]
    fn a_registry_makes_units_by_id_and_takes_new_ones() {
        let mut registry = Registry::new();
        assert!(registry.create("reverb", 48_000).is_some() && registry.create("flanger", 48_000).is_some() && registry.create("nope", 48_000).is_none());
        registry.register("nope", |rate| Box::new(Flanger::new(rate)));
        assert!(registry.create("nope", 48_000).is_some());
    }
}
