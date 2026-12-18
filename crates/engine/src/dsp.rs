//! The channel strip's filters: a three-band EQ and the DJ filter. Plain `f32` math, nothing allocates.
use std::f32::consts::PI;

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

enum Shape {
    LowShelf,
    Peak,
    HighShelf,
}

impl Biquad {
    /// Coefficients of the RBJ cookbook filters.
    fn set(&mut self, shape: Shape, rate: f32, freq: f32, gain_db: f32, q: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * PI * freq / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let root = 2.0 * a.sqrt() * alpha;
        let (b, a_) = match shape {
            Shape::Peak => ([1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a]),
            Shape::LowShelf => (
                [a * ((a + 1.0) - (a - 1.0) * cos + root), 2.0 * a * ((a - 1.0) - (a + 1.0) * cos), a * ((a + 1.0) - (a - 1.0) * cos - root)],
                [(a + 1.0) + (a - 1.0) * cos + root, -2.0 * ((a - 1.0) + (a + 1.0) * cos), (a + 1.0) + (a - 1.0) * cos - root],
            ),
            Shape::HighShelf => (
                [a * ((a + 1.0) + (a - 1.0) * cos + root), -2.0 * a * ((a - 1.0) + (a + 1.0) * cos), a * ((a + 1.0) + (a - 1.0) * cos - root)],
                [(a + 1.0) - (a - 1.0) * cos + root, 2.0 * ((a - 1.0) - (a + 1.0) * cos), (a + 1.0) - (a - 1.0) * cos - root],
            ),
        };
        self.b = [b[0] / a_[0], b[1] / a_[0], b[2] / a_[0]];
        self.a = [a_[1] / a_[0], a_[2] / a_[0]];
    }

    fn process(&mut self, side: usize, x: f32) -> f32 {
        let z = &mut self.z[side];
        let y = self.b[0] * x + z[0];
        z[0] = self.b[1] * x - self.a[0] * y + z[1];
        z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// What a band gain of 0 or a kill becomes, in dB.
const KILL_DB: f32 = -60.0;

pub struct Eq {
    rate: f32,
    gain: [f32; 3],
    kill: [bool; 3],
    bands: [Biquad; 3],
    flat: bool,
}

impl Eq {
    pub fn new(rate: u32) -> Self {
        let mut eq = Self { rate: rate as f32, gain: [1.0; 3], kill: [false; 3], bands: Default::default(), flat: true };
        eq.update();
        eq
    }

    /// The same settings at another sample rate.
    pub fn retuned(&self, rate: u32) -> Self {
        let mut eq = Self { rate: rate as f32, gain: self.gain, kill: self.kill, bands: Default::default(), flat: true };
        eq.update();
        eq
    }

    pub fn set_gain(&mut self, band: usize, gain: f32) {
        self.gain[band] = gain;
        self.update();
    }

    pub fn set_kill(&mut self, band: usize, on: bool) {
        self.kill[band] = on;
        self.update();
    }

    fn update(&mut self) {
        self.flat = self.gain.iter().zip(&self.kill).all(|(gain, kill)| *gain == 1.0 && !kill);
        let db = |band: usize| if self.kill[band] || self.gain[band] <= 0.001 { KILL_DB } else { 20.0 * self.gain[band].log10() };
        let (low, mid, high) = (db(0), db(1), db(2));
        self.bands[0].set(Shape::LowShelf, self.rate, 250.0, low, 0.707);
        self.bands[1].set(Shape::Peak, self.rate, 1200.0, mid, 0.6);
        self.bands[2].set(Shape::HighShelf, self.rate, 4500.0, high, 0.707);
    }

    pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        if self.flat {
            return frame;
        }
        let mut out = frame;
        for (side, sample) in out.iter_mut().enumerate() {
            for band in &mut self.bands {
                *sample = band.process(side, *sample);
            }
        }
        out
    }
}

/// The DJ filter: below zero a low-pass closing down, above zero a high-pass closing up.
pub struct DjFilter {
    rate: f32,
    value: f32,
    g: f32,
    k: f32,
    state: [[f32; 2]; 2],
}

impl DjFilter {
    pub fn new(rate: u32) -> Self {
        Self { rate: rate as f32, value: 0.0, g: 0.0, k: 1.0 / 0.8, state: [[0.0; 2]; 2] }
    }

    /// The same setting at another sample rate.
    pub fn retuned(&self, rate: u32) -> Self {
        let mut filter = Self::new(rate);
        filter.set(self.value);
        filter
    }

    pub fn set(&mut self, value: f32) {
        self.value = value;
        let freq = if value < 0.0 { 20_000.0 * 10f32.powf(3.0 * value) } else { 20.0 * 10f32.powf(3.0 * value) };
        self.g = (PI * freq.min(self.rate * 0.45) / self.rate).tan();
    }

    pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        if self.value.abs() < 0.01 {
            return frame;
        }
        let a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
        let (a2, a3) = (self.g * a1, self.g * self.g * a1);
        let mut out = frame;
        for (side, sample) in out.iter_mut().enumerate() {
            let [ic1, ic2] = &mut self.state[side];
            let v3 = *sample - *ic2;
            let v1 = a1 * *ic1 + a2 * v3;
            let v2 = *ic2 + a2 * *ic1 + a3 * v3;
            *ic1 = 2.0 * v1 - *ic1;
            *ic2 = 2.0 * v2 - *ic2;
            *sample = if self.value < 0.0 { v2 } else { *sample - self.k * v1 - v2 };
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energy(filter: &mut impl FnMut([f32; 2]) -> [f32; 2], freq: f32) -> f32 {
        let rate = 44_100.0;
        (0..8820).map(|i| filter([(2.0 * PI * freq * i as f32 / rate).sin(); 2])[0]).skip(4410).map(|x| x * x).sum::<f32>()
    }

    #[test]
    fn a_killed_low_band_removes_the_bass_and_keeps_the_highs() {
        let mut eq = Eq::new(44_100);
        eq.set_kill(0, true);
        let reference = energy(&mut |f| f, 80.0);
        assert!(energy(&mut |f| eq.process(f), 80.0) < reference * 0.01);
        let mut eq = Eq::new(44_100);
        eq.set_kill(0, true);
        assert!(energy(&mut |f| eq.process(f), 6000.0) > energy(&mut |f| f, 6000.0) * 0.9);
    }

    #[test]
    fn the_dj_filter_closes_low_or_high() {
        let mut low = DjFilter::new(44_100);
        low.set(-0.9);
        assert!(energy(&mut |f| low.process(f), 5000.0) < energy(&mut |f| f, 5000.0) * 0.01);
        let mut high = DjFilter::new(44_100);
        high.set(0.9);
        assert!(energy(&mut |f| high.process(f), 100.0) < energy(&mut |f| f, 100.0) * 0.01);
    }
}
