//! Tempo and beat grid of a decoded track.
//!
//! `crates/mix` can only refine a grid it is given (`grid::fit`) and ships no tempo finder, so this module finds the first
//! estimate from the onset curve, then lets `fit` slide it onto the drum hits. Key detection does not exist yet.
use mint_studio_mix::audio::{Stereo, RATE};
use mint_studio_mix::grid::{fit, Onsets, HOP};

const MIN_BPM: f64 = 70.0;
const MAX_BPM: f64 = 180.0;
const PREFERRED_BPM: f64 = 120.0;
/// Seconds of the middle of the song that `fit` looks at.
const FIT_WINDOW: f64 = 30.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub bpm: f64,
    /// Seconds from the start, ascending.
    pub beats: Vec<f64>,
    pub downbeat_index: u32,
    /// 0 to 1, from `fit` when it could run.
    pub trust: Option<f64>,
}

#[derive(Debug, PartialEq)]
pub enum AnalysisError {
    TooShort,
    NoBeat,
}

impl std::fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AnalysisError::TooShort => "the track is too short to find a tempo",
            AnalysisError::NoBeat => "no steady beat was found",
        })
    }
}

fn at(values: &[f32], x: f64) -> f64 {
    let (i, frac) = (x.floor() as usize, x.fract());
    match (values.get(i), values.get(i + 1)) {
        (Some(a), Some(b)) => f64::from(*a) * (1.0 - frac) + f64::from(*b) * frac,
        (Some(a), None) => f64::from(*a),
        _ => 0.0,
    }
}

/// Sum of the onset curve at `phase + k * period` (all in curve steps).
fn comb(values: &[f32], phase: f64, period: f64) -> f64 {
    let (mut sum, mut x) = (0.0, phase);
    while x < values.len() as f64 {
        sum += at(values, x);
        x += period;
    }
    sum
}

fn best_phase(values: &[f32], period: f64) -> (f64, f64) {
    let steps = period.ceil() as usize;
    (0..steps).map(|p| (p as f64, comb(values, p as f64, period))).fold((0.0, f64::MIN), |best, now| if now.1 > best.1 { now } else { best })
}

/// `sound` must be 44.1 kHz stereo (`mint_studio_mix::audio::RATE`).
pub fn analyse(sound: &Stereo) -> Result<Analysis, AnalysisError> {
    let frames = sound[0].len();
    let seconds = frames as f64 / RATE as f64;
    if seconds < 8.0 {
        return Err(AnalysisError::TooShort);
    }
    let onsets = Onsets::of(sound, 0, frames);
    let values = &onsets.values;
    if onsets.mean() <= 1e-6 {
        return Err(AnalysisError::NoBeat);
    }
    let step_seconds = HOP as f64 / RATE as f64;
    let steps_per_minute = 60.0 / step_seconds;

    // Which tempo makes the onsets repeat; a mild preference for 120 settles octave doubts.
    let mut best = (0.0, PREFERRED_BPM);
    let mut bpm = MIN_BPM;
    while bpm <= MAX_BPM {
        let lag = steps_per_minute / bpm;
        let repeat: f64 = (0..values.len()).step_by(2).map(|i| f64::from(values[i]) * (at(values, i as f64 + lag) + at(values, i as f64 + 2.0 * lag))).sum();
        let prior = (-((bpm / PREFERRED_BPM).ln().powi(2)) / (2.0 * 0.45 * 0.45)).exp();
        if repeat * prior > best.0 {
            best = (repeat * prior, bpm);
        }
        bpm += 0.25;
    }
    if best.0 <= 0.0 {
        return Err(AnalysisError::NoBeat);
    }

    // Tempo to a hundredth of a beat per minute, judged over the whole song so that it does not drift.
    let (mut tempo, mut phase) = (best.1, 0.0);
    for width in [0.25, 0.05, 0.01] {
        let mut candidate = tempo - 10.0 * width;
        let mut top = (f64::MIN, tempo, 0.0);
        while candidate <= tempo + 10.0 * width {
            let (p, score) = best_phase(values, steps_per_minute / candidate);
            if score > top.0 {
                top = (score, candidate, p);
            }
            candidate += width;
        }
        (tempo, phase) = (top.1, top.2);
    }

    let period = steps_per_minute / tempo;
    let mut beats: Vec<f64> = (0..).map(|k| (phase + k as f64 * period) * step_seconds + onsets.start as f64 / RATE as f64).take_while(|t| *t < seconds).collect();

    // Slide the grid onto the drum hits where the song is most likely steady.
    let middle = seconds / 2.0;
    let (from, to) = ((middle - FIT_WINDOW / 2.0).max(0.0), (middle + FIT_WINDOW / 2.0).min(seconds));
    let mut trust = None;
    if let Some(grid) = fit(&onsets.part(from * RATE as f64, to * RATE as f64), &beats, beats[0], from, to) {
        trust = Some(grid.trust);
        let origin = grid.origin / RATE as f64;
        let beat = 60.0 / tempo;
        let nearest = beats.iter().copied().min_by(|a, b| (a - origin).abs().total_cmp(&(b - origin).abs())).unwrap_or(origin);
        let shift = origin - nearest;
        if shift.abs() < beat / 4.0 {
            beats.iter_mut().for_each(|t| *t += shift);
            if beats[0] < 0.0 {
                beats.remove(0);
            }
        }
    }
    if beats.len() < 2 {
        return Err(AnalysisError::NoBeat);
    }

    // The bar starts where the onsets are strongest, out of four.
    let strength = |i: usize| at(values, (beats[i] - onsets.start as f64 / RATE as f64) / step_seconds);
    let downbeat_index = (0..4.min(beats.len())).max_by(|a, b| (*a..beats.len()).step_by(4).map(strength).sum::<f64>().total_cmp(&(*b..beats.len()).step_by(4).map(strength).sum::<f64>())).unwrap_or(0) as u32;
    Ok(Analysis { bpm: tempo, beats, downbeat_index, trust })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kicks (decaying 60 Hz bursts) every beat at `bpm`, the first at `offset` seconds, with off-beat hats.
    fn clicks(bpm: f64, offset: f64, seconds: f64) -> Stereo {
        let frames = (seconds * RATE as f64) as usize;
        let mut sound = [vec![0.0f32; frames], vec![0.0f32; frames]];
        let beat = 60.0 / bpm;
        let mut k = 0;
        loop {
            let start = ((offset + k as f64 * beat) * RATE as f64) as usize;
            if start + 4000 >= frames {
                break;
            }
            let loud = if k % 4 == 0 { 1.0 } else { 0.7 };
            for i in 0..4000 {
                let v = loud * (-(i as f32) / 600.0).exp() * (std::f32::consts::TAU * 60.0 * i as f32 / RATE as f32).sin();
                sound[0][start + i] += v;
                sound[1][start + i] += v;
            }
            let hat = start + (beat * RATE as f64 / 2.0) as usize;
            if hat + 300 < frames {
                for i in 0..300 {
                    let v = 0.2 * (-(i as f32) / 80.0).exp() * if i % 2 == 0 { 1.0 } else { -1.0 };
                    sound[0][hat + i] += v;
                    sound[1][hat + i] += v;
                }
            }
            k += 1;
        }
        sound
    }

    #[test]
    fn finds_the_tempo_and_the_first_beat() {
        let found = analyse(&clicks(124.0, 0.31, 60.0)).unwrap();
        assert!((found.bpm - 124.0).abs() < 0.3, "bpm {}", found.bpm);
        let drift = (found.beats[0] - 0.31).rem_euclid(60.0 / 124.0);
        assert!(drift.min(60.0 / 124.0 - drift) < 0.02, "first beat {}", found.beats[0]);
        assert!(found.beats.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(found.downbeat_index, 0);
    }

    #[test]
    fn silence_has_no_beat_and_a_clip_is_too_short() {
        assert_eq!(analyse(&[vec![0.0; RATE * 20], vec![0.0; RATE * 20]]), Err(AnalysisError::NoBeat));
        assert_eq!(analyse(&[vec![0.0; RATE], vec![0.0; RATE]]), Err(AnalysisError::TooShort));
    }
}
