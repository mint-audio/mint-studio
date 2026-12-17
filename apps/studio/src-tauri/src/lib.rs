pub mod analysis;
pub mod automix;
pub mod documents;
pub mod engine_host;
pub mod hardware;
pub mod plugins;
pub mod prep;
pub mod waveform;
mod smoke;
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

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use automix::Automix;
use documents::{DocumentError, Kind, Store};
use engine_host::{EngineHost, Outgoing, Sink, Status};
use hardware::HardwareService;
use mint_studio_stems::splitter::CancelToken;
use plugins::{PluginError, PluginPaths, PluginService};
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
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

impl Paths {
    fn resolve(app: &AppHandle) -> Result<Paths, String> {
        let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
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
    jobs: Mutex<HashMap<String, CancelToken>>,
    sample_rate: Arc<Mutex<u32>>,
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
    let host = EngineHost::start(move || engine_host::open_default(cache), vec![state.hardware.pump(), state.automix.pump()], sink);
    *state.engine.lock().expect("engine lock") = Some(host);
}

#[tauri::command]
fn engine_send(state: State<AppState>, text: String) -> Result<(), String> {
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
    plugin_id: Option<String>,
    track_id: Option<String>,
    path: Option<PathBuf>,
    model_id: Option<String>,
}

async fn prepare_job(app: AppHandle, state: &AppState, args: PrepareArgs) -> Result<Value, Value> {
    let fail = |code: &str, message: String| json!({"code": code, "message": message});
    let input = match (&args.plugin_id, &args.track_id, &args.path) {
        (Some(plugin), Some(track), _) => state.plugins.resolve_file(plugin, track).await.map_err(|e| json!(e))?,
        (_, _, Some(path)) => path.clone(),
        _ => return Err(fail("invalid_params", "a track needs pluginId and trackId, or a path".into())),
    };
    let ctx = prep::PrepContext { cache_dir: state.paths.cache.clone(), models_dir: state.paths.models.clone(), runtime_dir: state.paths.runtime.clone() };
    let cancel = CancelToken::default();
    state.jobs.lock().expect("jobs lock").insert(args.job_id.clone(), cancel.clone());
    let job = args.job_id.clone();
    let model = args.model_id.unwrap_or_else(|| prep::DEFAULT_MODEL.into());
    let events = app.clone();
    let done = tauri::async_runtime::spawn_blocking(move || {
        let mut emit = |value: Value| {
            let _ = events.emit("prep://event", value);
        };
        prep::prepare(&ctx, &job, &input, &model, &cancel, &mut emit)
    })
    .await
    .map_err(|e| fail("internal", e.to_string()))?;
    state.jobs.lock().expect("jobs lock").remove(&args.job_id);
    done.map(|p| json!(p)).map_err(|e| json!(e))
}

/// Resolves a source track (or takes a file), decodes, analyses the grid and splits stems; returns what `deck.load` needs.
#[tauri::command]
async fn track_prepare(app: AppHandle, state: State<'_, AppState>, args: PrepareArgs) -> Result<Value, Value> {
    prepare_job(app, &state, args).await
}

#[tauri::command]
fn track_cancel(state: State<AppState>, job_id: String) {
    if let Some(token) = state.jobs.lock().expect("jobs lock").get(&job_id) {
        token.cancel();
    }
}

/// Per-stem peaks of a split track (`waveform` module); raw bytes, so a long track crosses the bridge without JSON.
#[tauri::command]
async fn track_waveform(state: State<'_, AppState>, track_hash: String, model_id: String) -> Result<tauri::ipc::Response, waveform::WaveformError> {
    let (cache, store) = (state.paths.cache.clone(), state.paths.data.join("waveforms"));
    tauri::async_runtime::spawn_blocking(move || waveform::waveform(&cache, &store, &track_hash, &model_id))
        .await
        .map_err(|e| waveform::WaveformError { code: "io_error", message: e.to_string() })?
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
    state.automix.apply(arrangement, tracks, rate, load_lead_ms)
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

fn build_state(app: &AppHandle) -> Result<AppState, Box<dyn std::error::Error>> {
    let paths = Paths::resolve(app)?;
    paths.seed_models()?;
    let plugin_paths = PluginPaths { data_root: paths.data.join("plugin-data"), state_file: paths.data.join("plugins.json"), audio_cache: paths.cache.join("audio") };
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
    Ok(AppState { paths, engine: Mutex::new(None), plugins, hardware, automix: Automix::default(), jobs: Mutex::new(HashMap::new()), sample_rate: Arc::new(Mutex::new(44_100)) })
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            app.manage(AppDocuments(Store::new(handle.path().app_data_dir()?)));
            let state = build_state(&handle)?;
            let (plugins, dirs) = (state.plugins.clone(), state.paths.plugins.clone());
            let mut changes = plugins.registry().subscribe();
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
            smoke::start(&handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            document_list, document_read, document_write, document_remove,
            engine_send, engine_status, engine_reconnect, track_prepare, track_cancel, track_waveform,
            plugins_list, plugins_set_enabled, plugins_configure, plugins_grant_folder, plugins_revoke_folder,
            plugins_auth_state, plugins_sign_in, plugins_sign_out, source_list, source_search,
            hardware_snapshot, hardware_pin, hardware_learn_start, hardware_learn_cancel, hardware_learn_assign,
            automix_plan, automix_check, automix_apply, automix_stop, automix_status
        ])
        .run(tauri::generate_context!())
        .expect("the Mint Studio window failed to start");
}
