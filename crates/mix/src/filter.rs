// Origin: ~/mint/services/mix-rs/src/filter.rs, unchanged (see PORTING.md).
//! The knobs of a DJ's mixer.
use crate::audio::{Stereo, RATE};

/// The sound under `hz`, without moving it in time, so that the rest is simply what is left over.
pub fn bass(sound: &Stereo, hz: f64) -> Stereo {
    let w = std::f64::consts::TAU * hz / RATE as f64;
    let alpha = w.sin() / std::f64::consts::SQRT_2;
    let a0 = 1.0 + alpha;
    let (b0, a1, a2) = ((1.0 - w.cos()) / 2.0 / a0, -2.0 * w.cos() / a0, (1.0 - alpha) / a0);
    let pass = |line: &mut dyn Iterator<Item = &mut f32>| {
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for value in line {
            let x = f64::from(*value);
            let y = b0 * (x + 2.0 * x1 + x2) - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, x, y1, y);
            *value = y as f32;
        }
    };
    let mut low = sound.clone();
    for channel in &mut low {
        pass(&mut channel.iter_mut());
        pass(&mut channel.iter_mut().rev());
    }
    low
}

#[derive(Clone, Copy)]
pub enum Keep {
    Above,
    Below,
}

/// A filter whose place moves while the music plays. `hz` is asked for at each sample.
pub fn sweep(sound: &mut Stereo, keep: Keep, hz: impl Fn(usize) -> f64) {
    for channel in sound {
        let (mut s1, mut s2) = (0.0f64, 0.0f64);
        let mut g = 0.0;
        for (i, value) in channel.iter_mut().enumerate() {
            if i % 16 == 0 {
                g = (std::f64::consts::PI * hz(i).clamp(10.0, 20_000.0) / RATE as f64).tan();
            }
            // A little resonance, as on a club mixer.
            let k = 1.2;
            let x = f64::from(*value);
            let high = (x - (k + g) * s1 - s2) / (1.0 + g * (g + k));
            let band = g * high + s1;
            let low = g * band + s2;
            s1 = g * high + band;
            s2 = g * band + low;
            *value = match keep {
                Keep::Above => high,
                Keep::Below => low,
            } as f32;
        }
    }
}

/// What to turn each moment down by so that nothing is too loud, smoothly and a little ahead of time.
pub fn limit(sound: &Stereo, most: f32) -> Vec<f32> {
    let length = sound[0].len();
    let ahead = RATE / 200;
    let mut gain: Vec<f32> = (0..length).map(|i| (most / sound[0][i].abs().max(sound[1][i].abs()).max(1e-9)).min(1.0)).collect();
    if gain.iter().all(|g| *g >= 1.0) {
        return gain;
    }
    // Down within 5 ms before the peak, and back up over about a fifth of a second.
    for i in (0..length.saturating_sub(1)).rev() {
        gain[i] = gain[i].min(gain[i + 1] + 1.0 / ahead as f32);
    }
    for i in 1..length {
        gain[i] = gain[i].min(gain[i - 1] + 5.0 / RATE as f32);
    }
    gain
}

/// Turns a sound up and down.
pub fn ride(sound: &mut Stereo, gain: &[f32]) {
    for channel in sound {
        channel.iter_mut().zip(gain).for_each(|(value, gain)| *value *= gain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32) -> Stereo {
        let one: Vec<f32> = (0..RATE).map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin()).collect();
        [one.clone(), one]
    }

    fn size(sound: &Stereo) -> f32 {
        let middle = &sound[0][RATE / 4..RATE * 3 / 4];
        (middle.iter().map(|v| v * v).sum::<f32>() / middle.len() as f32).sqrt()
    }

    #[test]
    fn bass_takes_the_kick_and_leaves_the_voice() {
        assert!(size(&bass(&tone(50.0), 180.0)) > 0.65);
        assert!(size(&bass(&tone(1500.0), 180.0)) < 0.02);
    }

    #[test]
    fn a_sweep_removes_one_side() {
        let mut low = tone(80.0);
        sweep(&mut low, Keep::Above, |_| 1000.0);
        assert!(size(&low) < 0.02);
        let mut high = tone(5000.0);
        sweep(&mut high, Keep::Above, |_| 20.0);
        assert!((size(&high) - 0.707).abs() < 0.02);
    }

    #[test]
    fn nothing_gets_too_loud_and_quiet_parts_stay() {
        let mut sound = tone(440.0);
        for i in 20_000..22_000 {
            sound[0][i] *= 1.8;
        }
        let quiet = sound[0][500];
        let gain = limit(&sound, 1.0);
        ride(&mut sound, &gain);
        assert!(sound[0].iter().all(|v| v.abs() <= 1.0001));
        assert_eq!(sound[0][500], quiet);
    }
}
