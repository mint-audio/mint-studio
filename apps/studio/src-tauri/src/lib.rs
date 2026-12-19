pub mod analysis_service;
pub mod automix;
#[cfg(test)]
mod command_parity;
pub mod control;
pub mod documents;
pub mod engine_host;
pub mod facts;
pub mod hardware;
pub mod library_commands;
pub mod library_service;
pub mod live;
pub mod picks;
pub mod plugins;
pub mod prep;
pub mod setup;
mod smoke;
pub mod suggest;
pub mod tracks;
#[cfg(test)]
mod testutil {
    /// A clean folder under the crate's `target`, which is ignored by version control.
    pub fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-scratch").join(name);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use analysis_service::{invalid, AnalysisFailure, AnalysisService};
use automix::Automix;
use control::ControlService;
use documents::{DocumentError, Kind, Store};
use engine_host::{EngineHost, Outgoing, Sink, Status};
use hardware::HardwareService;
use mint_studio_analysis::{AnalysisResult, ModelSet, Priority, Queue as AnalysisQueue};
use library_service::{LibraryService, ARTWORK_SCHEME};
use live::Live;
use mint_studio_stems::provision::DataDirs;
use setup::SetupService;
use suggest::Suggester;
use mint_studio_library::Library;
use plugins::{PluginError, PluginPaths, PluginService};
use prep::{PrepCancel, PrepContext, Splitter};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

const HTDEMUCS: &str = include_str!("../../../../crates/stems/models/htdemucs.json");
const ROFORMER: &str = include_str!("../../../../crates/stems/models/roformer.json");
const ROFORMER_HTDEMUCS: &str = include_str!("../../../../crates/stems/models/roformer+htdemucs.json");

/// Where everything lives. Environment overrides exist for development and the Windows smoke test.
#[derive(Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub cache: PathBuf,
    pub models: PathBuf,
    pub runtime: PathBuf,
    pub plugins: Vec<PathBuf>,
    pub mappings: PathBuf,
    /// Where recordings go until the user chooses another folder.
    pub recordings: PathBuf,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

/// The app data dir: `MINT_STUDIO_DATA_DIR` if set, else Tauri's (`docs/control.md`, `--data-dir`), so the app and the
/// CLI agree on one dir.
fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    match env_path("MINT_STUDIO_DATA_DIR") {
        Some(dir) => Ok(dir),
        None => app.path().app_data_dir().map_err(|e| e.to_string()),
    }
}

/// The default recordings folder: `<Music>/Mint Studio/Recordings`, or `<data>/recordings` when the data dir is overridden
/// (development, tests) or the system has no music folder. Never the process's working directory, which for an app started
/// from a shortcut or the Finder is `C:\Windows\System32` or `/`.
fn default_recordings(music: Option<PathBuf>, data: &Path, data_overridden: bool) -> PathBuf {
    music.filter(|_| !data_overridden).map_or_else(|| data.join("recordings"), |m| m.join("Mint Studio").join("Recordings"))
}

impl Paths {
    fn resolve(app: &AppHandle) -> Result<Paths, String> {
        let data = data_dir(app)?;
        let resources = app.path().resource_dir().ok();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let bundled = |name: &str| resources.as_ref().map(|r| r.join(name)).filter(|p| p.is_dir());
        let dev = |name: &str| Some(repo.join(name)).filter(|p| cfg!(debug_assertions) && p.is_dir());
        let plugins = env_path("MINT_STUDIO_PLUGINS_DIR").map(|p| vec![p]).unwrap_or_else(|| dev("plugins").or_else(|| bundled("plugins")).into_iter().chain(Some(data.join("plugins"))).collect());
        Ok(Paths {
            cache: env_path("MINT_STUDIO_CACHE_DIR").unwrap_or_else(|| data.join("cache")),
            models: env_path("MINT_STUDIO_MODELS_DIR").unwrap_or_else(|| data.join("models")),
            runtime: env_path("MINT_STUDIO_RUNTIME_DIR").unwrap_or_else(|| data.join("runtime")),
            mappings: env_path("MINT_STUDIO_MAPPINGS_DIR").or_else(|| dev("mappings")).or_else(|| bundled("mappings")).unwrap_or_else(|| data.join("shipped-mappings")),
            recordings: default_recordings(app.path().audio_dir().ok(), &data, env_path("MINT_STUDIO_DATA_DIR").is_some()),
            plugins,
            data,
        })
    }

    /// The model descriptors ship with the app; the weights are large and arrive separately.
    fn seed_models(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.models)?;
        for (name, text) in [("htdemucs.json", HTDEMUCS), ("roformer.json", ROFORMER), ("roformer+htdemucs.json", ROFORMER_HTDEMUCS)] {
            let target = self.models.join(name);
            if !target.exists() {
                std::fs::write(target, text)?;
            }
        }
        Ok(())
    }
}

pub struct AppState {
    paths: Paths,
    engine: Mutex<Option<EngineHost>>,
    plugins: Arc<PluginService>,
    hardware: Arc<HardwareService>,
    automix: Automix,
    /// `None` when the library could not be opened (`library_service` says why); the rest of the app still runs.
    library: Option<Library>,
    library_service: Arc<LibraryService>,
    analysis: Arc<AnalysisService>,
    splitter: Arc<Splitter>,
    jobs: Mutex<HashMap<String, PrepCancel>>,
    /// Audio files the shell resolved for mix loads: the only `deck.load` `mix.path` values `engine_send` passes on.
    mix_paths: Arc<Mutex<HashSet<String>>>,
    /// The folder the engine records into without a `path`: the default until a `record.configure` names another; a
    /// restarted engine is configured with it again.
    recordings: Arc<Mutex<PathBuf>>,
    batches: AtomicU64,
    sample_rate: Arc<Mutex<u32>>,
    live: Live,
    setup: Arc<SetupService>,
    suggester: Arc<Suggester>,
    control: Arc<ControlService>,
}

impl AppState {
    fn library(&self) -> Result<&Library, AnalysisFailure> {
        self.library_service.library().map_err(|e| AnalysisFailure { code: "not_open", message: e.message })
    }
}

/// `deck.load` `mix.path`, live or inside an `export.start` script.
fn mix_paths(command: &Value) -> Vec<&str> {
    let own = (command["cmd"] == "deck.load").then(|| command["mix"]["path"].as_str()).flatten();
    let scripted = command["script"].as_array().into_iter().flatten().flat_map(mix_paths);
    own.into_iter().chain(scripted).collect()
}

/// Keeps `recordings` in step with what the engine records into, and makes the folder before a recording without a
/// `path` needs it (the engine writes into an existing folder only).
fn follow_recordings(recordings: &Mutex<PathBuf>, command: &Value) -> Result<(), String> {
    match command["cmd"].as_str() {
        // The engine refuses the whole command for flac, directory included.
        Some("record.configure") if command["format"] != "flac" => {
            if let Some(dir) = command["directory"].as_str() {
                *recordings.lock().expect("recordings lock") = PathBuf::from(dir);
            }
        }
        Some("record.start") if command["path"].is_null() => {
            let dir = recordings.lock().expect("recordings lock").clone();
            std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create the recordings folder {}: {e}", dir.display()))?;
        }
        _ => {}
    }
    Ok(())
}

fn start_engine(app: &AppHandle, state: &AppState) {
    let handle = app.clone();
    let rate = state.sample_rate.clone();
    let observer = smoke::observer();
    let sink: Sink = Arc::new(move |out| match out {
        Outgoing::Batch(events) => {
            if let Some(observer) = &observer {
                observer.events(&events);
            }
            let _ = handle.emit("engine://batch", events);
        }
        Outgoing::Status(status) => {
            if let Status::Connected { stream } = &status {
                *rate.lock().expect("rate lock") = stream["sample_rate"].as_u64().unwrap_or(44_100) as u32;
            }
            let _ = handle.emit("engine://status", &status);
        }
    });
    let cache = state.paths.cache.clone();
    let configure = engine_host::record_configure(&state.recordings.lock().expect("recordings lock"));
    let open = move || {
        let mut engine = engine_host::open_default(cache)?;
        engine.handle_text(&configure);
        Ok(engine)
    };
    let host = EngineHost::start(open, vec![state.live.pump(), state.hardware.pump(), state.automix.pump()], sink);
    *state.engine.lock().expect("engine lock") = Some(host);
}

#[tauri::command]
fn engine_send(state: State<AppState>, text: String) -> Result<(), String> {
    if let Ok(command) = serde_json::from_str::<Value>(&text) {
        let issued = state.mix_paths.lock().expect("mix paths lock");
        if let Some(path) = mix_paths(&command).into_iter().find(|p| !issued.contains(*p)) {
            return Err(format!("{path} was not prepared by the app; prepare the track to load its mix"));
        }
        state.library_service.check_engine_command(&command)?;
        follow_recordings(&state.recordings, &command)?;
        state.live.observe_command(&command);
    }
    state.engine.lock().expect("engine lock").as_ref().ok_or("the engine is not running")?.send(text)
}

#[tauri::command]
fn engine_status(state: State<AppState>) -> Status {
    state.engine.lock().expect("engine lock").as_ref().map_or(Status::Unavailable { reason: "the engine is not running".into() }, EngineHost::status)
}

/// Stops the engine thread (releasing the device) and opens it again.
#[tauri::command]
fn engine_reconnect(app: AppHandle, state: State<AppState>) {
    state.engine.lock().expect("engine lock").take();
    start_engine(&app, &state);
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrepareArgs {
    job_id: String,
    plugin_id: String,
    track_id: String,
    model_id: Option<String>,
}

async fn prepare_job(app: AppHandle, state: &AppState, args: PrepareArgs) -> Result<Value, Value> {
    let fail = |code: &str, message: String| json!({"code": code, "message": message});
    let input = tracks::resolve(&state.plugins, state.library.as_ref(), &args.plugin_id, &args.track_id).await?;
    let cancel = PrepCancel::default();
    {
        let mut jobs = state.jobs.lock().expect("jobs lock");
        if jobs.contains_key(&args.job_id) {
            return Err(fail("invalid_input", format!("job {} is already running", args.job_id)));
        }
        jobs.insert(args.job_id.clone(), cancel.clone());
    }
    if let Some(path) = input.to_str() {
        state.mix_paths.lock().expect("mix paths lock").insert(path.to_owned());
    }
    let (analysis, splitter, library) = (state.analysis.clone(), state.splitter.clone(), state.library.clone());
    let (job, model) = (args.job_id.clone(), args.model_id.unwrap_or_else(|| prep::DEFAULT_MODEL.into()));
    let events = app.clone();
    let done = tauri::async_runtime::spawn_blocking(move || {
        let services = prep::Services { analysis: &analysis, splitter: &splitter, library: library.as_ref() };
        let request = prep::Request { job_id: &job, input: &input, track: Some((&args.plugin_id, &args.track_id)), model_id: &model };
        prep::prepare(&services, &request, &cancel, &mut |value: Value| {
            let _ = events.emit("prep://event", value);
        })
    })
    .await
    .map_err(|e| fail("internal", e.to_string()));
    state.jobs.lock().expect("jobs lock").remove(&args.job_id);
    done?.map(|p| json!(p)).map_err(|e| json!(e))
}

/// Resolves a source track, decodes it once, analyses it (announcing the mix load in `prep.analysed`) and splits its stems;
/// returns what `deck.load` needs.
#[tauri::command]
async fn track_prepare(app: AppHandle, state: State<'_, AppState>, args: PrepareArgs) -> Result<Value, Value> {
    prepare_job(app, &state, args).await
}

#[tauri::command]
fn track_cancel(state: State<AppState>, job_id: String) {
    let cancel = state.jobs.lock().expect("jobs lock").get(&job_id).cloned();
    if let Some(cancel) = cancel {
        cancel.cancel();
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultInput {
    track_hash: String,
    #[serde(default)]
    effective: bool,
}

/// The cached `analysis-result` of a track hash, `null` when never analysed; with `effective`, the library's overrides applied.
#[tauri::command]
async fn analysis_result(state: State<'_, AppState>, input: ResultInput) -> Result<Option<AnalysisResult>, AnalysisFailure> {
    let (analysis, library) = (state.analysis.clone(), state.library.clone());
    tauri::async_runtime::spawn_blocking(move || analysis.result(&input.track_hash, input.effective, library.as_ref())).await.map_err(|e| AnalysisFailure { code: "cache_io_failed", message: e.to_string() })?
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitInput {
    job_id: String,
    track: String,
    priority: Priority,
    #[serde(default)]
    force: bool,
}

/// Admits library tracks to the queue, then resolves and enqueues them one after the other in the background.
fn feed(state: &AppState, admitted: Vec<(analysis_service::Admitted, mint_studio_library::Track)>, force: bool) {
    let (analysis, plugins, library) = (state.analysis.clone(), state.plugins.clone(), state.library.clone());
    tauri::async_runtime::spawn(async move {
        for (job, track) in admitted {
            let Some(location) = tracks::location(&track) else {
                analysis.fail(job, AnalysisFailure { code: "decode_failed", message: format!("track {} has no available location", track.uid) });
                continue;
            };
            match tracks::resolve(&plugins, library.as_ref(), &location.plugin_id, &location.track_id).await {
                // A stale identity means the file changed since it was hashed: decode it rather than trust the old hash.
                Ok(path) => {
                    let known = track.content_hash.clone().filter(|_| track.identity == mint_studio_library::Identity::Content);
                    analysis.enqueue(job, path, known, force, Some(track.uid.clone()));
                }
                Err(error) => analysis.fail(job, AnalysisFailure { code: "decode_failed", message: error["message"].as_str().unwrap_or("the audio could not be resolved").to_owned() }),
            }
        }
    });
}

/// Queues one library track; `job_id` names it in every `analysis://event`.
#[tauri::command]
fn analysis_submit(state: State<AppState>, input: SubmitInput) -> Result<(), AnalysisFailure> {
    let library = state.library()?;
    let track = tracks::by_uid(library, std::slice::from_ref(&input.track)).map_err(|e| AnalysisFailure { code: "cache_io_failed", message: e })?.pop().ok_or_else(|| invalid(format!("no track {}", input.track)))?;
    let job = state.analysis.admit(&input.job_id, input.priority)?;
    feed(&state, vec![(job, track)], input.force);
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchInput {
    tracks: Option<Vec<String>>,
    #[serde(rename = "crate")]
    crate_uid: Option<String>,
    all: Option<bool>,
    #[serde(default)]
    force: bool,
}

/// Queues library tracks, a crate's tracks or the whole library at batch priority; answers the job id of each track.
#[tauri::command]
fn analysis_batch(state: State<AppState>, input: BatchInput) -> Result<Value, AnalysisFailure> {
    let library = state.library()?;
    let listed = match (&input.tracks, &input.crate_uid, input.all) {
        (Some(uids), None, None) => tracks::by_uid(library, uids),
        (None, Some(uid), None) => tracks::all(library, Some(uid)),
        (None, None, Some(true)) => tracks::all(library, None),
        _ => return Err(invalid("name exactly one of tracks, crate or all: true")),
    }
    .map_err(|message| AnalysisFailure { code: "cache_io_failed", message })?;
    let batch = format!("batch-{}-{}", std::process::id(), state.batches.fetch_add(1, Ordering::Relaxed));
    let mut admitted = Vec::with_capacity(listed.len());
    let mut jobs = Vec::with_capacity(listed.len());
    for (i, track) in listed.into_iter().enumerate() {
        let job_id = format!("{batch}:{i}");
        jobs.push(json!({"job_id": job_id, "track": track.uid}));
        admitted.push((state.analysis.admit(&job_id, Priority::Batch)?, track));
    }
    feed(&state, admitted, input.force);
    Ok(json!({"jobs": jobs}))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorityInput {
    job_id: String,
    priority: Priority,
}

#[tauri::command]
fn analysis_set_priority(state: State<AppState>, input: PriorityInput) {
    state.analysis.set_priority(&input.job_id, input.priority);
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct JobInput {
    job_id: String,
}

#[tauri::command]
fn analysis_cancel(state: State<AppState>, input: JobInput) {
    state.analysis.cancel(&input.job_id);
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MixWaveformInput {
    track_hash: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StemsWaveformInput {
    track_hash: String,
    model_id: String,
}

/// `waveform-mix.v2.bin`, raw; `invalid_input` until the track's `analysis.waveform`.
#[tauri::command]
async fn analysis_waveform_mix(state: State<'_, AppState>, input: MixWaveformInput) -> Result<tauri::ipc::Response, AnalysisFailure> {
    let analysis = state.analysis.clone();
    tauri::async_runtime::spawn_blocking(move || analysis.analyzer().cache().waveform_mix(&input.track_hash).ok_or_else(|| invalid(format!("no mix waveform for {:?} yet", input.track_hash))))
        .await
        .map_err(|e| AnalysisFailure { code: "cache_io_failed", message: e.to_string() })?
        .map(tauri::ipc::Response::new)
}

/// `waveform-stems.<model>.v2.bin`, raw, built from the stems entry on first call; `stems_not_ready` without a finished split.
#[tauri::command]
async fn analysis_waveform_stems(state: State<'_, AppState>, input: StemsWaveformInput) -> Result<tauri::ipc::Response, AnalysisFailure> {
    let analysis = state.analysis.clone();
    tauri::async_runtime::spawn_blocking(move || analysis.analyzer().cache().waveform_stems(&input.track_hash, &input.model_id).map_err(AnalysisFailure::from))
        .await
        .map_err(|e| AnalysisFailure { code: "cache_io_failed", message: e.to_string() })?
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
fn plugins_list(state: State<AppState>) -> Vec<Value> {
    state.plugins.list()
}

#[tauri::command]
async fn plugins_set_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> Result<(), PluginError> {
    state.plugins.set_enabled(&id, enabled).await
}

#[tauri::command]
async fn plugins_configure(state: State<'_, AppState>, id: String, settings: std::collections::BTreeMap<String, Value>) -> Result<(), PluginError> {
    state.plugins.configure(&id, settings).await
}

/// Opens the system folder picker and grants the chosen folder. `None` when the user cancels.
#[tauri::command]
async fn plugins_grant_folder(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<Option<String>, PluginError> {
    let picker = app.clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || picker.dialog().file().blocking_pick_folder()).await.ok().flatten();
    let Some(folder) = chosen.and_then(|f| f.into_path().ok()) else { return Ok(None) };
    state.plugins.grant_folder(&id, &folder).await?;
    Ok(Some(folder.display().to_string()))
}

#[tauri::command]
async fn plugins_revoke_folder(state: State<'_, AppState>, id: String, folder: String) -> Result<(), PluginError> {
    state.plugins.revoke_folder(&id, Path::new(&folder)).await
}

#[tauri::command]
async fn plugins_auth_state(state: State<'_, AppState>, id: String) -> Result<Value, PluginError> {
    state.plugins.auth_state(&id).await.map(|s| json!(s))
}

#[tauri::command]
async fn plugins_sign_in(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<Value, PluginError> {
    let opener = app.clone();
    state.plugins.sign_in(&id, move |url| {
        let _ = opener.opener().open_url(url, None::<&str>);
    }).await.map(|s| json!(s))
}

#[tauri::command]
async fn plugins_sign_out(state: State<'_, AppState>, id: String) -> Result<(), PluginError> {
    state.plugins.sign_out(&id).await
}

#[tauri::command]
async fn source_list(state: State<'_, AppState>, id: String, node: Option<String>, cursor: Option<String>) -> Result<Value, PluginError> {
    state.plugins.list_library(&id, node, cursor).await
}

#[tauri::command]
async fn source_search(state: State<'_, AppState>, id: String, query: String) -> Result<Value, PluginError> {
    state.plugins.search(&id, &query).await
}

#[tauri::command]
fn hardware_snapshot(state: State<AppState>) -> Value {
    state.hardware.snapshot()
}

#[tauri::command]
fn hardware_pin(state: State<AppState>, port: String, mapping: Option<String>) -> Result<(), String> {
    state.hardware.pin(&port, mapping.as_deref())
}

#[tauri::command]
fn hardware_learn_start(state: State<AppState>, device: u32) -> Result<(), String> {
    state.hardware.learn_start(device as _)
}

#[tauri::command]
fn hardware_learn_cancel(state: State<AppState>, device: u32) -> Result<(), String> {
    state.hardware.learn_cancel(device as _)
}

#[tauri::command]
fn hardware_learn_assign(state: State<AppState>, device: u32, mapping: String, control: String, replace: bool) -> Result<String, String> {
    state.hardware.learn_assign(device as _, &mapping, &control, replace).map(|p| p.display().to_string())
}

#[tauri::command]
fn automix_plan(request: Value) -> Result<Value, automix::AutomixError> {
    automix::plan_request(request)
}

#[tauri::command]
fn automix_check(state: State<AppState>, arrangement: Value, tracks: Value) -> Result<Value, automix::AutomixError> {
    let rate = *state.sample_rate.lock().expect("rate lock");
    automix::check(arrangement, tracks, rate).map(|d| json!(d))
}

#[tauri::command]
fn automix_apply(state: State<AppState>, arrangement: Value, tracks: Value, load_lead_ms: Option<f64>) -> Result<Value, automix::AutomixError> {
    let rate = *state.sample_rate.lock().expect("rate lock");
    let arrangement = automix::parse_arrangement(arrangement)?;
    let mix_files = state.suggester.mix_files(&arrangement).map_err(|e| automix::AutomixError { code: "source_unavailable", message: e.message, diagnostics: Vec::new() })?;
    state.automix.apply(arrangement, tracks, mix_files, rate, load_lead_ms)
}

#[tauri::command]
fn automix_stop(state: State<AppState>) {
    state.automix.stop();
}

#[tauri::command]
fn automix_status(state: State<AppState>) -> Value {
    state.automix.status()
}

struct AppDocuments(Store);

#[tauri::command]
fn document_list(store: State<AppDocuments>, kind: Kind) -> Result<Vec<String>, DocumentError> {
    store.0.list(kind)
}

#[tauri::command]
fn document_read(store: State<AppDocuments>, kind: Kind, name: String) -> Result<Option<String>, DocumentError> {
    store.0.read(kind, &name)
}

#[tauri::command]
fn document_write(store: State<AppDocuments>, kind: Kind, name: String, content: String) -> Result<(), DocumentError> {
    store.0.write(kind, &name, &content)
}

#[tauri::command]
fn document_remove(store: State<AppDocuments>, kind: Kind, name: String) -> Result<(), DocumentError> {
    store.0.remove(kind, &name)
}

/// The beats model when its weights and a runtime are installed, else DSP only.
fn analysis_models(paths: &Paths) -> ModelSet {
    match mint_studio_stems::registry::Registry::open(&paths.models) {
        Ok(registry) => ModelSet::installed(&registry, &paths.runtime, &mint_studio_stems::cache::Cache::new(&paths.cache).bench_path()),
        Err(_) => ModelSet::none(),
    }
}

fn build_state(app: &AppHandle) -> Result<AppState, Box<dyn std::error::Error>> {
    let paths = Paths::resolve(app)?;
    paths.seed_models()?;
    let library_root = paths.data.join("library");
    let opened = library_service::open(&library_root);
    if let Err(e) = &opened {
        eprintln!("library not opened: {e}");
    }
    let library = opened.as_ref().ok().cloned();
    let analysis_events = app.clone();
    let analysis = Arc::new(AnalysisService::start(
        &paths.cache,
        analysis_models(&paths),
        AnalysisQueue::default_workers(),
        library.clone(),
        Arc::new(move |event| {
            let _ = analysis_events.emit("analysis://event", event);
        }),
    ));
    let plugin_paths = PluginPaths { data_root: paths.data.join("plugin-data"), state_file: paths.data.join(mint_studio_plugin_host::state::STATE_FILE_NAME), audio_cache: paths.cache.join("audio") };
    let plugins = Arc::new(PluginService::new(plugin_paths, plugins::node_runtime(app.path().resource_dir().ok().as_deref()))?);
    let notices = app.clone();
    let hardware = Arc::new(HardwareService::new(
        paths.mappings.clone(),
        paths.data.join("mappings"),
        paths.data.join("mapping-pins.json"),
        HardwareService::midir("Mint Studio"),
        Arc::new(move |notice| {
            let _ = notices.emit("hardware://notice", notice);
        }),
    )?);
    let live = Live::default();
    let library_events = app.clone();
    let library_service = Arc::new(LibraryService::new(
        opened,
        library_root,
        library_service::Deps {
            plugins: plugins.clone(),
            analysis: analysis.clone(),
            cache_dir: paths.cache.clone(),
            models_dir: paths.models.clone(),
            recordings: paths.recordings.clone(),
            runtime: tauri::async_runtime::handle().inner().clone(),
            live: live.clone(),
        },
        Arc::new(move |event| {
            let _ = library_events.emit("library://event", event);
        }),
    ));
    let splitter = Arc::new(Splitter::new(PrepContext { cache_dir: paths.cache.clone(), models_dir: paths.models.clone(), runtime_dir: paths.runtime.clone() }));
    let setup_events = app.clone();
    let setup = Arc::new(SetupService::new(
        DataDirs { models: paths.models.clone(), runtime: paths.runtime.clone(), cache: paths.cache.clone(), consent: paths.data.join("consent.json") },
        paths.data.join("stem-sources.json"),
        splitter.clone(),
        Arc::new(move |event| {
            let _ = setup_events.emit("setup://event", event);
        }),
    ));
    let automix = Automix::default();
    let sample_rate = Arc::new(Mutex::new(44_100));
    let suggester = Arc::new(Suggester::new(library_service.clone(), analysis.clone(), paths.cache.clone(), live.clone(), automix.clone(), sample_rate.clone()));
    let requests = app.clone();
    let clients_changed = app.clone();
    let control = Arc::new(ControlService::new(
        control::Services {
            library: library_service.clone(),
            analysis: analysis.clone(),
            plugins: plugins.clone(),
            splitter: splitter.clone(),
            setup: setup.clone(),
            suggester: suggester.clone(),
            live: live.clone(),
            cache_dir: paths.cache.clone(),
        },
        Arc::new(move |request| {
            let _ = requests.emit("control://request", request);
        }),
        Arc::new(move |clients: &[mint_studio_control::channel::ConnectedClient]| {
            let _ = clients_changed.emit("control://clients", clients);
        }),
        paths.data.clone(),
        &app.package_info().version.to_string(),
    ));
    let runner = control.clone();
    hardware.set_runner(Arc::new(move |mapping: &str, command: &str, params: Value| runner.run_for_mapping(mapping, command, params)));
    let recordings = Arc::new(Mutex::new(paths.recordings.clone()));
    Ok(AppState {
        paths,
        engine: Mutex::new(None),
        plugins,
        hardware,
        automix,
        library,
        library_service,
        analysis,
        splitter,
        jobs: Mutex::new(HashMap::new()),
        mix_paths: Arc::default(),
        recordings,
        batches: AtomicU64::new(0),
        sample_rate,
        live,
        setup,
        suggester,
        control,
    })
}

/// Serves `<scheme>://localhost/<track uid>`: the track's cover from its source, or 404.
fn serve_artwork(app: AppHandle, uid: String, responder: tauri::UriSchemeResponder) {
    tauri::async_runtime::spawn(async move {
        let service = app.state::<AppState>().library_service.clone();
        let response = match service.artwork(&uid).await {
            Ok((mime, bytes)) => tauri::http::Response::builder().status(200).header("Content-Type", mime).header("Cache-Control", "max-age=3600").body(bytes),
            Err(e) => tauri::http::Response::builder().status(404).header("Content-Type", "text/plain").body(e.message.into_bytes()),
        };
        responder.respond(response.unwrap_or_default());
    });
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol(ARTWORK_SCHEME, |ctx, request, responder| {
            let uid = request.uri().path().trim_start_matches('/').to_owned();
            serve_artwork(ctx.app_handle().clone(), uid, responder);
        })
        // A library recovered at open is announced again once the page (and its listeners) has loaded.
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                if let Some(recovered) = webview.try_state::<AppState>().and_then(|state| state.library_service.recovered()) {
                    let _ = webview.emit("library://event", recovered);
                }
            }
        })
        .setup(|app| {
            let handle = app.handle().clone();
            app.manage(AppDocuments(Store::new(data_dir(&handle)?)));
            let state = build_state(&handle)?;
            let (plugins, dirs) = (state.plugins.clone(), state.paths.plugins.clone());
            let mut changes = plugins.registry().subscribe();
            tauri::async_runtime::spawn(state.library_service.clone().follow_sources(plugins.registry().subscribe()));
            let changed = handle.clone();
            tauri::async_runtime::spawn(async move {
                for failure in plugins.load_dirs(&dirs).await {
                    eprintln!("plugin not loaded: {} ({})", failure.path.display(), failure.message);
                }
                let _ = changed.emit("plugins://changed", ());
                while changes.recv().await.is_ok() {
                    let _ = changed.emit("plugins://changed", ());
                }
            });
            app.manage(state);
            let state = app.state::<AppState>();
            start_engine(&handle, &state);
            state.hardware.start();
            state.control.serve();
            smoke::start(&handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            document_list, document_read, document_write, document_remove,
            engine_send, engine_status, engine_reconnect, track_prepare, track_cancel,
            analysis_result, analysis_submit, analysis_batch, analysis_set_priority, analysis_cancel, analysis_waveform_mix, analysis_waveform_stems,
            plugins_list, plugins_set_enabled, plugins_configure, plugins_grant_folder, plugins_revoke_folder,
            plugins_auth_state, plugins_sign_in, plugins_sign_out, source_list, source_search,
            hardware_snapshot, hardware_pin, hardware_learn_start, hardware_learn_cancel, hardware_learn_assign,
            automix_plan, automix_check, automix_apply, automix_stop, automix_status,
            setup::setup_status, setup::setup_plan, setup::setup_consent, setup::setup_record_consent, setup::setup_install,
            setup::setup_import_file, setup::setup_inspect_pack, setup::setup_import_pack, setup::setup_cancel, setup::setup_discard,
            setup::setup_use_sources, setup::setup_first_run, setup::setup_benchmark,
            suggest::suggest_run, suggest::suggest_preview, suggest::suggest_stop_preview,
            control::control_run, control::control_answer, control::control_clients, control::control_set_workspace,
            library_commands::library_tracks_query, library_commands::library_tracks_get, library_commands::library_tracks_lookup,
            library_commands::library_tracks_ensure, library_commands::library_tracks_update, library_commands::library_tracks_tag,
            library_commands::library_tracks_set_content_hash, library_commands::library_tracks_relocate, library_commands::library_tracks_remove,
            library_commands::library_crates_tree, library_commands::library_crates_create, library_commands::library_crates_update,
            library_commands::library_crates_delete, library_commands::library_crates_add, library_commands::library_crates_remove,
            library_commands::library_crates_reorder,
            library_commands::library_tags_catalog, library_commands::library_tags_create_category, library_commands::library_tags_create,
            library_commands::library_tags_update, library_commands::library_tags_delete,
            library_commands::library_cues_get, library_commands::library_cues_put, library_commands::library_cues_save_deck,
            library_commands::library_cues_for_deck,
            library_commands::library_grid_get, library_commands::library_grid_put, library_commands::library_grid_lock,
            library_commands::library_grid_clear, library_commands::library_grid_save_deck,
            library_commands::library_edits_list, library_commands::library_edits_put, library_commands::library_edits_delete,
            library_commands::library_clips_list, library_commands::library_clips_import, library_commands::library_clips_incoming_path,
            library_commands::library_clips_add_captured, library_commands::library_clips_update, library_commands::library_clips_delete,
            library_commands::library_clip_ref,
            library_commands::library_pads_list, library_commands::library_pads_put, library_commands::library_pads_delete,
            library_commands::library_sets_list, library_commands::library_sets_get, library_commands::library_sets_put,
            library_commands::library_sets_delete,
            library_commands::library_history_sessions, library_commands::library_history_get, library_commands::library_history_record_play,
            library_commands::library_history_end_session, library_commands::library_history_rename, library_commands::library_history_delete,
            library_commands::library_scan_start, library_commands::library_job_cancel, library_commands::library_rekordbox_import,
            library_commands::library_rekordbox_export, library_commands::library_club_export, library_commands::library_report_read,
            library_commands::system_pick_file, library_commands::system_pick_folder, library_commands::system_pick_save_file,
            library_commands::system_reveal
        ])
        .build(tauri::generate_context!())
        .expect("the Mint Studio window failed to start")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app.try_state::<AppState>() {
                    state.control.stop();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_paths_are_found_live_and_in_export_scripts() {
        let live = json!({"cmd": "deck.load", "deck": 1, "mix": {"path": "/music/a.wav", "track_hash": "h"}});
        assert_eq!(mix_paths(&live), ["/music/a.wav"]);
        let export = json!({"cmd": "export.start", "script": [{"cmd": "deck.load", "mix": {"path": "/music/b.flac"}}, {"cmd": "deck.play"}]});
        assert_eq!(mix_paths(&export), ["/music/b.flac"]);
        assert!(mix_paths(&json!({"cmd": "deck.load", "stems": {"track_hash": "h", "model_id": "m"}})).is_empty());
    }

    #[test]
    fn recordings_default_to_the_music_folder_and_never_the_working_directory() {
        let data = Path::new("/data/app.mint.studio");
        assert_eq!(default_recordings(Some("/home/dj/Music".into()), data, false), Path::new("/home/dj/Music/Mint Studio/Recordings"));
        assert_eq!(default_recordings(None, data, false), data.join("recordings"), "no music folder: the data dir");
        assert_eq!(default_recordings(Some("/home/dj/Music".into()), data, true), data.join("recordings"), "an overridden data dir keeps recordings beside it");
    }

    #[test]
    fn the_recordings_folder_follows_configure_and_is_made_before_a_recording() {
        let root = testutil::scratch_dir("follow-recordings");
        let recordings = Mutex::new(root.join("default"));
        follow_recordings(&recordings, &json!({"cmd": "record.configure", "directory": text(&root.join("chosen"))})).unwrap();
        assert_eq!(*recordings.lock().unwrap(), root.join("chosen"));
        follow_recordings(&recordings, &json!({"cmd": "record.configure", "directory": text(&root.join("flac")), "format": "flac"})).unwrap();
        assert_eq!(*recordings.lock().unwrap(), root.join("chosen"), "the engine refuses flac, folder and all");
        follow_recordings(&recordings, &json!({"cmd": "record.configure", "bit_depth": 16})).unwrap();
        assert_eq!(*recordings.lock().unwrap(), root.join("chosen"));
        follow_recordings(&recordings, &json!({"cmd": "record.start", "path": text(&root.join("elsewhere/one.wav"))})).unwrap();
        assert!(!root.join("chosen").exists() && !root.join("elsewhere").exists(), "a recording with a path makes nothing");
        follow_recordings(&recordings, &json!({"cmd": "record.start"})).unwrap();
        assert!(root.join("chosen").is_dir());
        std::fs::write(root.join("blocked"), b"a file where the folder should be").unwrap();
        *recordings.lock().unwrap() = root.join("blocked");
        let refused = follow_recordings(&recordings, &json!({"cmd": "record.start"})).unwrap_err();
        assert!(refused.contains("blocked"), "{refused}");
    }

    #[test]
    fn a_configured_engine_records_into_the_recordings_folder() {
        use mint_studio_engine::backend::{Offline, StreamRequest};
        use mint_studio_engine::protocol::EventBody;
        use mint_studio_engine::{Engine, EngineConfig};
        let root = testutil::scratch_dir("engine-recordings");
        let folder = root.join("Mint Studio").join("Recordings");
        let request = StreamRequest { buffer_frames: 256, sample_rate: 48_000, ..StreamRequest::default() };
        let mut engine = Engine::open(EngineConfig { cache: root.join("cache"), request }, Offline).unwrap();
        engine.handle_text(&engine_host::record_configure(&folder));
        let recordings = Mutex::new(folder.clone());
        let start = json!({"v": 1, "seq": 1, "client": "ui", "cmd": "record.start"});
        follow_recordings(&recordings, &start).unwrap();
        engine.handle_text(&start.to_string());
        let mut events = Vec::new();
        for _ in 0..8 {
            let _ = engine.render(256);
            events.extend(engine.poll());
        }
        assert!(!events.iter().any(|e| matches!(e.body, EventBody::Error { .. })), "{events:?}");
        let files: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].file_name().unwrap().to_string_lossy().starts_with("mint-studio-"), "{files:?}");
    }

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }
}
