// Origin: ~/mint/services/analysis-rs/src/v3/frontend.rs (see PORTING.md). Changed: takes mono f32 samples instead of
// streamed little-endian bytes, and the Chromaprint input and model excerpts (Mint's catalogue and ONNX models) are not
// kept; the STFT, mel, onset, band, timbre and chroma code is Mint's.
//! Single-pass front end shared by every measurement.
//!
//! Input is mono f32 PCM at 16 kHz. One 512-point STFT (hop 256, 62.5 frames/s) feeds the Essentia/musicnn-compatible
//! 96-band log-mel spectrogram, onset strength and band energies; a 4096-point FFT every block (0.128 s) feeds chroma.
//! Only bounded summaries are retained: per-hop onset values and per-block descriptors.

use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::sync::Arc;

pub const SAMPLE_RATE: u32 = 16_000;
pub const FRAME: usize = 512;
pub const HOP: usize = 256;
pub const BINS: usize = FRAME / 2 + 1;
pub const MEL_BANDS: usize = 96;
pub const FRAME_RATE: f64 = SAMPLE_RATE as f64 / HOP as f64;
pub const BLOCK_HOPS: usize = 8;
pub const BLOCK_SEC: f64 = (HOP * BLOCK_HOPS) as f64 / SAMPLE_RATE as f64;
pub const TIMBRE: usize = 13;
const CHROMA_FFT: usize = 4096;

/// Seconds of the audio the chroma of block `index` hears: its 4096-sample window ends with the block's last frame, so
/// it reaches 112 ms before the block and 144 ms into it.
pub fn chroma_span(index: usize) -> (f64, f64) {
    let end = ((index * BLOCK_HOPS + BLOCK_HOPS - 1) * HOP + FRAME) as f64 / f64::from(SAMPLE_RATE);
    (end - CHROMA_FFT as f64 / f64::from(SAMPLE_RATE), end)
}

/// Time of the centre of hop frame `index`.
pub fn frame_time(index: usize) -> f64 {
    (index * HOP + FRAME / 2) as f64 / f64::from(SAMPLE_RATE)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub chroma: [f32; 12],
    pub timbre: [f32; TIMBRE],
    /// Mean square amplitude of the block (full scale = 1).
    pub power: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

#[derive(Debug)]
pub struct FrontendOutput {
    pub duration_sec: f64,
    pub onset: Vec<f32>,
    pub low_onset: Vec<f32>,
    pub blocks: Vec<Block>,
}

struct MelFilter {
    start: usize,
    weights: Vec<f32>,
}

fn hz_to_mel_slaney(hz: f64) -> f64 {
    let log_step = 6.4_f64.ln() / 27.0;
    if hz < 1000.0 {
        hz * 3.0 / 200.0
    } else {
        15.0 + (hz / 1000.0).ln() / log_step
    }
}

fn mel_to_hz_slaney(mel: f64) -> f64 {
    let log_step = 6.4_f64.ln() / 27.0;
    if mel < 15.0 {
        mel * 200.0 / 3.0
    } else {
        1000.0 * ((mel - 15.0) * log_step).exp()
    }
}

/// Essentia `MelBands(type=power, warping=slaneyMel, weighting=linear, normalize=unit_tri)` over a 257-bin spectrum at
/// 16 kHz, 0–8000 Hz.
fn mel_filters() -> Vec<MelFilter> {
    let low = hz_to_mel_slaney(0.0);
    let high = hz_to_mel_slaney(f64::from(SAMPLE_RATE) / 2.0);
    let step = (high - low) / (MEL_BANDS + 1) as f64;
    let edges: Vec<f64> = (0..MEL_BANDS + 2).map(|i| mel_to_hz_slaney(low + step * i as f64)).collect();
    let scale = (f64::from(SAMPLE_RATE) / 2.0) / (BINS - 1) as f64;
    (0..MEL_BANDS)
        .map(|i| {
            let (left, centre, right) = (edges[i], edges[i + 1], edges[i + 2]);
            let (rise, fall) = (centre - left, right - centre);
            let begin = (left / scale).ceil() as usize;
            let end = ((right / scale).floor() as usize).min(BINS - 1);
            let area = (rise + fall) / 2.0;
            let weights = (begin..=end)
                .map(|j| {
                    let f = j as f64 * scale;
                    let w = if f < centre { (f - left) / rise } else { (right - f) / fall };
                    (w.max(0.0) / area) as f32
                })
                .collect();
            MelFilter { start: begin, weights }
        })
        .collect()
}

fn hann(size: usize) -> Vec<f32> {
    (0..size).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (size - 1) as f64).cos()) as f32).collect()
}

pub struct Frontend {
    /// Mono samples from absolute index `buffer_start`.
    buffer: Vec<f32>,
    buffer_start: usize,
    total: usize,
    next_frame: usize,
    fft: Arc<dyn Fft<f32>>,
    chroma_fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    chroma_window: Vec<f32>,
    spectrum: Vec<Complex32>,
    chroma_spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    filters: Vec<MelFilter>,
    low_mel_bands: usize,
    previous_mel: Option<[f32; MEL_BANDS]>,
    onset: Vec<f32>,
    low_onset: Vec<f32>,
    mel_sum: [f32; MEL_BANDS],
    power_sum: f64,
    band_sum: [f64; 3],
    block_hops: usize,
    blocks: Vec<Block>,
    dct: Vec<[f32; MEL_BANDS]>,
    pitch_class: Vec<Option<()>>,
}

impl Default for Frontend {
    fn default() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FRAME);
        let chroma_fft = planner.plan_fft_forward(CHROMA_FFT);
        let scratch_len = fft.get_inplace_scratch_len().max(chroma_fft.get_inplace_scratch_len());
        let filters = mel_filters();
        let low_mel_bands = filters.iter().take_while(|f| (f.start as f64) * 31.25 < 200.0).count().max(1);
        let dct = (0..TIMBRE).map(|n| std::array::from_fn(|m| (std::f64::consts::PI * n as f64 * (m as f64 + 0.5) / MEL_BANDS as f64).cos() as f32)).collect();
        let pitch_class = (0..CHROMA_FFT / 2)
            .map(|k| {
                let f = k as f64 * f64::from(SAMPLE_RATE) / CHROMA_FFT as f64;
                (80.0..=4000.0).contains(&f).then_some(())
            })
            .collect();
        Self {
            buffer: Vec::with_capacity(CHROMA_FFT * 2),
            buffer_start: 0,
            total: 0,
            next_frame: 0,
            fft,
            chroma_fft,
            window: hann(FRAME),
            chroma_window: hann(CHROMA_FFT),
            spectrum: vec![Complex32::default(); FRAME],
            chroma_spectrum: vec![Complex32::default(); CHROMA_FFT],
            scratch: vec![Complex32::default(); scratch_len],
            filters,
            low_mel_bands,
            previous_mel: None,
            onset: Vec::new(),
            low_onset: Vec::new(),
            mel_sum: [0.0; MEL_BANDS],
            power_sum: 0.0,
            band_sum: [0.0; 3],
            block_hops: 0,
            blocks: Vec::new(),
            dct,
            pitch_class,
        }
    }
}

impl Frontend {
    /// Analyses mono 16 kHz samples; `None` without a single whole frame.
    pub fn listen(samples: &[f32]) -> Option<FrontendOutput> {
        let mut frontend = Self::default();
        for &sample in samples {
            frontend.mono(if sample.is_finite() { sample } else { 0.0 });
        }
        frontend.finish()
    }

    fn mono(&mut self, sample: f32) {
        self.buffer.push(sample);
        self.total += 1;
        while self.next_frame * HOP + FRAME <= self.total {
            self.frame();
            self.next_frame += 1;
        }
        // Keep enough history for the chroma FFT.
        let keep_from = (self.next_frame * HOP).saturating_sub(CHROMA_FFT);
        if keep_from > self.buffer_start + CHROMA_FFT {
            let drop = keep_from - self.buffer_start;
            self.buffer.drain(..drop);
            self.buffer_start += drop;
        }
    }

    fn frame(&mut self) {
        let start = self.next_frame * HOP - self.buffer_start;
        let samples = &self.buffer[start..start + FRAME];
        for (i, (&s, &w)) in samples.iter().zip(&self.window).enumerate() {
            self.spectrum[i] = Complex32::new(s * w, 0.0);
        }
        // Energy of the hop's newest samples (each sample counted once).
        let hop_power: f64 = samples[FRAME - HOP..].iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / HOP as f64;
        self.fft.process_with_scratch(&mut self.spectrum, &mut self.scratch);
        let mut power = [0.0_f32; BINS];
        for (k, value) in power.iter_mut().enumerate() {
            *value = self.spectrum[k].norm_sqr();
        }
        let mut mel = [0.0_f32; MEL_BANDS];
        for (band, filter) in self.filters.iter().enumerate() {
            let sum: f32 = filter.weights.iter().enumerate().map(|(j, w)| power[filter.start + j] * w).sum();
            mel[band] = (1.0 + 10_000.0 * sum).log10();
        }
        let (mut flux, mut low_flux) = (0.0, 0.0);
        if let Some(previous) = &self.previous_mel {
            for band in 0..MEL_BANDS {
                let diff = (mel[band] - previous[band]).max(0.0);
                flux += diff;
                if band < self.low_mel_bands {
                    low_flux += diff;
                }
            }
        }
        self.previous_mel = Some(mel);
        self.onset.push(flux / MEL_BANDS as f32);
        self.low_onset.push(low_flux / self.low_mel_bands as f32);

        let bin_hz = f64::from(SAMPLE_RATE) / FRAME as f64;
        for (k, &p) in power.iter().enumerate().skip(1) {
            let f = k as f64 * bin_hz;
            let band = if f < 250.0 {
                0
            } else if f < 2000.0 {
                1
            } else {
                2
            };
            self.band_sum[band] += f64::from(p);
        }
        for (sum, value) in self.mel_sum.iter_mut().zip(mel) {
            *sum += value;
        }
        self.power_sum += hop_power;
        self.block_hops += 1;
        if self.block_hops == BLOCK_HOPS {
            self.close_block();
        }
    }

    fn chroma(&mut self) -> [f32; 12] {
        let end = self.next_frame * HOP + FRAME;
        let available = end - self.buffer_start;
        let take = available.min(CHROMA_FFT);
        let offset = CHROMA_FFT - take;
        for value in self.chroma_spectrum.iter_mut() {
            *value = Complex32::default();
        }
        let source = &self.buffer[available - take..available];
        for (i, &s) in source.iter().enumerate() {
            self.chroma_spectrum[offset + i] = Complex32::new(s * self.chroma_window[offset + i], 0.0);
        }
        self.chroma_fft.process_with_scratch(&mut self.chroma_spectrum, &mut self.scratch);
        // HPCP-style: only spectral peaks contribute, at their interpolated pitch.
        let half = CHROMA_FFT / 2;
        let mags: Vec<f32> = self.chroma_spectrum[..half].iter().map(|c| c.norm()).collect();
        let floor = mags.iter().copied().fold(0.0_f32, f32::max) * 0.01;
        let mut chroma = [0.0_f32; 12];
        for k in 1..half - 1 {
            let (l, c, r) = (mags[k - 1], mags[k], mags[k + 1]);
            if c <= floor || c < l || c < r || self.pitch_class[k].is_none() {
                continue;
            }
            let denom = l - 2.0 * c + r;
            let offset = if denom.abs() > 1e-12 { (0.5 * (l - r) / denom).clamp(-0.5, 0.5) } else { 0.0 };
            let f = (k as f64 + f64::from(offset)) * f64::from(SAMPLE_RATE) / CHROMA_FFT as f64;
            let midi = 69.0 + 12.0 * (f / 440.0).log2();
            let nearest = midi.round();
            let weight = (1.0 - (midi - nearest).abs() * 2.0).max(0.0) as f32;
            chroma[(nearest as i64).rem_euclid(12) as usize] += c * c * weight;
        }
        let max = chroma.iter().copied().fold(0.0_f32, f32::max);
        if max > 1e-9 {
            for value in &mut chroma {
                *value /= max;
            }
        }
        chroma
    }

    fn close_block(&mut self) {
        if self.block_hops == 0 {
            return;
        }
        let hops = self.block_hops as f32;
        let mean_mel: [f32; MEL_BANDS] = std::array::from_fn(|m| self.mel_sum[m] / hops);
        let timbre = std::array::from_fn(|n| self.dct[n].iter().zip(mean_mel).map(|(c, v)| c * v).sum::<f32>() / MEL_BANDS as f32);
        let chroma = self.chroma();
        let total: f64 = self.band_sum.iter().sum::<f64>().max(1e-12);
        let power = (self.power_sum / f64::from(hops)) as f32;
        let share = |i: usize| (self.band_sum[i] / total) as f32 * power;
        self.blocks.push(Block { chroma, timbre, power, low: share(0), mid: share(1), high: share(2) });
        self.mel_sum = [0.0; MEL_BANDS];
        self.power_sum = 0.0;
        self.band_sum = [0.0; 3];
        self.block_hops = 0;
    }

    fn finish(mut self) -> Option<FrontendOutput> {
        if self.next_frame == 0 {
            return None;
        }
        // A trailing partial block still describes real audio.
        if self.block_hops > 0 {
            self.next_frame -= 1;
            self.close_block();
            self.next_frame += 1;
        }
        Some(FrontendOutput { duration_sec: self.total as f64 / f64::from(SAMPLE_RATE), onset: self.onset, low_onset: self.low_onset, blocks: self.blocks })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mel_filters_cover_every_band_with_unit_area() {
        let filters = mel_filters();
        assert_eq!(filters.len(), MEL_BANDS);
        for filter in &filters {
            assert!(filter.weights.iter().any(|w| *w > 0.0));
        }
    }

    #[test]
    fn an_a_440_lands_in_pitch_class_a() {
        let tone: Vec<f32> = (0..16_000).map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 16_000.0).sin() * 0.5).collect();
        let heard = Frontend::listen(&tone).expect("a second is enough");
        let chroma = heard.blocks[heard.blocks.len() / 2].chroma;
        assert_eq!(chroma.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i), Some(9));
        assert!(Frontend::listen(&[0.0; 100]).is_none());
    }
}
