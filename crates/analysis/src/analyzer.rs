//! `Analyzer::analyse`: decode once, then the mix waveform, loudness, grid, key and sections, cached per track hash.
use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use mint_studio_mix::audio::RATE;
use mint_studio_stems::audio::{decode_track, resample, DecodedTrack, PcmBuffer, Stereo};
use serde::{Deserialize, Serialize};

use crate::beatnet;
use crate::cache::{write_atomic, Cache, EntryLock, Installed, RESULT, WAVEFORM_MIX};
use crate::error::{AnalysisError, ErrorCode};
use crate::grid::{self, Power, Rhythm};
use crate::key;
use crate::loudness::{self, DEFAULT_TARGET_LUFS};
use crate::models::{Model, ModelSet};
use crate::stems;
use crate::types::{is_model_id, is_track_hash, AnalysisResult, Fallback, FallbackPart, Key, Loudness, Models, Source, SCHEMA_VERSION};
use crate::waveform;

/// Generation of the algorithms; bumped whenever any output for the same PCM and models changes.
pub const ANALYSIS_VERSION: u32 = 7;

pub enum Input {
    /// A file, decoded through `mint_studio_stems::audio::decode_track`. A known `track_hash` lets a cached result be
    /// returned before decoding.
    Path { path: PathBuf, track_hash: Option<String> },
    /// A track the stems crate already decoded and hashed; it is neither decoded nor hashed again.
    Decoded(Arc<DecodedTrack>),
}

/// A stems cache entry of the track, by model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StemsRef {
    pub model_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// −30…−5 LUFS.
    pub target_lufs: f64,
    /// The stems entry whose voice stem sets `has_voice`; without it the newest finished entry of the track, if any.
    pub voice: Option<StemsRef>,
    /// Analyse even when a current result is cached.
    pub force: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { target_lufs: DEFAULT_TARGET_LUFS, voice: None, force: false }
    }
}

/// Cooperative cancellation, checked between stages and while waiting for the entry's lock.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Decode,
    Waveform,
    Loudness,
    Grid,
    Key,
    Sections,
    Write,
}

impl Stage {
    /// The job's fraction once this stage is done.
    pub fn done_fraction(self) -> f32 {
        match self {
            Stage::Decode => 0.10,
            Stage::Waveform => 0.15,
            Stage::Loudness => 0.20,
            Stage::Grid => 0.75,
            Stage::Key => 0.85,
            Stage::Sections => 0.95,
            Stage::Write => 1.0,
        }
    }
}

pub struct Control {
    /// `(stage, fraction of the whole job)`, monotonic: after each stage, and within `grid` after each model chunk.
    pub progress: Box<dyn Fn(Stage, f32) + Send + Sync>,
    /// The track hash, once `waveform-mix.v2.bin` is in place.
    pub waveform_ready: Box<dyn Fn(&str) + Send + Sync>,
    pub cancel: CancelToken,
}

impl Default for Control {
    fn default() -> Self {
        Self { progress: Box::new(|_, _| {}), waveform_ready: Box::new(|_| {}), cancel: CancelToken::default() }
    }
}

/// Where a job may wait between stages and model chunks: the queue suspends batch jobs there.
pub(crate) trait Gate: Sync {
    /// Returns once the job may go on (the time spent here is not the job's), true when it waited. `release` is called
    /// before waiting, so a suspended job holds no entry lock.
    fn pass(&self, release: &mut dyn FnMut()) -> bool;
    /// The job's decoded track, once it has one: its real hash and the `Arc` a joining job can take.
    fn decoded(&self, track: &Arc<DecodedTrack>);
}

/// No waiting: a job outside the queue.
struct Open;

impl Gate for Open {
    fn pass(&self, _release: &mut dyn FnMut()) -> bool {
        false
    }

    fn decoded(&self, _track: &Arc<DecodedTrack>) {}
}

/// Called once with the decoded track when a job has it, so a split of the same track can take it without decoding.
pub type OnDecoded = Box<dyn FnOnce(Arc<DecodedTrack>) + Send>;

/// What a job did, for the queue's `analysis.done`.
pub(crate) struct Outcome {
    pub result: AnalysisResult,
    pub cached: bool,
    pub fallback_from: Vec<Fallback>,
}

/// The entry lock of a job, once taken, and the entry's track hash.
struct Held {
    hash: String,
    lock: Option<EntryLock>,
}

/// One job: its control, gate and entry lock.
struct Run<'a> {
    analyzer: &'a Analyzer,
    installed: &'a Installed,
    opts: &'a Options,
    ctl: &'a Control,
    gate: &'a dyn Gate,
    held: RefCell<Option<Held>>,
    /// A current result another job wrote while this one was suspended: this job's result.
    superseded: RefCell<Option<AnalysisResult>>,
}

impl Run<'_> {
    /// Cancel and suspension. A job suspended while it holds the entry lock gives the lock up, takes it again when it
    /// resumes and re-reads the cache; a current result written meanwhile ends the job with that result.
    fn checkpoint(&self) -> Result<(), AnalysisError> {
        let waited = self.gate.pass(&mut || {
            if let Some(held) = self.held.borrow_mut().as_mut() {
                held.lock = None;
            }
        });
        if self.ctl.cancel.is_cancelled() {
            return Err(AnalysisError::cancelled());
        }
        if waited {
            if let Some(held) = self.held.borrow_mut().as_mut() {
                held.lock = Some(self.analyzer.cache.lock(&held.hash, &self.ctl.cancel)?);
                if let Some(result) = self.analyzer.current(&held.hash, self.installed, self.opts) {
                    *self.superseded.borrow_mut() = Some(result);
                    return Err(AnalysisError::cancelled());
                }
            }
        }
        Ok(())
    }

    fn finished(&self, stage: Stage) -> Result<(), AnalysisError> {
        (self.ctl.progress)(stage, stage.done_fraction());
        self.checkpoint()
    }
}

/// Of the grid stage's share, the DSP tracker takes this much before a beat model runs.
const DSP_SHARE_OF_GRID: f32 = 0.35;

/// Mean power of the mono sum of stereo PCM between two times.
struct StereoPower<'a> {
    pcm: &'a Stereo,
    rate: f64,
}

impl Power for StereoPower<'_> {
    fn between(&self, from: f64, to: f64) -> f64 {
        let frames = self.pcm[0].len();
        let (a, b) = (((from * self.rate) as usize).min(frames), ((to * self.rate) as usize).min(frames));
        let sum: f64 = self.pcm[0][a..b.max(a)].iter().zip(&self.pcm[1][a..b.max(a)]).map(|(l, r)| (f64::from(*l) + f64::from(*r)).powi(2) / 4.0).sum();
        sum / (b.saturating_sub(a)).max(1) as f64
    }
}

/// Mean power of a mono signal between two times.
struct MonoPower {
    mono: Vec<f32>,
    rate: f64,
}

impl Power for MonoPower {
    fn between(&self, from: f64, to: f64) -> f64 {
        let frames = self.mono.len();
        let (a, b) = (((from * self.rate) as usize).min(frames), ((to * self.rate) as usize).min(frames));
        let sum: f64 = self.mono[a..b.max(a)].iter().map(|v| f64::from(*v).powi(2)).sum();
        sum / (b.saturating_sub(a)).max(1) as f64
    }
}

pub struct Analyzer {
    cache: Cache,
    models: ModelSet,
}

impl Analyzer {
    /// `cache_dir` is the stems cache root; results go to `<cache_dir>/analysis/`. `models` are the neural models to use
    /// (`ModelSet::installed`, or `ModelSet::none()` for DSP only).
    pub fn new(cache_dir: &Path, models: ModelSet) -> Self {
        Self { cache: Cache::new(cache_dir), models }
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// The neural models a current result must have used.
    pub fn installed(&self) -> Installed {
        self.models.wanted()
    }

    /// A current cached result unless `force`, else a fresh analysis written to the cache.
    pub fn analyse(&self, input: Input, opts: &Options, ctl: &Control) -> Result<AnalysisResult, AnalysisError> {
        self.run(input, opts, ctl, &Open, None).map(|outcome| outcome.result)
    }

    pub(crate) fn run(&self, input: Input, opts: &Options, ctl: &Control, gate: &dyn Gate, on_decoded: Option<OnDecoded>) -> Result<Outcome, AnalysisError> {
        let installed = self.installed();
        let run = Run { analyzer: self, installed: &installed, opts, ctl, gate, held: RefCell::new(None), superseded: RefCell::new(None) };
        match self.work(input, &run, on_decoded) {
            Err(e) if e.code == ErrorCode::Cancelled && !ctl.cancel.is_cancelled() => match run.superseded.take() {
                Some(result) => Ok(Outcome { result, cached: true, fallback_from: Vec::new() }),
                None => Err(e),
            },
            outcome => outcome,
        }
    }

    fn work(&self, input: Input, run: &Run, on_decoded: Option<OnDecoded>) -> Result<Outcome, AnalysisError> {
        let (opts, ctl, installed) = (run.opts, run.ctl, run.installed);
        if !(-30.0..=-5.0).contains(&opts.target_lufs) {
            return Err(AnalysisError::invalid(format!("target_lufs {} is outside -30..-5", opts.target_lufs)));
        }
        if let Some(voice) = &opts.voice {
            if !is_model_id(&voice.model_id) {
                return Err(AnalysisError::invalid(format!("{:?} is not a stem model id", voice.model_id)));
            }
        }
        let cached = |result: AnalysisResult| Outcome { result, cached: true, fallback_from: Vec::new() };
        let decoded = match input {
            Input::Decoded(decoded) => decoded,
            Input::Path { path, track_hash } => {
                if let Some(hash) = &track_hash {
                    if !is_track_hash(hash) {
                        return Err(AnalysisError::invalid(format!("{hash:?} is not a track hash")));
                    }
                    // A caller waiting for the decoded track gets it even when the result is cached.
                    if on_decoded.is_none() {
                        if let Some(result) = self.current(hash, installed, opts) {
                            return Ok(cached(result));
                        }
                    }
                }
                run.checkpoint()?;
                decode_track(&path)?
            }
        };
        if !is_track_hash(&decoded.track_hash) {
            return Err(AnalysisError::invalid(format!("{:?} is not a track hash", decoded.track_hash)));
        }
        let pcm = &decoded.pcm;
        if pcm.frames() == 0 {
            return Err(AnalysisError::new(ErrorCode::EmptyAudio, "the track has no audio"));
        }
        if pcm.channels[1].len() != pcm.frames() || pcm.sample_rate == 0 {
            return Err(AnalysisError::invalid("the decoded channels differ in length or the rate is 0"));
        }
        run.gate.decoded(&decoded);
        if let Some(on_decoded) = on_decoded {
            on_decoded(Arc::clone(&decoded));
        }
        let hash = decoded.track_hash.as_str();
        // A cache hit reports no stage.
        if let Some(result) = self.current(hash, installed, opts) {
            return Ok(cached(result));
        }
        run.finished(Stage::Decode)?;
        *run.held.borrow_mut() = Some(Held { hash: hash.to_owned(), lock: Some(self.cache.lock(hash, &ctl.cancel)?) });
        // Another job may have written it while this one waited for the lock.
        if let Some(result) = self.current(hash, installed, opts) {
            return Ok(cached(result));
        }
        let dir = self.cache.entry_dir(hash);

        write_atomic(&dir, WAVEFORM_MIX, &waveform::mix(&pcm.channels, pcm.sample_rate))?;
        (ctl.waveform_ready)(hash);
        run.finished(Stage::Waveform)?;

        let measured = loudness::measure(&pcm.channels, pcm.sample_rate);
        run.finished(Stage::Loudness)?;

        let duration = pcm.duration_seconds();
        let long = duration >= grid::MIN_SECONDS;
        let mix_power = StereoPower { pcm: &pcm.channels, rate: f64::from(pcm.sample_rate) };
        // `mix::analysis` listens at its own rate: a private resampled copy, or the decoded PCM itself at that rate.
        let heard: Option<Cow<'_, PcmBuffer>> = match long {
            false => None,
            true if pcm.sample_rate as usize == RATE => Some(Cow::Borrowed(pcm)),
            true => Some(Cow::Owned(resample(pcm, RATE as u32)?)),
        };
        let dsp = heard.as_ref().and_then(|heard| grid::analyse(&heard.channels));
        let mut models = Models::default();
        let mut fallback_from = Vec::new();
        let rhythm = match (&self.models.beats, &heard) {
            (Some(model), Some(heard)) => {
                let start = Stage::Loudness.done_fraction();
                (ctl.progress)(Stage::Grid, start + (Stage::Grid.done_fraction() - start) * DSP_SHARE_OF_GRID);
                match self.neural_grid(model, pcm, heard, dsp.as_ref(), mix_power.between(0.0, duration), run)? {
                    Ok(rhythm) => {
                        models.beats = Some(model.model.clone());
                        rhythm
                    }
                    Err(reason) => {
                        fallback_from.push(Fallback { part: FallbackPart::Beats, model_id: model.model.id.clone(), reason });
                        dsp
                    }
                }
            }
            _ => dsp,
        };
        run.finished(Stage::Grid)?;

        let key = heard.as_ref().and_then(|heard| key::of(&heard.channels, heard.sample_rate, rhythm.as_ref().map(|rhythm| &rhythm.grid)));
        drop(heard);
        run.finished(Stage::Key)?;

        let entry = match &opts.voice {
            Some(voice) => stems::entry(self.cache.root(), hash, &voice.model_id),
            None => stems::newest(self.cache.root(), hash),
        };
        // A voice stem that cannot be read gives no voice, as if the track had no stems entry.
        let voice = entry.and_then(|entry| {
            let mut mono = Vec::new();
            let rate = entry.read(1, |_, _, value| mono.push(value)).ok()?;
            Some((entry.model_id, MonoPower { mono, rate: f64::from(rate) }))
        });
        let sections = rhythm.as_ref().map_or_else(Vec::new, |rhythm| grid::sections(&rhythm.grid, &rhythm.parts, duration, &mix_power, voice.as_ref().map(|v| &v.1 as &dyn Power)));
        let energy = match &rhythm {
            Some(rhythm) => rhythm.energy,
            None => grid::energy(mix_power.between(0.0, duration), None),
        };
        run.finished(Stage::Sections)?;

        let result = AnalysisResult {
            schema_version: SCHEMA_VERSION,
            analysis_version: ANALYSIS_VERSION,
            track_hash: hash.to_owned(),
            decode_sample_rate: pcm.sample_rate,
            duration_seconds: duration,
            analysed_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            bpm: rhythm.as_ref().map(|r| r.bpm),
            grid: rhythm.map(|r| r.grid),
            key: key.map(|k| Key { tonic: k.tonic, mode: k.mode, confidence: k.confidence, source: Source::Dsp }),
            energy: grid::round3(energy),
            sections,
            loudness: Loudness {
                integrated_lufs: measured.integrated_lufs,
                true_peak_db: measured.true_peak_db,
                target_lufs: opts.target_lufs,
                gain_db: loudness::gain_db(measured.integrated_lufs, measured.true_peak_db, opts.target_lufs),
            },
            models,
            voice_model_id: voice.map(|v| v.0),
        };
        let text = serde_json::to_vec_pretty(&result).map_err(|e| AnalysisError::cache_io(&dir.join(RESULT), e))?;
        write_atomic(&dir, RESULT, &text)?;
        (ctl.progress)(Stage::Write, Stage::Write.done_fraction());
        Ok(Outcome { result, cached: false, fallback_from })
    }

    /// The grid from the beats model: `Ok(Ok(grid or none))` when the model ran, `Ok(Err(reason))` when it could not be
    /// opened or run (the caller falls back to DSP), `Err` when the job stops (cancel).
    fn neural_grid(&self, model: &Model, pcm: &PcmBuffer, heard: &PcmBuffer, dsp: Option<&Rhythm>, mean_power: f64, run: &Run) -> Result<Result<Option<Rhythm>, String>, AnalysisError> {
        let net = match model.net() {
            Ok(net) => net,
            Err(reason) => return Ok(Err(reason)),
        };
        let low = match resample(pcm, beatnet::SAMPLE_RATE) {
            Ok(low) => low,
            Err(e) => return Ok(Err(format!("resample to {} Hz: {}", beatnet::SAMPLE_RATE, e.message))),
        };
        let mono: Vec<f32> = low.channels[0].iter().zip(&low.channels[1]).map(|(l, r)| (l + r) * 0.5).collect();
        drop(low);
        let (spect, frames) = beatnet::spectrogram(&mono);
        let from = Stage::Loudness.done_fraction() + (Stage::Grid.done_fraction() - Stage::Loudness.done_fraction()) * DSP_SHARE_OF_GRID;
        let span = Stage::Grid.done_fraction() - from;
        let found = beatnet::activations(&*net, &spect, frames, &mut || run.checkpoint(), &mut |i, n| (run.ctl.progress)(Stage::Grid, from + span * i as f32 / n as f32))?;
        let found = match found {
            Ok(found) => found,
            Err(reason) => return Ok(Err(reason)),
        };
        let (beats, downbeats) = beatnet::beats(&found);
        Ok(Ok(grid::neural(&beats, &downbeats, &heard.channels, dsp, mean_power)))
    }

    /// The cached result when it is current and not forced away, with the gain recomputed for the requested target.
    fn current(&self, hash: &str, installed: &Installed, opts: &Options) -> Option<AnalysisResult> {
        if opts.force {
            return None;
        }
        let cached = self.cache.result(hash, installed).filter(|c| !c.stale)?;
        let mut result = cached.result;
        let loudness = &mut result.loudness;
        loudness.target_lufs = opts.target_lufs;
        loudness.gain_db = loudness::gain_db(loudness.integrated_lufs, loudness.true_peak_db, opts.target_lufs);
        Some(result)
    }
}
