//! The Beat This! front end and post-processing (CPJKU `beat_this` 1.1.0, `preprocessing.LogMelSpect`,
//! `inference.split_predict_aggregate` and `model.postprocessor.Postprocessor(type="minimal")`), around a network that
//! maps a log-mel spectrogram to beat and downbeat logits.
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;

use crate::error::AnalysisError;

/// The network listens at this rate, mono.
pub const SAMPLE_RATE: u32 = 22_050;
/// Mel bands per frame.
pub const MELS: usize = 128;
/// Frames a second (hop 441 at 22.05 kHz).
pub const FPS: f64 = 50.0;
const FFT: usize = 1024;
const HOP: usize = 441;
const F_MIN: f64 = 30.0;
const F_MAX: f64 = 11_000.0;
const LOG_MULTIPLIER: f32 = 1000.0;
/// Frames per network call and frames discarded at each edge of a call, as the reference inference does.
pub const CHUNK: usize = 1500;
pub const BORDER: usize = 6;

/// Beat and downbeat logits, one per frame.
pub struct Activations {
    pub beat: Vec<f32>,
    pub downbeat: Vec<f32>,
}

/// The network: `spect` is `frames × MELS`, row-major (the model's `[1, frames, 128]` input); it returns the `beat` and
/// `downbeat` logits (`[1, frames]` each).
pub trait BeatNet: Send + Sync {
    fn run(&self, spect: &[f32], frames: usize) -> Result<Activations, String>;
}

impl<T: BeatNet + ?Sized> BeatNet for Arc<T> {
    fn run(&self, spect: &[f32], frames: usize) -> Result<Activations, String> {
        (**self).run(spect, frames)
    }
}

/// Slaney's mel scale, as `torchaudio.functional.melscale_fbanks(mel_scale="slaney")`.
fn hz_to_mel(hz: f64) -> f64 {
    let (f_sp, min_log_hz, min_log_mel, step) = (200.0 / 3.0, 1000.0, 15.0, (6.4f64).ln() / 27.0);
    if hz >= min_log_hz {
        min_log_mel + (hz / min_log_hz).ln() / step
    } else {
        hz / f_sp
    }
}

fn mel_to_hz(mel: f64) -> f64 {
    let (f_sp, min_log_hz, min_log_mel, step) = (200.0 / 3.0, 1000.0, 15.0, (6.4f64).ln() / 27.0);
    if mel >= min_log_mel {
        min_log_hz * ((mel - min_log_mel) * step).exp()
    } else {
        mel * f_sp
    }
}

/// One triangular filter: its first FFT bin and weights.
struct Filter {
    first: usize,
    weights: Vec<f32>,
}

/// The 128 triangular filters over the 513 bins from 0 to 11025 Hz, unnormalised.
fn filterbank() -> Vec<Filter> {
    let bins = FFT / 2 + 1;
    let nyquist = f64::from(SAMPLE_RATE / 2);
    let freqs: Vec<f64> = (0..bins).map(|i| nyquist * i as f64 / (bins - 1) as f64).collect();
    let (low, high) = (hz_to_mel(F_MIN), hz_to_mel(F_MAX));
    let points: Vec<f64> = (0..MELS + 2).map(|i| mel_to_hz(low + (high - low) * i as f64 / (MELS + 1) as f64)).collect();
    (0..MELS)
        .map(|m| {
            let weight = |f: f64| {
                let down = (f - points[m]) / (points[m + 1] - points[m]);
                let up = (points[m + 2] - f) / (points[m + 2] - points[m + 1]);
                down.min(up).max(0.0)
            };
            let used: Vec<usize> = (0..bins).filter(|&i| weight(freqs[i]) > 0.0).collect();
            let first = used.first().copied().unwrap_or(0);
            let last = used.last().copied().unwrap_or(0);
            Filter { first, weights: (first..=last).map(|i| weight(freqs[i]) as f32).collect() }
        })
        .collect()
}

/// `x[i]` of a signal reflected about its ends (`torch.stft(center=True, pad_mode="reflect")`).
fn reflected(signal: &[f32], i: isize) -> f32 {
    let n = signal.len() as isize;
    if n == 1 {
        return signal[0];
    }
    let period = 2 * (n - 1);
    let mut j = i.rem_euclid(period);
    if j >= n {
        j = period - j;
    }
    signal[j as usize]
}

/// `log1p(1000 · mel(|STFT|))` of mono audio at 22.05 kHz: `1 + len / 441` frames of `MELS` values, row-major.
pub fn spectrogram(mono: &[f32]) -> (Vec<f32>, usize) {
    if mono.is_empty() {
        return (Vec::new(), 0);
    }
    let frames = 1 + mono.len() / HOP;
    // A periodic Hann window; `normalized="frame_length"` is `torch.stft(normalized=True)`: divided by √n_fft.
    let window: Vec<f32> = (0..FFT).map(|n| (0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / FFT as f64).cos()) as f32).collect();
    let norm = (FFT as f32).sqrt();
    let filters = filterbank();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT);
    let mut buffer = vec![Complex32::default(); FFT];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut magnitude = vec![0f32; FFT / 2 + 1];
    let mut out = vec![0f32; frames * MELS];
    for t in 0..frames {
        let start = (t * HOP) as isize - (FFT / 2) as isize;
        for (n, slot) in buffer.iter_mut().enumerate() {
            *slot = Complex32::new(reflected(mono, start + n as isize) * window[n], 0.0);
        }
        fft.process_with_scratch(&mut buffer, &mut scratch);
        for (m, c) in magnitude.iter_mut().zip(&buffer) {
            *m = c.norm() / norm;
        }
        for (filter, slot) in filters.iter().zip(&mut out[t * MELS..(t + 1) * MELS]) {
            let mel: f32 = filter.weights.iter().zip(&magnitude[filter.first..]).map(|(w, m)| w * m).sum();
            *slot = (LOG_MULTIPLIER * mel).ln_1p();
        }
    }
    (out, frames)
}

/// The network over a whole track: calls of `CHUNK` frames that overlap by `BORDER`, zero-padded at the ends, with the
/// `BORDER` frames at each edge of a call discarded and earlier calls winning where they overlap. `checkpoint` runs
/// before each call and `done(i, n)` after it; either can stop the work.
pub fn activations(
    net: &dyn BeatNet,
    spect: &[f32],
    frames: usize,
    checkpoint: &mut dyn FnMut() -> Result<(), AnalysisError>,
    done: &mut dyn FnMut(usize, usize),
) -> Result<Result<Activations, String>, AnalysisError> {
    let step = CHUNK - 2 * BORDER;
    let mut starts: Vec<isize> = (0..).map(|k| k as isize * step as isize - BORDER as isize).take_while(|s| *s < frames as isize - BORDER as isize).collect();
    if frames > step {
        if let Some(last) = starts.last_mut() {
            *last = frames as isize - (CHUNK - BORDER) as isize;
        }
    }
    let mut beat = vec![-1000f32; frames];
    let mut downbeat = vec![-1000f32; frames];
    let mut written = vec![false; frames];
    for (i, &start) in starts.iter().enumerate() {
        checkpoint()?;
        let from = start.max(0) as usize;
        let to = ((start + CHUNK as isize) as usize).min(frames);
        let left = (-start).max(0) as usize;
        let right = (start + CHUNK as isize - frames as isize).clamp(0, BORDER as isize) as usize;
        let length = left + (to - from) + right;
        let mut chunk = vec![0f32; length * MELS];
        chunk[left * MELS..(left + to - from) * MELS].copy_from_slice(&spect[from * MELS..to * MELS]);
        let found = match net.run(&chunk, length) {
            Ok(found) if found.beat.len() == length && found.downbeat.len() == length => found,
            Ok(found) => return Ok(Err(format!("the network returned {} and {} frames for {length}", found.beat.len(), found.downbeat.len()))),
            Err(reason) => return Ok(Err(reason)),
        };
        // Chunk frame `j` is track frame `start + j`; the first call to cover a frame keeps it.
        for j in BORDER..length.saturating_sub(BORDER) {
            let Ok(at) = usize::try_from(start + j as isize) else { continue };
            if at < frames && !written[at] {
                written[at] = true;
                beat[at] = found.beat[j];
                downbeat[at] = found.downbeat[j];
            }
        }
        done(i + 1, starts.len());
    }
    Ok(Ok(Activations { beat, downbeat }))
}

/// Frames that are the maximum within ±3 frames (70 ms) and above probability 0.5, with runs of adjacent ones merged
/// into their running mean.
fn peaks(logits: &[f32]) -> Vec<f64> {
    let picked = (0..logits.len()).filter(|&i| {
        let window = &logits[i.saturating_sub(3)..(i + 4).min(logits.len())];
        logits[i] > 0.0 && window.iter().all(|v| *v <= logits[i])
    });
    let mut merged: Vec<f64> = Vec::new();
    let (mut last, mut count) = (usize::MAX - 1, 0usize);
    for i in picked {
        if count > 0 && i - last <= 1 {
            count += 1;
            let mean = merged.last_mut().expect("a run has a mean");
            *mean += (i as f64 - *mean) / count as f64;
        } else {
            merged.push(i as f64);
            count = 1;
        }
        last = i;
    }
    merged
}

/// Beat and downbeat times in seconds; every downbeat is moved onto its nearest beat.
pub fn beats(found: &Activations) -> (Vec<f64>, Vec<f64>) {
    let beats: Vec<f64> = peaks(&found.beat).into_iter().map(|f| f / FPS).collect();
    let mut downbeats: Vec<f64> = peaks(&found.downbeat)
        .into_iter()
        .filter_map(|f| {
            let at = f / FPS;
            beats.iter().copied().min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
        })
        .collect();
    downbeats.dedup();
    (beats, downbeats)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `torchaudio.transforms.MelSpectrogram` as Beat This! configures it, then `log1p(1000 x)`, on the signal of
    /// `reference_signal` (computed with torch 2.6.0 / torchaudio 2.6.0): `(frame, band, value)`.
    const REFERENCE: [(usize, usize, f32); 12] = [
        (0, 0, 7.508_731),
        (0, 9, 6.043_399),
        (0, 40, 3.917_292),
        (10, 5, 2.895_600),
        (10, 9, 1.859_302),
        (10, 20, 2.119_971),
        (10, 49, 0.020_551),
        (30, 90, 3.864_883),
        (60, 72, 0.003_345),
        (149, 5, 3.480_799),
        (149, 49, 1.271_837),
        (149, 127, 0.527_687),
    ];

    fn reference_signal() -> Vec<f32> {
        let rate = f64::from(SAMPLE_RATE);
        (0..3 * SAMPLE_RATE as usize)
            .map(|n| {
                let t = n as f64 / rate;
                let gate = if n % 11_025 < 2_205 { 1.0 } else { 0.0 };
                (0.5 * (std::f64::consts::TAU * 440.0 * t).sin() + 0.3 * (std::f64::consts::TAU * 97.0 * t).sin() + 0.2 * gate * (std::f64::consts::TAU * 3000.0 * t).sin()) as f32
            })
            .collect()
    }

    #[test]
    fn the_spectrogram_matches_torchaudio() {
        let (spect, frames) = spectrogram(&reference_signal());
        assert_eq!(frames, 1 + 3 * SAMPLE_RATE as usize / HOP);
        for (frame, band, value) in REFERENCE {
            let found = spect[frame * MELS + band];
            assert!((found - value).abs() <= 2e-3 * value.abs().max(1.0), "frame {frame} band {band}: {found} against {value}");
        }
    }

    #[test]
    fn peaks_are_local_maxima_over_one_half_with_neighbours_merged() {
        let mut logits = vec![-5.0f32; 40];
        logits[5] = 2.0;
        // A plateau of two frames becomes their mean.
        logits[15] = 1.0;
        logits[16] = 1.0;
        // Within 3 frames of a stronger one: not a peak.
        logits[25] = 3.0;
        logits[27] = 1.0;
        // Below probability 0.5.
        logits[35] = -0.1;
        assert_eq!(peaks(&logits), vec![5.0, 15.5, 25.0]);
    }

    #[test]
    fn downbeats_move_to_the_nearest_beat() {
        let mut found = Activations { beat: vec![-5.0; 200], downbeat: vec![-5.0; 200] };
        for f in [10, 35, 60, 85, 110, 135] {
            found.beat[f] = 3.0;
        }
        found.downbeat[11] = 2.0;
        found.downbeat[108] = 2.0;
        let (beats, downbeats) = beats(&found);
        assert_eq!(beats, vec![0.2, 0.7, 1.2, 1.7, 2.2, 2.7]);
        assert_eq!(downbeats, vec![0.2, 2.2]);
    }

    /// A network whose logit for each frame is that frame's first mel value, so the aggregation can be followed.
    struct Echo;

    impl BeatNet for Echo {
        fn run(&self, spect: &[f32], frames: usize) -> Result<Activations, String> {
            let first: Vec<f32> = (0..frames).map(|t| spect[t * MELS]).collect();
            Ok(Activations { beat: first.clone(), downbeat: first })
        }
    }

    #[test]
    fn long_tracks_run_in_overlapping_chunks_and_every_frame_is_covered_once() {
        for frames in [1, 700, 1488, 1489, 1500, 4000, 12_345] {
            let spect: Vec<f32> = (0..frames).flat_map(|t| std::iter::repeat_n(t as f32, MELS)).collect();
            let mut calls = 0;
            let found = activations(&Echo, &spect, frames, &mut || Ok(()), &mut |_, _| calls += 1).unwrap().unwrap();
            let expected: Vec<f32> = (0..frames).map(|t| t as f32).collect();
            assert_eq!(found.beat, expected, "{frames} frames");
            assert_eq!(calls, frames.div_ceil(CHUNK - 2 * BORDER).max(1), "{frames} frames");
        }
    }
}
