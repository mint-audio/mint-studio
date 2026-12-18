//! The neural models of ADR 0006 that analysis may use: found through the stems crate's registry (verified weights) and
//! runtime packs, opened lazily once per `ModelSet` through `session::open` and shared by every job.
//!
//! Only the beats model (`beat-this-small0`) is used. The key model (`keycnn`) needs a constant-Q front end that matches
//! its reference, which this crate does not have, so key stays DSP and a result never needs `models.key`.
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use mint_studio_stems::ort::session::Session;
use mint_studio_stems::ort::value::Tensor;
use mint_studio_stems::registry::Registry;
use mint_studio_stems::runtime::Packs;
use mint_studio_stems::session::{self, SessionRequest};
use mint_studio_stems::types::Provider;

use crate::beatnet::{Activations, BeatNet, MELS};
use crate::cache::Installed;
use crate::types::ModelRef;

/// The beats model of ADR 0006.
pub const BEATS_MODEL: &str = "beat-this-small0";

type Opener = Box<dyn Fn() -> Result<Arc<dyn BeatNet>, String> + Send + Sync>;

/// A model and how to open it; the first job opens it and every later one shares the session, or the failure.
pub struct Model {
    pub model: ModelRef,
    open: Opener,
    opened: OnceLock<Result<Arc<dyn BeatNet>, String>>,
}

impl Model {
    pub fn new(model: ModelRef, open: impl Fn() -> Result<Arc<dyn BeatNet>, String> + Send + Sync + 'static) -> Self {
        Self { model, open: Box::new(open), opened: OnceLock::new() }
    }

    /// The opened network, or why it could not be opened.
    pub fn net(&self) -> Result<Arc<dyn BeatNet>, String> {
        self.opened.get_or_init(|| (self.open)()).clone()
    }
}

/// What analysis can use besides DSP.
#[derive(Default)]
pub struct ModelSet {
    pub beats: Option<Model>,
}

impl ModelSet {
    /// DSP only.
    pub fn none() -> Self {
        Self::default()
    }

    /// The beats model when its weights verify in `registry` and a runtime pack is installed in `runtime_dir` (any pack
    /// provides the CPU provider); otherwise none, and analysis is DSP. `bench_path` is the stems engine's `bench.json`.
    pub fn installed(registry: &Registry, runtime_dir: &Path, bench_path: &Path) -> Self {
        let Ok(meta) = registry.analysis(BEATS_MODEL) else { return Self::none() };
        if Packs::new(runtime_dir).library(Provider::Cpu).is_none() {
            return Self::none();
        }
        let Ok(path) = registry.verify_analysis(BEATS_MODEL) else { return Self::none() };
        let model = ModelRef { id: meta.id.clone(), sha256: meta.file.sha256.clone() };
        let (runtime_dir, bench_path, providers) = (runtime_dir.to_path_buf(), bench_path.to_path_buf(), meta.providers.clone());
        Self { beats: Some(Model::new(model, move || open_beats(&runtime_dir, &bench_path, &path, &providers))) }
    }

    /// The models a current result must have used.
    pub fn wanted(&self) -> Installed {
        Installed { beats: self.beats.as_ref().map(|m| m.model.clone()), key: None }
    }
}

fn open_beats(runtime_dir: &Path, bench_path: &Path, model: &Path, providers: &[Provider]) -> Result<Arc<dyn BeatNet>, String> {
    let opened = session::open(&SessionRequest { runtime_dir, bench_path, model, providers }).map_err(|e| e.to_string())?;
    Ok(Arc::new(OrtBeats { session: Mutex::new(opened.session) }))
}

/// Beat This! in ONNX Runtime: input `spect` `[1, frames, 128]`, outputs `beat` and `downbeat` `[1, frames]`.
struct OrtBeats {
    session: Mutex<Session>,
}

impl BeatNet for OrtBeats {
    fn run(&self, spect: &[f32], frames: usize) -> Result<Activations, String> {
        let input = Tensor::from_array((vec![1i64, frames as i64, MELS as i64], spect.to_vec())).map_err(|e| format!("input: {e}"))?;
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let found = session.run(mint_studio_stems::ort::inputs!["spect" => input]).map_err(|e| format!("run: {e}"))?;
        let take = |name: &str| -> Result<Vec<f32>, String> {
            let (_, data) = found[name].try_extract_tensor::<f32>().map_err(|e| format!("{name}: {e}"))?;
            Ok(data.to_vec())
        };
        Ok(Activations { beat: take("beat")?, downbeat: take("downbeat")? })
    }
}
