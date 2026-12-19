//! The app's control executor (`docs/control.md`): one command registry and undo stack for the UI, controllers and remote
//! clients (the `mint` CLI and MCP server over the localhost control channel). The shell runs what only it can reach
//! (undoable library and engine commands, jobs, sets, inspect); the rest it hands to the UI's command runner
//! (`control://request`, answered by `control_answer`), so each command has one implementation.
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use mint_studio_control::channel::{serve_channel, AuditEntry, ChannelHandle, ClientsSink, ConnectedClient, ServeOptions};
use mint_studio_plugin_host::state::granted_roots;
use mint_studio_control::{Backend, BackendError, BackendResult, Call, ChannelEvent, Client, ClientKind, Domain, ErrorBody, ErrorCode, Executor, JobHandle, Mode, PathAccess, Request, Scope, Workspace};
use mint_studio_library::{EnsureTrack, FileFacts, Library, LibraryError, LibraryEvent, LookupTrack, SourceTrack, Subscription, Tx, FILE_PLUGIN};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::State;

use crate::analysis_service::AnalysisService;
use crate::library_service::LibraryService;
use crate::live::Live;
use crate::plugins::PluginService;
use crate::prep::Splitter;
use crate::setup::SetupService;
use crate::suggest::{SuggestFailure, Suggester};
use crate::AppState;

#[path = "control_jobs.rs"]
pub(crate) mod jobs;
#[path = "control_undo.rs"]
mod undo;

/// How long the UI has to answer a forwarded command (a forwarded `deck.load` waits for the engine's `deck.loaded`).
const FORWARD_TIMEOUT: Duration = Duration::from_secs(35);

/// Sends `{token, request}` to the UI's runner.
pub type EmitRequest = Arc<dyn Fn(Value) + Send + Sync>;

/// Commands handed to the UI, each waiting for its `control_answer`.
pub struct Forwarder {
    emit: EmitRequest,
    pending: Mutex<HashMap<u64, Sender<Value>>>,
    next: AtomicU64,
}

impl Forwarder {
    pub fn new(emit: EmitRequest) -> Self {
        Forwarder { emit, pending: Mutex::default(), next: AtomicU64::new(1) }
    }

    /// Runs a command in the UI and maps its `control-response` to the owner's outcome.
    fn run(&self, call: &Call) -> BackendResult<Value> {
        let token = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = channel();
        self.pending.lock().unwrap_or_else(|p| p.into_inner()).insert(token, answer);
        (self.emit)(json!({"token": token, "request": {"command": call.spec.id, "params": call.params}}));
        let response = answered.recv_timeout(FORWARD_TIMEOUT);
        self.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&token);
        let response = response.map_err(|_| BackendError::Timeout(format!("the app's window did not answer {} in {} s", call.spec.id, FORWARD_TIMEOUT.as_secs())))?;
        if response["ok"] == true {
            return Ok(response["result"].clone());
        }
        let error = &response["error"];
        let message = error["message"].as_str().unwrap_or("the app's window refused the command").to_owned();
        match error["code"].as_str().unwrap_or("internal") {
            "failed" => {
                let domain = serde_json::from_value(error["domain"].clone()).unwrap_or(Domain::App);
                Err(BackendError::Owner { domain, code: error["domain_code"].as_str().unwrap_or("failed").to_owned(), message })
            }
            "timeout" => Err(BackendError::Timeout(message)),
            "cancelled" => Err(BackendError::Cancelled),
            "internal" => Err(BackendError::Internal(message)),
            other => Err(BackendError::owner(Domain::App, other, message)),
        }
    }

    /// The UI's answer to a forwarded command; false when nothing waits for `token` (it timed out).
    pub fn answer(&self, token: u64, response: Value) -> bool {
        match self.pending.lock().unwrap_or_else(|p| p.into_inner()).remove(&token) {
            Some(waiting) => waiting.send(response).is_ok(),
            None => false,
        }
    }
}

thread_local! {
    /// The library transaction an `app.script` runs in on this thread, while its body runs.
    static OPEN_TX: Cell<*const ()> = const { Cell::new(std::ptr::null()) };
}

/// Clears `OPEN_TX` when the script body ends, also by panic.
struct OpenTx;

impl OpenTx {
    fn set(tx: &Tx) -> OpenTx {
        OPEN_TX.with(|open| open.set(tx as *const Tx as *const ()));
        OpenTx
    }
}

impl Drop for OpenTx {
    fn drop(&mut self) {
        OPEN_TX.with(|open| open.set(std::ptr::null()));
    }
}

pub(crate) fn library_error(error: LibraryError) -> BackendError {
    BackendError::owner(Domain::Library, code_of(&error.code), error.message)
}

pub(crate) fn code_of(code: &impl Serialize) -> String {
    serde_json::to_value(code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "failed".into())
}

pub(crate) fn automix_error(error: SuggestFailure) -> BackendError {
    let domain = if matches!(error.code.as_str(), "not_found" | "io_failed" | "busy" | "corrupt" | "read_only") { Domain::Library } else { Domain::Automix };
    BackendError::owner(domain, error.code, error.message)
}

/// The `path` param as its file location names it: absolute with links resolved; `not_found` when it is no file.
fn file_location(params: &Value) -> BackendResult<PathBuf> {
    let path = Path::new(params["path"].as_str().unwrap_or_default());
    let real = path.canonicalize().map_err(|e| BackendError::owner(Domain::Library, "not_found", format!("{}: {e}", path.display())))?;
    if real.is_file() {
        Ok(real)
    } else {
        Err(BackendError::owner(Domain::Library, "not_found", format!("{} is not a file", path.display())))
    }
}

/// The result of an engine command from its `ack`: `{applied_frame, late?}`.
fn ack_result(ack: &Value) -> Value {
    let mut result = json!({"applied_frame": ack["applied_frame"]});
    if ack["late"] == true {
        result["late"] = json!(true);
    }
    result
}

pub(crate) fn invalid(message: impl Into<String>) -> BackendError {
    BackendError::owner(Domain::App, "invalid_params", message)
}

/// Params as an owner input type.
pub(crate) fn input<T: serde::de::DeserializeOwned>(params: &Value) -> BackendResult<T> {
    serde_json::from_value(params.clone()).map_err(|e| BackendError::owner(Domain::Library, "invalid_argument", e.to_string()))
}

pub(crate) fn json_of(value: impl Serialize) -> BackendResult<Value> {
    serde_json::to_value(value).map_err(|e| BackendError::Internal(format!("a result did not serialize: {e}")))
}

/// What the executor drives in the app.
pub struct ShellBackend {
    pub(crate) library: Arc<LibraryService>,
    pub(crate) analysis: Arc<AnalysisService>,
    pub(crate) plugins: Arc<PluginService>,
    pub(crate) splitter: Arc<Splitter>,
    pub(crate) setup: Arc<SetupService>,
    pub(crate) suggester: Arc<Suggester>,
    pub(crate) live: Live,
    pub(crate) cache_dir: PathBuf,
    forwarder: Arc<Forwarder>,
    workspace: Mutex<Workspace>,
}

/// The services the backend reaches.
pub struct Services {
    pub library: Arc<LibraryService>,
    pub analysis: Arc<AnalysisService>,
    pub plugins: Arc<PluginService>,
    pub splitter: Arc<Splitter>,
    pub setup: Arc<SetupService>,
    pub suggester: Arc<Suggester>,
    pub live: Live,
    pub cache_dir: PathBuf,
}

impl ShellBackend {
    pub fn new(services: Services, forwarder: Arc<Forwarder>) -> Self {
        let Services { library, analysis, plugins, splitter, setup, suggester, live, cache_dir } = services;
        ShellBackend { library, analysis, plugins, splitter, setup, suggester, live, cache_dir, forwarder, workspace: Mutex::new(Workspace::Studio) }
    }

    pub(crate) fn handle(&self) -> BackendResult<&Library> {
        self.library.library().map_err(library_error)
    }

    /// Runs library calls in the script's open transaction, or in one of their own.
    pub(crate) fn lib<T>(&self, f: impl Fn(&Tx) -> Result<T, LibraryError>) -> BackendResult<T> {
        let open = OPEN_TX.with(Cell::get);
        let out = if open.is_null() {
            self.handle()?.transaction(|tx| f(tx))
        } else {
            // SAFETY: `OPEN_TX` holds a pointer only while `transaction` below runs the script body on this thread, inside the
            // library's transaction closure, where the `Tx` it points to is alive; `OpenTx` clears it before that ends.
            f(unsafe { &*(open as *const Tx) })
        };
        out.map_err(library_error)
    }

    /// A file's track by its file location, `None` when no track has that location.
    fn by_location(&self, real: &Path) -> BackendResult<Option<Value>> {
        let location = LookupTrack::Location { plugin_id: FILE_PLUGIN.into(), track_id: real.to_string_lossy().into_owned() };
        match self.lib(|tx| tx.tracks_lookup(&location)) {
            Ok(track) => Ok(Some(json_of(track)?)),
            Err(BackendError::Owner { code, .. }) if code == "not_found" => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `track.lookup`: the track with this file location, else the track whose content hash the decoded file has.
    fn lookup(&self, real: &Path) -> BackendResult<Value> {
        if let Some(track) = self.by_location(real)? {
            return Ok(track);
        }
        let decoded = mint_studio_stems::audio::decode_track(real).map_err(|e| BackendError::owner(Domain::Stems, e.code.to_string(), e.message))?;
        let hash = LookupTrack::Hash { content_hash: decoded.track_hash.clone() };
        let track = self.lib(|tx| tx.tracks_lookup(&hash)).map_err(|e| match e {
            BackendError::Owner { code, .. } if code == "not_found" => BackendError::owner(Domain::Library, "not_found", format!("{} is not in the library", real.display())),
            other => other,
        })?;
        json_of(track)
    }

    /// `track.add`: the track with this file location, else a new one with it.
    fn add(&self, real: &Path) -> BackendResult<Value> {
        if let Some(track) = self.by_location(real)? {
            return Ok(track);
        }
        let text = real.to_string_lossy().into_owned();
        let size_bytes = std::fs::metadata(real).map(|m| m.len()).map_err(|e| BackendError::owner(Domain::Library, "not_found", format!("{text}: {e}")))?;
        let title = real.file_stem().map_or_else(|| text.clone(), |s| s.to_string_lossy().into_owned());
        let ensure = EnsureTrack { plugin_id: FILE_PLUGIN.into(), track: SourceTrack { id: text.clone(), title, ..SourceTrack::default() }, file: Some(FileFacts { path: text, size_bytes }) };
        json_of(self.lib(|tx| tx.tracks_ensure(&ensure))?)
    }

    /// `library.source.grant` / `library.source.revoke` through the plugin host, as the folder picker does: answers
    /// `{plugin_id, folders, enabled}`, the folders granted afterwards and whether the plugin is on (a plugin that is off
    /// keeps the grant but reads nothing until it is turned on). The host's refusal is `failed`/`app`/`permission_denied`,
    /// an unknown plugin `failed`/`app`/`not_found` (docs/control.md).
    fn source_folder(&self, p: &Value, grant: bool) -> BackendResult<Value> {
        let id = p["plugin_id"].as_str().unwrap_or_default();
        let folder = Path::new(p["path"].as_str().unwrap_or_default());
        let plugin_failure = |e: crate::plugins::PluginError| BackendError::owner(Domain::App, e.code, e.message);
        tauri::async_runtime::block_on(async {
            if grant {
                self.plugins.grant_folder(id, folder).await
            } else {
                self.plugins.revoke_folder(id, folder).await
            }
        })
        .map_err(plugin_failure)?;
        Ok(json!({"plugin_id": id, "folders": self.plugins.granted_folders(id).map_err(plugin_failure)?, "enabled": self.plugins.is_enabled(id)}))
    }

    fn set_workspace(&self, workspace: Workspace) {
        *self.workspace.lock().unwrap_or_else(|p| p.into_inner()) = workspace;
    }

    /// An engine command through the live link, answered at its `ack` with `{applied_frame, late?}` (docs/control.md,
    /// Engine commands), never the protocol envelope.
    pub(crate) fn engine_send(&self, command: Value) -> BackendResult<Value> {
        let ack = self.live.request(command).map_err(|e| if e.is_timeout() { BackendError::Timeout(e.message) } else { BackendError::owner(Domain::Engine, e.code, e.message) })?;
        Ok(ack_result(&ack))
    }
}

impl Backend for ShellBackend {
    fn engine(&self, call: &Call) -> BackendResult<Value> {
        let p = call.params;
        match call.spec.id.as_str() {
            "set.preview" => {
                let input = serde_json::from_value(p.clone()).map_err(|e| invalid(e.to_string()))?;
                json_of(self.suggester.preview(&input).map_err(automix_error)?)
            }
            "set.play" => {
                let uid = p["uid"].as_str().unwrap_or_default();
                self.suggester.play_set(uid, p["from_song"].as_u64().unwrap_or(0) as usize).map_err(automix_error)
            }
            "set.stop" => {
                self.suggester.stop_all();
                Ok(json!({}))
            }
            _ if call.spec.undoable => self.engine_undoable(call),
            _ => self.forwarder.run(call),
        }
    }

    fn library(&self, call: &Call) -> BackendResult<Value> {
        match call.spec.id.as_str() {
            "library.suggest" => {
                let input = serde_json::from_value(call.params.clone()).map_err(|e| invalid(e.to_string()))?;
                json_of(self.suggester.suggest(&input).map_err(automix_error)?)
            }
            "track.relocate" => self.relocate(call.params),
            "track.lookup" => self.lookup(&file_location(call.params)?),
            "track.add" => self.add(&file_location(call.params)?),
            _ if call.spec.undoable => self.library_undoable(call),
            _ => self.forwarder.run(call),
        }
    }

    fn app(&self, call: &Call) -> BackendResult<Value> {
        match call.spec.id.as_str() {
            "app.inspect" => self.inspect(),
            "grid.preset.save" => self.save_preset(call.params),
            "library.source.grant" => self.source_folder(call.params, true),
            "library.source.revoke" => self.source_folder(call.params, false),
            _ => self.forwarder.run(call),
        }
    }

    fn job(&self, call: &Call, job: &JobHandle) -> BackendResult<Value> {
        self.run_job(call, job)
    }

    fn snapshot(&self, call: &Call) -> BackendResult<Value> {
        match call.spec.scope {
            Scope::Engine => self.engine_snapshot(call),
            _ => self.library_snapshot(call),
        }
    }

    fn revert(&self, call: &Call, snapshot: &Value, result: &Value) -> BackendResult<()> {
        match call.spec.scope {
            Scope::Engine => self.engine_revert(call, snapshot),
            _ => self.library_revert(call, snapshot, result),
        }
    }

    fn transaction(&self, body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool> {
        let mut declined = false;
        let outcome = self.handle()?.transaction(|tx| {
            let _open = OpenTx::set(tx);
            if body(self) {
                Ok(())
            } else {
                declined = true;
                Err(LibraryError::new(mint_studio_library::ErrorCode::Cancelled, "the script was rolled back"))
            }
        });
        match outcome {
            Ok(()) => Ok(true),
            Err(_) if declined => Ok(false),
            Err(e) => Err(library_error(e)),
        }
    }

    fn workspace(&self) -> Option<Workspace> {
        Some(*self.workspace.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

/// The executor, its backend and the control channel the CLI and MCP server attach to.
pub struct ControlService {
    executor: Arc<Executor>,
    backend: Arc<ShellBackend>,
    forwarder: Arc<Forwarder>,
    channel: Mutex<Option<ChannelHandle>>,
    library_events: Mutex<Option<Subscription>>,
    data_dir: PathBuf,
    /// Told the channel's connected clients on every change (`control://clients`).
    clients: ClientsSink,
}

/// The Local files source, whose folders remote clients may read.
const LOCAL_FILES: &str = "org.mint.source.local-files";

/// How often the channel's `decks`, `clock` and `grid` events are refreshed (the bus throttles them to 4 Hz).
const LIVE_EVENTS: Duration = Duration::from_millis(250);

impl ControlService {
    pub fn new(services: Services, emit: EmitRequest, clients: ClientsSink, data_dir: PathBuf, version: &str) -> Self {
        let forwarder = Arc::new(Forwarder::new(emit));
        let backend = Arc::new(ShellBackend::new(services, forwarder.clone()));
        let executor = Arc::new(Executor::new(backend.clone(), Mode::Attached, version));
        ControlService { executor, backend, forwarder, channel: Mutex::new(None), library_events: Mutex::new(None), data_dir, clients }
    }

    /// Opens the control channel (`<data dir>/control/port.json`); remote requests are audited without their params.
    /// Remote clients may read the data dir and the Local files source's folders.
    pub fn serve(&self) {
        let audit = Arc::new(|entry: &AuditEntry| eprintln!("control: {:?} {} ran {}: {}", entry.client, entry.name, entry.command, entry.outcome));
        let mut options = ServeOptions::new(&self.data_dir, audit);
        match granted_roots(&self.data_dir, LOCAL_FILES) {
            Ok(roots) => options.read_roots.extend(roots),
            Err(e) => eprintln!("control: the Local files folders are not readable by remote clients: {e}"),
        }
        options.clients = self.clients.clone();
        match serve_channel(self.executor.clone(), &self.data_dir, options) {
            Ok(handle) => *self.channel.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle),
            Err(e) => {
                eprintln!("control channel not started: {e}");
                return;
            }
        }
        if let Some(library) = self.backend.library.handle() {
            // Weak: the executor's last owner must not be this listener, which the library drops under its listener lock.
            let executor = Arc::downgrade(&self.executor);
            let subscription = library.subscribe(move |event| {
                if let (LibraryEvent::Changed { .. }, Some(executor)) = (event, executor.upgrade()) {
                    if let Ok(payload) = serde_json::to_value(event) {
                        executor.publish(ChannelEvent::new("library.changed", payload));
                    }
                }
            });
            *self.library_events.lock().unwrap_or_else(|p| p.into_inner()) = Some(subscription);
        }
        let (executor, live) = (Arc::downgrade(&self.executor), self.backend.live.clone());
        let _ = std::thread::Builder::new().name("mint-control-events".into()).spawn(move || publish_live(executor, live));
    }

    /// Runs a request for the app's own UI: its paths are those the user chose this session, the library and the app data.
    pub fn run_for_ui(&self, request: Request) -> Value {
        let (mut read, write) = self.backend.library.picks().granted();
        read.push(self.data_dir.clone());
        let client = Client { kind: ClientKind::Ui, name: "ui".into(), remote: false, allow_write: true, allow_live: true, paths: PathAccess::Granted { read, write } };
        self.executor.run(request, &client).to_value()
    }

    /// Runs a controller binding's command as the mapping (`docs/controller-mapping.md`, command bindings): it may change
    /// what Booth offers and names no files. Answers the error code of a refusal.
    pub fn run_for_mapping(&self, mapping: &str, command: &str, params: Value) -> Option<String> {
        let client = Client { kind: ClientKind::Ui, name: mapping.to_owned(), remote: false, allow_write: true, allow_live: true, paths: PathAccess::Granted { read: vec![], write: vec![] } };
        let response = self.executor.run(Request::new(command, params), &client);
        response.code().map(|code| code_of(&code))
    }

    pub fn answer(&self, token: u64, response: Value) -> bool {
        self.forwarder.answer(token, response)
    }

    /// The channel's authenticated connections, in the order they connected; none while no channel runs.
    pub fn clients(&self) -> Vec<ConnectedClient> {
        self.channel.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(ChannelHandle::clients).unwrap_or_default()
    }

    /// Closes the channel: clients are told the app is quitting and the port file is removed (`docs/control.md`). Tauri
    /// exits the process without dropping managed state, so the app calls this on its way out.
    pub fn stop(&self) {
        drop(self.channel.lock().unwrap_or_else(|p| p.into_inner()).take());
    }

    pub fn set_workspace(&self, workspace: Workspace) {
        self.backend.set_workspace(workspace);
        self.executor.publish(ChannelEvent::new("workspace.changed", json!({"workspace": workspace})));
    }
}

/// Publishes deck, clock and pad changes on the channel until the executor is gone.
fn publish_live(executor: Weak<Executor>, live: Live) {
    let mut sent: HashMap<String, Value> = HashMap::new();
    while let Some(executor) = executor.upgrade() {
        let state = live.state();
        let mut current: Vec<(String, &str, Value)> = state.decks.iter().map(|(deck, d)| (format!("deck.{deck}"), "deck.state", d.state.clone())).collect();
        current.extend(state.clock.iter().map(|c| ("clock".to_owned(), "clock.state", c.clone())));
        current.extend(state.pads.iter().map(|((row, column), pad)| (format!("pad.{row}.{column}"), "clip.state", pad.clone())));
        let emptied: Vec<String> = sent.keys().filter(|key| key.starts_with("pad.") && !current.iter().any(|(k, _, _)| k == *key)).cloned().collect();
        for key in emptied {
            if let Some(mut pad) = sent.remove(&key) {
                pad["state"] = json!("empty");
                executor.publish(ChannelEvent::new("clip.state", pad));
            }
        }
        // A payload counts as sent only once the bus published it: one its throttle dropped goes again next round.
        for (key, event, payload) in current {
            if payload.is_object() && sent.get(&key) != Some(&payload) && executor.publish(ChannelEvent::new(event, payload.clone())) {
                sent.insert(key, payload);
            }
        }
        drop(executor);
        std::thread::sleep(LIVE_EVENTS);
    }
}

#[tauri::command]
pub async fn control_run(state: State<'_, AppState>, request: Value) -> Result<Value, ()> {
    let control = state.control.clone();
    let request = match Request::from_value(&request) {
        Ok(request) => request,
        Err(error) => return Ok(json!({"ok": false, "error": error})),
    };
    let ran = tauri::async_runtime::spawn_blocking(move || control.run_for_ui(request)).await;
    Ok(ran.unwrap_or_else(|e| json!({"ok": false, "error": ErrorBody::new(ErrorCode::Internal, format!("the command stopped: {e}"))})))
}

#[tauri::command]
pub fn control_answer(state: State<'_, AppState>, token: u64, response: Value) -> bool {
    state.control.answer(token, response)
}

#[tauri::command]
pub fn control_clients(state: State<'_, AppState>) -> Vec<ConnectedClient> {
    state.control.clients()
}

#[tauri::command]
pub fn control_set_workspace(state: State<'_, AppState>, workspace: Workspace) {
    state.control.set_workspace(workspace);
    state.hardware.set_workspace(workspace == Workspace::Booth);
}


#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
