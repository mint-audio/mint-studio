//! Effect units (docs/engine-protocol.md, Effects). A unit is an `Effect` behind a trait object, made by a registry
//! that also holds what `fx.catalog` says about it, so that plugins can add units next to the built-in ones. Units are
//! made on the control side and handed to the audio callback; `process` never allocates.
mod units;

use crate::protocol::{FxParam, FxParamInfo, FxUnitId, FxUnitInfo, NonEmpty, ParamScale, ParamUnit, Unit};

/// What a unit may need to know about where it runs.
pub struct FxContext {
    pub rate: f32,
    /// Output frames in one beat: of the deck at its current tempo in a deck slot, of the master clock in a master
    /// slot or on a deck without a beat grid.
    pub beat_frames: f32,
    /// The beat this frame is at, on the same beats, for units whose sweep or gate follows the beat.
    pub beat: f64,
}

pub trait Effect: Send {
    /// The wet signal for one stereo frame; the slot's mix blends it with the dry one.
    fn process(&mut self, frame: [f32; 2], context: &FxContext) -> [f32; 2];
    /// `value` is the wire value 0 to 1, `index` 0 to 7. The unit glides to it rather than jumping.
    fn set_param(&mut self, index: usize, value: f32);
    /// Clears the tail and lands every gliding parameter on its value, as when the slot is switched on.
    fn reset(&mut self);
}

type Factory = Box<dyn Fn(u32) -> Box<dyn Effect> + Send + Sync>;

/// Effect units by id, in the order `fx.catalog` lists them.
pub struct Registry {
    units: Vec<(FxUnitInfo, Factory)>,
}

impl Registry {
    /// The built-in units of protocol 1.2.
    pub fn new() -> Self {
        let mut registry = Self { units: Vec::new() };
        for spec in units::BUILT_IN {
            registry.register(spec.info(), spec.make);
        }
        registry
    }

    /// Adds a unit, or replaces the one with its id. The factory gets the output sample rate.
    pub fn register(&mut self, info: FxUnitInfo, factory: impl Fn(u32) -> Box<dyn Effect> + Send + Sync + 'static) {
        match self.units.iter_mut().find(|(known, _)| known.id == info.id) {
            Some(entry) => *entry = (info, Box::new(factory)),
            None => self.units.push((info, Box::new(factory))),
        }
    }

    pub fn info(&self, id: &str) -> Option<&FxUnitInfo> {
        self.units.iter().map(|(info, _)| info).find(|info| info.id.as_str() == id)
    }

    /// What `fx.catalog` lists: every registered unit.
    pub fn catalog(&self) -> Vec<FxUnitInfo> {
        self.units.iter().map(|(info, _)| info.clone()).collect()
    }

    /// A new instance, which starts at its catalog defaults.
    pub fn create(&self, id: &str, rate: u32) -> Option<Box<dyn Effect>> {
        let (info, factory) = self.units.iter().find(|(info, _)| info.id.as_str() == id)?;
        let mut unit = factory(rate);
        for param in &info.params {
            unit.set_param(param.index.get() as usize - 1, param.default.get() as f32);
        }
        unit.reset();
        Some(unit)
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

/// How a parameter's wire value 0–1 maps to its value (docs/engine-protocol.md, Effects).
#[derive(Clone, Copy)]
pub(crate) enum Range {
    Linear(f64, f64),
    Log(f64, f64),
    Steps(&'static [f64]),
}

/// One parameter of a built-in unit: the catalog entry and the mapping the unit uses, from one definition.
pub(crate) struct Spec {
    name: &'static str,
    unit: ParamUnit,
    range: Range,
    /// The wire value a new instance starts with.
    default: f64,
    beat_synced: bool,
}

impl Spec {
    /// The value a wire value stands for.
    pub(crate) fn value(&self, wire: f32) -> f32 {
        let v = wire.clamp(0.0, 1.0) as f64;
        (match self.range {
            Range::Linear(min, max) => min + v * (max - min),
            Range::Log(min, max) => min * (max / min).powf(v),
            Range::Steps(steps) => steps[((v * steps.len() as f64) as usize).min(steps.len() - 1)],
        }) as f32
    }

    fn info(&self, index: u8) -> FxParamInfo {
        let (min, max, scale, steps) = match self.range {
            Range::Linear(min, max) => (min, max, ParamScale::Linear, None),
            Range::Log(min, max) => (min, max, ParamScale::Log, None),
            Range::Steps(steps) => (steps[0], steps[steps.len() - 1], ParamScale::Steps, Some(steps.to_vec())),
        };
        FxParamInfo {
            index: FxParam::try_from(index).expect("a unit has at most eight parameters"),
            name: NonEmpty::try_from(self.name.to_owned()).expect("parameter names are not empty"),
            unit: self.unit,
            min,
            max,
            default: Unit::try_from(self.default).expect("defaults are wire values"),
            scale,
            steps,
            beat_synced: self.beat_synced,
        }
    }
}

/// A built-in unit: what the catalog says and how to make one.
pub(crate) struct UnitSpec {
    id: &'static str,
    name: &'static str,
    release: bool,
    params: &'static [Spec],
    make: fn(u32) -> Box<dyn Effect>,
}

impl UnitSpec {
    fn info(&self) -> FxUnitInfo {
        FxUnitInfo {
            id: FxUnitId::try_from(self.id.to_owned()).expect("built-in ids are ids"),
            name: NonEmpty::try_from(self.name.to_owned()).expect("unit names are not empty"),
            release: self.release,
            params: self.params.iter().enumerate().map(|(at, spec)| spec.info(at as u8 + 1)).collect(),
        }
    }
}

/// Below this a recursive state is zero: far under hearing, and it keeps denormals out of every feedback path.
const FLOOR: f32 = 1e-15;

pub(crate) fn flush(value: f32) -> f32 {
    if value.abs() < FLOOR {
        0.0
    } else {
        value
    }
}

/// A parameter that glides to the value it was set to instead of jumping, so that moving it makes no zipper noise.
#[derive(Clone, Copy)]
pub(crate) struct Smooth {
    value: f32,
    target: f32,
}

impl Smooth {
    pub(crate) fn new(value: f32) -> Self {
        Self { value, target: value }
    }

    pub(crate) fn set(&mut self, target: f32) {
        self.target = target;
    }

    /// The value of this frame; `step` is the share of the way it moves per frame.
    pub(crate) fn next(&mut self, step: f32) -> f32 {
        self.value += (self.target - self.value) * step;
        if (self.target - self.value).abs() < 1e-7 {
            self.value = self.target;
        }
        self.value
    }

    pub(crate) fn land(&mut self) {
        self.value = self.target;
    }
}

/// The per-frame step of a glide that takes about `seconds` to cover two thirds of the way.
pub(crate) fn glide(rate: u32, seconds: f32) -> f32 {
    1.0 - (-1.0 / (seconds * rate as f32)).exp()
}

/// A delay line of one channel.
pub(crate) struct Line {
    data: Vec<f32>,
    at: usize,
}

impl Line {
    pub(crate) fn new(frames: usize) -> Self {
        Self { data: vec![0.0; frames.max(4)], at: 0 }
    }

    /// The longest delay `read` gives.
    pub(crate) fn longest(&self) -> f32 {
        (self.data.len() - 2) as f32
    }

    pub(crate) fn push(&mut self, value: f32) {
        self.data[self.at] = flush(value);
        self.at = (self.at + 1) % self.data.len();
    }

    /// The sample pushed `delay` frames ago, interpolated.
    pub(crate) fn read(&self, delay: f32) -> f32 {
        let delay = delay.clamp(1.0, self.longest());
        let whole = delay as usize;
        let fraction = delay - whole as f32;
        let len = self.data.len();
        let a = self.data[(self.at + len - whole) % len];
        let b = self.data[(self.at + len - whole - 1) % len];
        a + (b - a) * fraction
    }

    pub(crate) fn clear(&mut self) {
        self.data.fill(0.0);
    }
}

#[cfg(test)]
mod tests;
