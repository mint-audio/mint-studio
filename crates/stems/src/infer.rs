//! ONNX sessions and chunked overlap-add separation (ported from the stems spike, itself from Mint's `media-rs`).
use std::path::Path;
use std::sync::Arc;

use ort::session::Session;
use ort::value::Tensor;
use rustfft::{num_complex::Complex32, Fft, FftPlanner};

use crate::audio::Stereo;
use crate::device::Device;
use crate::error::SplitError;
use crate::types::{ErrorCode, ModelMeta};

const WINDOW: usize = 2048;
const HOP: usize = 441;
const FRAMES: usize = 801;
const BINS: usize = WINDOW / 2 + 1;

/// Model families, told apart by their input: time-domain `mix` (HT-Demucs: drums, bass, other, vocals)
/// and spectrogram `mix_spec` (Mel-Band RoFormer: vocals only).
enum Arch {
    Waveform,
    Spectrogram { window: Vec<f32>, forward: Arc<dyn Fft<f32>>, inverse: Arc<dyn Fft<f32>> },
}

pub struct Model {
    session: Session,
    arch: Arch,
    size: usize,
}

/// Stems of one separation pass, in the model's own order: HT-Demucs `[drums, bass, other, voice]`, RoFormer `[voice]`.
pub type Separated = Vec<Stereo>;

pub fn ort_failure(context: &str, error: impl std::fmt::Display) -> SplitError {
    let text = format!("{context}: {error}");
    let lower = text.to_lowercase();
    let code = if lower.contains("memory") || lower.contains("alloc") { ErrorCode::OutOfMemory } else { ErrorCode::ProviderLoadFailed };
    SplitError::new(code, text)
}

impl Model {
    pub fn load(library: &Path, device: &Device, meta: &ModelMeta, weights: &Path) -> Result<Self, SplitError> {
        let session = crate::session::builder(library, device)?.commit_from_file(weights).map_err(|e| ort_failure(&weights.display().to_string(), e))?;
        let input = session.inputs().first().map(|i| i.name().to_owned()).unwrap_or_default();
        let arch = match input.as_str() {
            "mix" => Arch::Waveform,
            "mix_spec" => {
                let mut plan = FftPlanner::new();
                Arch::Spectrogram {
                    window: (0..WINDOW).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos()).collect(),
                    forward: plan.plan_fft_forward(WINDOW),
                    inverse: plan.plan_fft_inverse(WINDOW),
                }
            }
            other => return Err(SplitError::new(ErrorCode::ModelIncompatible, format!("{}: unknown input '{other}'", meta.id))),
        };
        let size = meta.chunk_samples.ok_or_else(|| SplitError::new(ErrorCode::ModelIncompatible, format!("{} has no chunk_samples", meta.id)))?;
        Ok(Self { session, arch, size })
    }

    pub fn chunk_samples(&self) -> usize {
        self.size
    }

    /// Edge fade of overlap-add: a quarter chunk for waveform models, 0.8 s for the spectrogram model.
    fn fade(&self) -> usize {
        match self.arch {
            Arch::Waveform => self.size / 4,
            Arch::Spectrogram { .. } => self.size / 10,
        }
    }

    pub fn run_chunk(&mut self, piece: &Stereo) -> Result<Separated, SplitError> {
        let size = self.size;
        let session = &mut self.session;
        let mut ask = |name: &str, shape: Vec<i64>, data: Vec<f32>, out: &str| -> Result<Vec<f32>, SplitError> {
            let input = Tensor::from_array((shape, data)).map_err(|e| ort_failure("input", e))?;
            let found = session.run(ort::inputs![name => input]).map_err(|e| ort_failure("run", e))?;
            let (_, data) = found[out].try_extract_tensor::<f32>().map_err(|e| ort_failure("output", e))?;
            Ok(data.to_vec())
        };
        let unexpected = || SplitError::new(ErrorCode::ModelIncompatible, "unexpected model output size");
        match &self.arch {
            Arch::Waveform => {
                let stems = ask("mix", vec![1, 2, size as i64], piece.concat(), "stems")?;
                if stems.len() != 8 * size {
                    return Err(unexpected());
                }
                Ok(stems.chunks_exact(2 * size).map(|s| [s[..size].to_vec(), s[size..].to_vec()]).collect())
            }
            Arch::Spectrogram { window, forward, inverse } => {
                let mut spectrum = vec![0f32; 4 * BINS * FRAMES];
                for (c, sound) in piece.iter().enumerate() {
                    analyse(sound, window, forward, &mut spectrum[2 * c * BINS * FRAMES..][..2 * BINS * FRAMES]);
                }
                let found = ask("mix_spec", vec![1, 4, BINS as i64, FRAMES as i64], spectrum, "stems_spec")?;
                if found.len() != 4 * BINS * FRAMES {
                    return Err(unexpected());
                }
                Ok(vec![[0, 1].map(|c| rebuild(&found[2 * c * BINS * FRAMES..][..2 * BINS * FRAMES], window, inverse, size))])
            }
        }
    }
}

impl crate::splitter::Chunker for Model {
    fn chunk_samples(&self) -> usize {
        self.size
    }

    fn fade_samples(&self) -> usize {
        self.fade()
    }

    fn run_chunk(&mut self, piece: &Stereo) -> Result<Separated, SplitError> {
        Model::run_chunk(self, piece)
    }
}

/// Overlap-add of one separation pass: chunks advance by `step` samples and are cross-faded. The state lives outside the
/// session, so a session can be dropped and loaded again between chunks without redoing finished ones.
pub struct Overlap {
    size: usize,
    step: usize,
    length: usize,
    fade: Vec<f32>,
    out: Separated,
    sum: Vec<f32>,
    start: isize,
    done: usize,
    total: usize,
}

impl Overlap {
    pub fn new(size: usize, fade_samples: usize, length: usize, step: usize) -> Self {
        let lead = size - step;
        let fade_len = fade_samples.max(1) as f32;
        Self {
            size,
            step,
            length,
            fade: (0..size).map(|i| ((i.min(size - 1 - i) as f32 + 0.5) / fade_len).min(1.0)).collect(),
            out: Vec::new(),
            sum: vec![0f32; length],
            start: -(lead as isize),
            done: 0,
            total: (length + lead).div_ceil(step),
        }
    }

    pub fn finished(&self) -> bool {
        self.start >= self.length as isize
    }

    /// The next chunk of `song`, zero-padded at both ends.
    pub fn piece(&self, song: &Stereo) -> Stereo {
        [0, 1].map(|c: usize| (0..self.size as isize).map(|i| usize::try_from(self.start + i).ok().and_then(|at| song[c].get(at)).copied().unwrap_or(0.0)).collect())
    }

    /// Adds the stems of the chunk from [`Overlap::piece`] and moves to the next one.
    pub fn add(&mut self, found: &Separated) -> Result<(), SplitError> {
        if found.is_empty() || found.iter().any(|f| f[0].len() != self.size || f[1].len() != self.size) || (!self.out.is_empty() && found.len() != self.out.len()) {
            return Err(SplitError::new(ErrorCode::ModelIncompatible, "unexpected model output size"));
        }
        let length = self.length;
        self.out.resize_with(found.len(), || [vec![0f32; length], vec![0f32; length]]);
        for i in 0..self.size {
            let Ok(at) = usize::try_from(self.start + i as isize) else { continue };
            if at >= length {
                break;
            }
            for (o, f) in self.out.iter_mut().zip(found) {
                o[0][at] += f[0][i] * self.fade[i];
                o[1][at] += f[1][i] * self.fade[i];
            }
            self.sum[at] += self.fade[i];
        }
        self.start += self.step as isize;
        self.done += 1;
        Ok(())
    }

    /// Chunks done and the total.
    pub fn progress(&self) -> (usize, usize) {
        (self.done, self.total)
    }

    pub fn finish(mut self) -> Separated {
        for channel in self.out.iter_mut().flatten() {
            for (s, w) in channel.iter_mut().zip(&self.sum) {
                *s /= w.max(1e-6);
            }
        }
        self.out
    }
}

fn analyse(sound: &[f32], window: &[f32], fft: &Arc<dyn Fft<f32>>, out: &mut [f32]) {
    let (real, imaginary) = out.split_at_mut(BINS * FRAMES);
    let last = sound.len() as isize - 1;
    let mut frame = vec![Complex32::default(); WINDOW];
    for at in 0..FRAMES {
        for (i, v) in frame.iter_mut().enumerate() {
            let mut from = ((at * HOP + i) as isize - (WINDOW / 2) as isize).abs();
            if from > last {
                from = 2 * last - from;
            }
            *v = Complex32::new(sound[from as usize] * window[i], 0.0);
        }
        fft.process(&mut frame);
        for bin in 0..BINS {
            real[bin * FRAMES + at] = frame[bin].re;
            imaginary[bin * FRAMES + at] = frame[bin].im;
        }
    }
}

fn rebuild(spectrum: &[f32], window: &[f32], fft: &Arc<dyn Fft<f32>>, size: usize) -> Vec<f32> {
    let (real, imaginary) = spectrum.split_at(BINS * FRAMES);
    let total = WINDOW + HOP * (FRAMES - 1);
    let (mut out, mut sum) = (vec![0f32; total], vec![0f32; total]);
    let mut frame = vec![Complex32::default(); WINDOW];
    for at in 0..FRAMES {
        for bin in 0..BINS {
            let v = Complex32::new(real[bin * FRAMES + at], imaginary[bin * FRAMES + at]);
            frame[bin] = v;
            if bin > 0 && bin < WINDOW / 2 {
                frame[WINDOW - bin] = v.conj();
            }
        }
        frame[0].im = 0.0;
        frame[WINDOW / 2].im = 0.0;
        fft.process(&mut frame);
        for i in 0..WINDOW {
            out[at * HOP + i] += frame[i].re / WINDOW as f32 * window[i];
            sum[at * HOP + i] += window[i] * window[i];
        }
    }
    (0..size).map(|i| out[i + WINDOW / 2] / sum[i + WINDOW / 2].max(1e-6)).collect()
}
