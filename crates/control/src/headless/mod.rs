//! The in-process backend of the `mint` CLI and `mint mcp` when no app runs (docs/control.md, Crates): library
//! commands on the same `library.db` the app opens, analysis and stem splitting on this process's own queues, automix
//! suggestions and plans, and offline renders on an engine with no output device.
//!
//! Engine and app commands never reach it (the headless executor refuses them first), and a headless executor keeps no
//! undo history, so nothing here records inverses: scripts are made atomic by the library transaction alone.

mod facts;
mod jobs;
mod library;
mod ops;
mod render;
mod stems;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use mint_studio_analysis::{Analyzer, ModelSet};
use mint_studio_library::{Library, LibraryError, OpenOptions};
use serde::Serialize;
use serde_json::Value;

use crate::backend::{Backend, BackendError, BackendResult, Call};
use crate::jobs::JobHandle;
use crate::protocol::{Domain, Workspace};

/// The model descriptors the app ships; written into `<data>/models` when missing, as the app does at start.
const MODEL_DESCRIPTORS: [(&str, &str); 3] = [
    ("htdemucs.json", include_str!("../../../stems/models/htdemucs.json")),
    ("roformer.json", include_str!("../../../stems/models/roformer.json")),
    ("roformer+htdemucs.json", include_str!("../../../stems/models/roformer+htdemucs.json")),
];

/// Where everything lives under the app data dir (docs/control.md, `--data-dir`; docs/library.md, Storage).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataPaths {
    pub data: PathBuf,
    /// `<data>/library/library.db`.
    pub library: PathBuf,
    /// The analysis and stems caches (`<data>/cache`).
    pub cache: PathBuf,
    pub models: PathBuf,
    pub runtime: PathBuf,
    /// The user's stem setup consents.
    pub consent: PathBuf,
    /// The user's stem sources file, when there is one.
    pub sources: PathBuf,
}

impl DataPaths {
    pub fn under(data: &Path) -> Self {
        DataPaths {
            data: data.to_path_buf(),
            library: data.join("library").join("library.db"),
            cache: data.join("cache"),
            models: data.join("models"),
            runtime: data.join("runtime"),
            consent: data.join("consent.json"),
            sources: data.join("stem-sources.json"),
        }
    }
}

/// The analyzer over `<data>/cache`, with the beats model when it and a runtime are installed; opened on first use
/// and shared by the backend and the library's host, so both judge cached results against the same models.
#[derive(Clone, Default)]
pub(super) struct SharedAnalyzer(Arc<OnceLock<Arc<Analyzer>>>);

impl SharedAnalyzer {
    pub(super) fn get(&self, paths: &DataPaths) -> &Arc<Analyzer> {
        self.0.get_or_init(|| {
            let models = match mint_studio_stems::registry::Registry::open(&paths.models) {
                Ok(registry) => ModelSet::installed(&registry, &paths.runtime, &mint_studio_stems::cache::Cache::new(&paths.cache).bench_path()),
                Err(_) => ModelSet::none(),
            };
            Arc::new(Analyzer::new(&paths.cache, models))
        })
    }
}

/// The headless backend. Opening it opens (or creates) the library; the analysis queue, the stems engine and the
/// provisioner open on first use.
pub struct HeadlessBackend {
    paths: DataPaths,
    library: Library,
    workspace: Option<Workspace>,
    analyzer: SharedAnalyzer,
    splitter: Mutex<Option<Arc<stems::Splitter>>>,
}

impl HeadlessBackend {
    /// Opens the library under `data` (`<data>/library/library.db`) for reading and writing. `workspace` is the
    /// workspace of an app that runs while this process works headless (`--headless`), so Booth rules still apply.
    pub fn open(data: &Path, workspace: Option<Workspace>) -> Result<Self, BackendError> {
        let paths = DataPaths::under(data);
        if let Some(dir) = paths.library.parent() {
            std::fs::create_dir_all(dir).map_err(|e| io_failed(dir, e))?;
        }
        let library = Library::open(&OpenOptions { path: paths.library.clone(), read_only: false }).map_err(|e| library_error(&e))?;
        let analyzer = SharedAnalyzer::default();
        library.set_host(Arc::new(render::Host::new(paths.clone(), analyzer.clone())));
        Ok(HeadlessBackend { paths, library, workspace, analyzer, splitter: Mutex::new(None) })
    }

    pub fn paths(&self) -> &DataPaths {
        &self.paths
    }

    pub fn library_handle(&self) -> &Library {
        &self.library
    }

    fn analyzer(&self) -> &Arc<Analyzer> {
        self.analyzer.get(&self.paths)
    }

    /// Writes the shipped model descriptors into `<data>/models` where missing.
    fn seed_models(&self) -> BackendResult<()> {
        std::fs::create_dir_all(&self.paths.models).map_err(|e| io_failed(&self.paths.models, e))?;
        for (name, text) in MODEL_DESCRIPTORS {
            let target = self.paths.models.join(name);
            if !target.exists() {
                std::fs::write(&target, text).map_err(|e| io_failed(&target, e))?;
            }
        }
        Ok(())
    }

    fn splitter(&self) -> BackendResult<Arc<stems::Splitter>> {
        let mut held = self.splitter.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(splitter) = held.as_ref() {
            return Ok(splitter.clone());
        }
        self.seed_models()?;
        let opened = Arc::new(stems::Splitter::open(&self.paths)?);
        *held = Some(opened.clone());
        Ok(opened)
    }
}

impl Backend for HeadlessBackend {
    fn engine(&self, call: &Call) -> BackendResult<Value> {
        Err(BackendError::Internal(format!("{} reached the headless backend; engine commands need the app", call.spec.id)))
    }

    fn library(&self, call: &Call) -> BackendResult<Value> {
        library::run(self, &self.library, call)
    }

    fn app(&self, call: &Call) -> BackendResult<Value> {
        match call.spec.id.as_str() {
            "app.inspect" => Ok(serde_json::json!({"library": library::summary(&self.library)?})),
            other => Err(BackendError::Internal(format!("{other} reached the headless backend; it needs the app"))),
        }
    }

    fn job(&self, call: &Call, job: &JobHandle) -> BackendResult<Value> {
        jobs::run(self, call, job)
    }

    /// Nothing to record: a headless executor keeps no undo, and a script's library writes roll back with its
    /// transaction.
    fn snapshot(&self, _call: &Call) -> BackendResult<Value> {
        Ok(Value::Null)
    }

    fn revert(&self, call: &Call, _snapshot: &Value, _result: &Value) -> BackendResult<()> {
        Err(BackendError::Internal(format!("{} cannot be undone headless: the headless executor records no undo", call.spec.id)))
    }

    fn transaction(&self, body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool> {
        ops::transaction(self, body)
    }

    fn workspace(&self) -> Option<Workspace> {
        self.workspace
    }
}

/// The wire name of an owner's error code (`not_found`, `decode_failed`…).
fn code_name(code: &impl Serialize) -> String {
    serde_json::to_value(code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "internal".to_owned())
}

fn library_error(e: &LibraryError) -> BackendError {
    BackendError::owner(Domain::Library, code_name(&e.code), e.message.clone())
}

fn analysis_error(e: &mint_studio_analysis::AnalysisError) -> BackendError {
    BackendError::owner(Domain::Analysis, e.code.as_str(), e.message.clone())
}

fn split_error(e: &mint_studio_stems::SplitError) -> BackendError {
    BackendError::owner(Domain::Stems, e.code.to_string(), e.message.clone())
}

fn provision_error(e: &mint_studio_stems::ProvisionError) -> BackendError {
    BackendError::owner(Domain::Stems, code_name(&e.code), e.message.clone())
}

fn io_failed(path: &Path, e: std::io::Error) -> BackendError {
    BackendError::owner(Domain::Library, "io_failed", format!("{}: {e}", path.display()))
}

/// Params into an owner's input type; a mismatch is the owner's `invalid_argument`.
fn input<T: serde::de::DeserializeOwned>(domain: Domain, value: Value) -> BackendResult<T> {
    serde_json::from_value(value).map_err(|e| BackendError::owner(domain, invalid_code(domain), e.to_string()))
}

fn invalid_code(domain: Domain) -> &'static str {
    match domain {
        Domain::Analysis => "invalid_input",
        Domain::Automix => "request",
        Domain::Stems => "invalid_input",
        _ => "invalid_argument",
    }
}

/// An owner's output as JSON.
fn output(value: impl Serialize) -> BackendResult<Value> {
    serde_json::to_value(value).map_err(|e| BackendError::Internal(format!("an owner's output does not serialize: {e}")))
}

/// A path param made absolute against this process's working directory (the CLI's; MCP paths are absolute already).
fn absolute(raw: &str) -> BackendResult<PathBuf> {
    std::path::absolute(raw).map_err(|e| BackendError::owner(Domain::Library, "io_failed", format!("{raw}: {e}")))
}
