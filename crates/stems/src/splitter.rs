//! The splitter interface of `docs/stems.md` and its ONNX Runtime implementation.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::audio::{resample, PcmBuffer, Stereo};
use crate::error::SplitError;
use crate::infer::{Model, Separated};
use crate::policy::{Candidate, Policy};
use crate::registry::Registry;
use crate::types::{ErrorCode, FallbackFrom, Provider, Stage};

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct SplitOptions {
    /// 50, 75 or 100.
    pub hop_percent: u8,
    /// `None` lets the policy choose.
    pub provider: Option<Provider>,
}

pub struct SplitControl<'a> {
    pub progress: Box<dyn Fn(Stage, f32) + 'a>,
    pub cancel: CancelToken,
}

/// What produced a split.
#[derive(Debug, Clone, PartialEq)]
pub struct RunInfo {
    pub provider: Provider,
    pub device: String,
    pub ort_version: String,
    pub fallback_from: Option<FallbackFrom>,
    /// Separation time without loading the models (a batch reuses loaded sessions).
    pub split_seconds: f64,
    pub load_seconds: f64,
}

/// The four stems at the model sample rate; `rest` is the input minus the other three, so they sum to the input.
pub struct Stems {
    pub sample_rate: u32,
    pub voice: Stereo,
    pub drums: Stereo,
    pub bass: Stereo,
    pub rest: Stereo,
    pub info: RunInfo,
}

pub trait Splitter {
    /// Cache model-id: `htdemucs`, `roformer+htdemucs`.
    fn id(&self) -> &str;
    fn split(&self, input: &PcmBuffer, opts: &SplitOptions, ctl: &SplitControl<'_>) -> Result<Stems, SplitError>;
}

pub struct OrtSplitter {
    registry: Arc<Registry>,
    policy: Arc<Policy>,
    model_id: String,
}

impl OrtSplitter {
    pub fn new(registry: Arc<Registry>, policy: Arc<Policy>, model_id: &str) -> Result<Self, SplitError> {
        registry.get(model_id)?;
        Ok(Self { registry, policy, model_id: model_id.to_owned() })
    }

    pub fn sample_rate(&self) -> Result<u32, SplitError> {
        let stages = self.registry.stages(&self.model_id)?;
        stages.first().and_then(|m| m.sample_rate).ok_or_else(|| SplitError::new(ErrorCode::ModelIncompatible, "model has no sample_rate"))
    }

    pub fn default_hop_percent(&self) -> Result<u8, SplitError> {
        Ok(self.registry.stages(&self.model_id)?.first().and_then(|m| m.default_hop_percent).unwrap_or(75))
    }

    /// Runs the model (all pipeline stages) on one candidate provider; the caller decides what a failure means.
    pub fn run_candidate(&self, candidate: &Candidate, input: &PcmBuffer, hop_percent: u8, ctl: &SplitControl<'_>) -> Result<Stems, SplitError> {
        let stages = self.registry.stages(&self.model_id)?;
        let rate = self.sample_rate()?;
        let input = if input.sample_rate == rate { input.clone() } else { resample(input, rate)? };
        let started = Instant::now();
        let count = stages.len();
        let mut voice: Option<Stereo> = None;
        let (mut drums, mut bass): (Option<Stereo>, Option<Stereo>) = (None, None);
        let mut remainder = input.channels.clone();
        let mut load_seconds = 0.0;
        (ctl.progress)(Stage::Load, 0.0);
        for (index, meta) in stages.iter().enumerate() {
            let weights = self.registry.weights_path(meta)?;
            let loading = Instant::now();
            let mut model = Model::load(&candidate.library, &candidate.device, meta, &weights)?;
            load_seconds += loading.elapsed().as_secs_f64();
            (ctl.progress)(Stage::Load, 1.0);
            let step = (model.chunk_samples() * usize::from(hop_percent) / 100).max(1);
            let found: Separated = model.separate(&remainder, step, &mut |done, total| {
                (ctl.progress)(Stage::Split, ((index as f32) + done as f32 / total as f32) / count as f32);
                !ctl.cancel.is_cancelled()
            })?;
            drop(model);
            let mut found = found.into_iter();
            match found.len() {
                4 => {
                    let (d, b, _other, v) = (found.next(), found.next(), found.next(), found.next());
                    drums = drums.or(d);
                    bass = bass.or(b);
                    voice = voice.or(v);
                }
                _ => voice = voice.or(found.next()),
            }
            if let Some(voice) = &voice {
                remainder = subtract(&input.channels, &[voice]);
            }
        }
        let silence = || [vec![0f32; input.frames()], vec![0f32; input.frames()]];
        let (voice, drums, bass) = (voice.unwrap_or_else(silence), drums.unwrap_or_else(silence), bass.unwrap_or_else(silence));
        let rest = subtract(&input.channels, &[&voice, &drums, &bass]);
        let info = RunInfo {
            provider: candidate.provider,
            device: candidate.device.name.clone(),
            ort_version: candidate.ort_version.clone(),
            fallback_from: None,
            split_seconds: started.elapsed().as_secs_f64() - load_seconds,
            load_seconds,
        };
        Ok(Stems { sample_rate: rate, voice, drums, bass, rest, info })
    }
}

fn subtract(whole: &Stereo, parts: &[&Stereo]) -> Stereo {
    [0, 1].map(|c| {
        let mut out = whole[c].clone();
        for part in parts {
            for (o, p) in out.iter_mut().zip(&part[c]) {
                *o -= p;
            }
        }
        out
    })
}

impl Splitter for OrtSplitter {
    fn id(&self) -> &str {
        &self.model_id
    }

    /// Follows the policy; a provider that fails is reported in `info.fallback_from` and the next candidate runs.
    fn split(&self, input: &PcmBuffer, opts: &SplitOptions, ctl: &SplitControl<'_>) -> Result<Stems, SplitError> {
        let cancelled = || ctl.cancel.is_cancelled();
        let plan = self.policy.plan(&self.model_id, opts.provider, &cancelled)?;
        let mut fallback = plan.first_failure();
        let mut last_error = None;
        for candidate in &plan.candidates {
            match self.run_candidate(candidate, input, opts.hop_percent, ctl) {
                Ok(mut stems) => {
                    stems.info.fallback_from = fallback;
                    return Ok(stems);
                }
                Err(e) if e.code == ErrorCode::Cancelled => return Err(e),
                Err(e) => {
                    if candidate.provider.is_gpu() {
                        fallback = Some(FallbackFrom { provider: candidate.provider, error_code: e.code, reason: e.message.clone() });
                    }
                    last_error = Some(e);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| SplitError::new(ErrorCode::ProviderLoadFailed, "no provider")))
    }
}
