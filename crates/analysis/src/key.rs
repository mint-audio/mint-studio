//! The key of a track from its harmonic pitch class profile (HPCP) and the Krumhansl–Kessler key profiles.
//!
//! Spectral peaks between 50 Hz and 5 kHz are interpolated to their exact frequency and spread over the nearest pitch
//! classes with a cos² window 4/3 of a semitone wide; each frame's profile is normalised to its largest class, and the
//! frames louder than 1 % of the loudest are summed. The tonic and mode are those whose profile correlates best; the
//! confidence is Mint's (the margin over the runner-up times the correlation), at most 0.85 as the contract asks of DSP.
//! A lone root-position triad (three sounding classes, the loudest its root) is its own key at the lowest confidence.
use rustfft::{num_complex::Complex32, FftPlanner};

use mint_studio_stems::audio::Stereo;

use crate::types::Mode;

const MIN_HZ: f64 = 50.0;
const MAX_HZ: f64 = 5000.0;
const WINDOW_SEMITONES: f64 = 4.0 / 3.0;
/// Peaks this far below the frame's loudest are ignored.
const PEAK_FLOOR: f32 = 1e-3;
const MAX_CONFIDENCE: f64 = 0.85;
const MIN_CONFIDENCE: f64 = 0.08;
/// A pitch class counts as sounding above this share of the summed profile.
const SOUNDING: f64 = 0.07;
/// The confidence of a key read from a lone triad: the lowest a key is given, as one chord hints at its key without
/// proving it.
const TRIAD_CONFIDENCE: f64 = MIN_CONFIDENCE;

const MAJOR: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.6, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub tonic: u8,
    pub mode: Mode,
    pub confidence: f64,
}

/// FFT length: the power of two at or above 0.185 s of audio (8192, 0.186 s, at 44.1 kHz).
fn fft_size(sample_rate: u32) -> usize {
    ((f64::from(sample_rate) * 0.185).round().max(1024.0) as usize).next_power_of_two()
}

/// Summed HPCP of the mono sum `(L + R) / 2` of stereo audio, mixed down frame by frame.
pub fn chroma(pcm: &Stereo, sample_rate: u32) -> [f64; 12] {
    let size = fft_size(sample_rate);
    let hop = size / 2;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(size);
    let window: Vec<f32> = (0..size).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos()).collect();
    let bin_hz = f64::from(sample_rate) / size as f64;
    let (low, high) = ((MIN_HZ / bin_hz).floor().max(1.0) as usize, ((MAX_HZ / bin_hz).ceil() as usize).min(size / 2 - 1));
    let mut frames: Vec<([f64; 12], f64)> = Vec::new();
    let mut buffer = vec![Complex32::default(); size];
    let mut magnitude = vec![0.0f32; size / 2 + 1];
    let mut start = 0;
    let length = pcm[0].len().min(pcm[1].len());
    while start + size <= length {
        let mut power = 0.0f64;
        for (i, (slot, &w)) in buffer.iter_mut().zip(&window).enumerate() {
            let s = (pcm[0][start + i] + pcm[1][start + i]) * 0.5;
            power += f64::from(s) * f64::from(s);
            *slot = Complex32::new(s * w, 0.0);
        }
        power /= size as f64;
        fft.process(&mut buffer);
        for (m, c) in magnitude.iter_mut().zip(&buffer) {
            *m = c.norm();
        }
        let loudest = magnitude[low..=high].iter().copied().fold(0.0f32, f32::max);
        let mut profile = [0.0f64; 12];
        if loudest > 0.0 {
            for k in low..=high {
                let m = magnitude[k];
                if m < loudest * PEAK_FLOOR || m <= magnitude[k - 1] || m < magnitude[k + 1] {
                    continue;
                }
                // Parabolic interpolation on the log magnitude gives the peak's frequency and height.
                let (a, b, c) = (f64::from(magnitude[k - 1].max(1e-12)).ln(), f64::from(m).ln(), f64::from(magnitude[k + 1].max(1e-12)).ln());
                let denominator = a - 2.0 * b + c;
                let offset = if denominator.abs() > 1e-12 { (0.5 * (a - c) / denominator).clamp(-0.5, 0.5) } else { 0.0 };
                let height = (b - 0.25 * (a - c) * offset).exp();
                let hz = (k as f64 + offset) * bin_hz;
                let pitch = 12.0 * (hz / 440.0).log2() + 69.0;
                for (class, value) in profile.iter_mut().enumerate() {
                    let distance = (pitch - class as f64).rem_euclid(12.0);
                    let distance = if distance > 6.0 { distance - 12.0 } else { distance };
                    if distance.abs() < WINDOW_SEMITONES / 2.0 {
                        *value += height * (std::f64::consts::PI * distance / WINDOW_SEMITONES).cos().powi(2);
                    }
                }
            }
        }
        frames.push((profile, power));
        start += hop;
    }
    let loudest = frames.iter().map(|f| f.1).fold(0.0, f64::max);
    let mut sum = [0.0f64; 12];
    for (profile, _) in frames.iter().filter(|f| f.1 > loudest * 0.01) {
        let top = profile.iter().copied().fold(0.0, f64::max);
        if top > 0.0 {
            sum.iter_mut().zip(profile).for_each(|(s, v)| *s += v / top);
        }
    }
    sum
}

/// The key that best fits a summed profile. When only three pitch classes sound and they are a major or minor triad
/// whose root is the loudest (the bass doubles it), the key is that triad's at `TRIAD_CONFIDENCE`. `None` when fewer
/// pitch classes sound, when three do that are not such a triad, or when no key stands out.
pub fn estimate(chroma: &[f64; 12]) -> Option<Estimate> {
    let total: f64 = chroma.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let normalised = chroma.map(|v| v / total);
    let sounding: Vec<usize> = (0..12).filter(|&class| normalised[class] > SOUNDING).collect();
    if sounding.len() == 3 {
        return triad(&normalised, &sounding);
    }
    if sounding.len() < 4 {
        return None;
    }
    let mut candidates = Vec::with_capacity(24);
    for (mode, profile) in [(Mode::Major, MAJOR), (Mode::Minor, MINOR)] {
        let mean = profile.iter().sum::<f64>() / 12.0;
        for tonic in 0..12 {
            let (mut dot, mut a, mut b) = (0.0, 0.0, 0.0);
            for (i, value) in normalised.iter().enumerate() {
                let x = value - 1.0 / 12.0;
                let y = profile[(i + 12 - tonic) % 12] - mean;
                dot += x * y;
                a += x * x;
                b += y * y;
            }
            let denominator = (a * b).sqrt();
            candidates.push((if denominator > 0.0 { dot / denominator } else { 0.0 }, mode, tonic as u8));
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, runner_up) = (candidates[0], candidates[1]);
    let confidence = ((best.0 - runner_up.0) * 2.0).clamp(0.0, 1.0) * best.0.max(0.0);
    if confidence < MIN_CONFIDENCE {
        return None;
    }
    Some(Estimate { tonic: best.2, mode: best.1, confidence: ((confidence * 1.15).min(MAX_CONFIDENCE) * 1000.0).round() / 1000.0 })
}

/// The key of a lone root-position triad: three sounding classes a major or minor triad apart from the loudest.
fn triad(normalised: &[f64; 12], sounding: &[usize]) -> Option<Estimate> {
    let root = *sounding.iter().max_by(|a, b| normalised[**a].total_cmp(&normalised[**b]))?;
    let mut above: Vec<usize> = sounding.iter().map(|class| (class + 12 - root) % 12).collect();
    above.sort_unstable();
    let mode = match above.as_slice() {
        [0, 4, 7] => Mode::Major,
        [0, 3, 7] => Mode::Minor,
        _ => return None,
    };
    Some(Estimate { tonic: root as u8, mode, confidence: TRIAD_CONFIDENCE })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pure_tone_lands_on_its_pitch_class() {
        for (hz, class) in [(440.0, 9), (261.63, 0), (329.63, 4), (98.0, 7)] {
            let tone: Vec<f32> = (0..44_100 * 2).map(|i| (std::f64::consts::TAU * hz * i as f64 / 44_100.0).sin() as f32 * 0.5).collect();
            let profile = chroma(&[tone.clone(), tone], 44_100);
            let top = profile.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
            assert_eq!(top, class, "{hz} Hz: {profile:?}");
        }
    }

    #[test]
    fn the_fft_spans_about_0_19_seconds() {
        assert_eq!(fft_size(44_100), 8192);
        assert_eq!(fft_size(22_050), 4096);
        assert_eq!(fft_size(48_000), 16_384);
    }

    #[test]
    fn the_mono_sum_cancels_opposite_channels() {
        let tone: Vec<f32> = (0..44_100 * 2).map(|i| (std::f64::consts::TAU * 440.0 * i as f64 / 44_100.0).sin() as f32 * 0.5).collect();
        let inverted: Vec<f32> = tone.iter().map(|v| -v).collect();
        assert_eq!(chroma(&[tone, inverted], 44_100), [0.0; 12]);
    }

    #[test]
    fn a_lone_root_position_triad_is_its_own_key_at_the_lowest_confidence() {
        let mut chroma = [0.0; 12];
        // A minor with the root doubled in the bass, and a trace of kick below the floor.
        (chroma[9], chroma[0], chroma[4], chroma[5]) = (48.0, 24.0, 24.0, 3.0);
        assert_eq!(estimate(&chroma), Some(Estimate { tonic: 9, mode: Mode::Minor, confidence: TRIAD_CONFIDENCE }));
        let mut chroma = [0.0; 12];
        (chroma[7], chroma[11], chroma[2]) = (40.0, 23.0, 22.0);
        assert_eq!(estimate(&chroma), Some(Estimate { tonic: 7, mode: Mode::Major, confidence: TRIAD_CONFIDENCE }));
    }

    #[test]
    fn three_classes_that_are_no_root_position_triad_have_no_key() {
        // C major with E in the bass: the loudest class is not the root.
        let mut chroma = [0.0; 12];
        (chroma[4], chroma[0], chroma[7]) = (48.0, 24.0, 24.0);
        assert_eq!(estimate(&chroma), None);
        // A suspended chord (C F G) and a dyad.
        let mut chroma = [0.0; 12];
        (chroma[0], chroma[5], chroma[7]) = (48.0, 24.0, 24.0);
        assert_eq!(estimate(&chroma), None);
        let mut chroma = [0.0; 12];
        (chroma[0], chroma[7]) = (48.0, 24.0);
        assert_eq!(estimate(&chroma), None);
    }

    #[test]
    fn flat_or_empty_profiles_have_no_key() {
        assert!(estimate(&[1.0; 12]).is_none());
        assert!(estimate(&[0.0; 12]).is_none());
    }
}
