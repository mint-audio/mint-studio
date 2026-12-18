use std::path::{Component, Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, watch, Semaphore};

use crate::auth::OidcSession;
use crate::fetch::Broker;
use crate::host_api;
use crate::manifest::{Entry, Manifest};
use crate::permissions::Permissions;
use crate::rpc::{CallError, ErrorCode, ExchangeValidator, RpcError};
use crate::runtime::{NodeLocator, NODE_COMMAND};
use crate::settings::Settings;
use crate::source::{self, LibraryChange, API_REVISION};
use crate::transport::{self, Connection, Fault, Incoming, RpcClient};

/// Plugin lifecycle states, as in the plugin API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginState {
    Installed,
    Enabled,
    Starting,
    Ready,
    Degraded,
    Failed,
    Disabled,
}

impl PluginState {
    pub fn is_serving(self) -> bool {
        matches!(self, PluginState::Ready | PluginState::Degraded)
    }
}

impl std::fmt::Display for PluginState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PluginState::Installed => "installed",
            PluginState::Enabled => "enabled",
            PluginState::Starting => "starting",
            PluginState::Ready => "ready",
            PluginState::Degraded => "degraded",
            PluginState::Failed => "failed",
            PluginState::Disabled => "disabled",
        })
    }
}

/// A plugin's state with its name and the reason, which is what the user is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginStatus {
    pub id: String,
    pub name: String,
    pub state: PluginState,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    State(PluginStatus),
    Log { plugin_id: String, level: String, message: String },
    /// `node` is the browse node the plugin named, if any; `change` says what the host should do about it.
    LibraryChanged { plugin_id: String, node: Option<String>, change: LibraryChange },
}

/// Timeouts and restart policy for plugin processes.
#[derive(Debug, Clone)]
pub struct Supervision {
    pub init_timeout: Duration,
    pub request_timeout: Duration,
    pub shutdown_grace: Duration,
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
    /// Consecutive failures after which the plugin stays failed.
    pub max_failures: u32,
    /// A run at least this long resets the failure count and the backoff.
    pub stable_after: Duration,
}

impl Default for Supervision {
    fn default() -> Self {
        Supervision {
            init_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            shutdown_grace: Duration::from_secs(3),
            backoff_initial: Duration::from_millis(500),
            backoff_max: Duration::from_secs(30),
            max_failures: 5,
            stable_after: Duration::from_secs(60),
        }
    }
}

const MAX_CONCURRENT_FETCHES: usize = 8;
/// Variables a plugin process inherits; the host's other environment stays private.
const INHERITED_ENV: [&str; 7] = ["PATH", "SystemRoot", "windir", "TEMP", "TMP", "TMPDIR", "LANG"];

/// Everything one installed plugin needs while it runs.
pub(crate) struct Runtime {
    pub manifest: Arc<Manifest>,
    pub dir: PathBuf,
    pub settings: Settings,
    pub permissions: Arc<Permissions>,
    pub broker: Broker,
    pub auth: Option<OidcSession>,
    pub node: Arc<NodeLocator>,
    pub supervision: Supervision,
    pub host_info: (String, String),
    pub events: broadcast::Sender<Event>,
    status: Mutex<PluginStatus>,
    client: Mutex<Option<RpcClient>>,
    capabilities: Mutex<Vec<String>>,
    /// The `apiRevision` agreed in the current session's `initialize`; 0 until it completes.
    revision: AtomicU32,
    scan: Mutex<ScanState>,
    fetches: Semaphore,
}

/// One `library.scan` per plugin at a time; rescan requests that arrive during it become one follow-up.
#[derive(Default)]
struct ScanState {
    running: bool,
    /// A held-back rescan and the node it names (`None` when the held-back notifications named different nodes).
    follow_up: Option<Option<String>>,
}

pub(crate) struct RuntimeParts {
    pub manifest: Arc<Manifest>,
    pub dir: PathBuf,
    pub settings: Settings,
    pub permissions: Arc<Permissions>,
    pub broker: Broker,
    pub auth: Option<OidcSession>,
    pub node: Arc<NodeLocator>,
    pub supervision: Supervision,
    pub host_info: (String, String),
    pub events: broadcast::Sender<Event>,
    pub state: PluginState,
}

impl Runtime {
    pub fn new(parts: RuntimeParts) -> Runtime {
        let status = PluginStatus { id: parts.manifest.id.clone(), name: parts.manifest.name.clone(), state: parts.state, message: None };
        Runtime {
            capabilities: Mutex::new(parts.manifest.source.as_ref().map(|s| s.capabilities.clone()).unwrap_or_default()),
            manifest: parts.manifest,
            dir: parts.dir,
            settings: parts.settings,
            permissions: parts.permissions,
            broker: parts.broker,
            auth: parts.auth,
            node: parts.node,
            supervision: parts.supervision,
            host_info: parts.host_info,
            events: parts.events,
            status: Mutex::new(status),
            client: Mutex::new(None),
            revision: AtomicU32::new(0),
            scan: Mutex::new(ScanState::default()),
            fetches: Semaphore::new(MAX_CONCURRENT_FETCHES),
        }
    }

    pub fn status(&self) -> PluginStatus {
        self.status.lock().expect("status lock").clone()
    }

    pub fn set_state(&self, state: PluginState, message: Option<String>) {
        let status = {
            let mut status = self.status.lock().expect("status lock");
            status.state = state;
            status.message = message;
            status.clone()
        };
        let _ = self.events.send(Event::State(status));
    }

    pub fn capabilities(&self) -> Vec<String> {
        self.capabilities.lock().expect("capabilities lock").clone()
    }

    /// The connection of a plugin that is ready to serve requests.
    pub fn client(&self) -> Result<RpcClient, CallError> {
        let state = self.status().state;
        match (state.is_serving(), self.client.lock().expect("client lock").clone()) {
            (true, Some(client)) => Ok(client),
            _ => Err(CallError::NotRunning(state.to_string())),
        }
    }

    fn set_client(&self, client: Option<RpcClient>) {
        *self.client.lock().expect("client lock") = client;
    }

    pub fn revision(&self) -> u32 {
        self.revision.load(Ordering::Acquire)
    }

    /// Marks a scan as running; `false` when one already is.
    pub fn begin_scan(&self) -> bool {
        let mut scan = self.scan.lock().expect("scan lock");
        !std::mem::replace(&mut scan.running, true)
    }

    /// Ends the running scan and sends the rescan that was held back during it, if any.
    pub fn end_scan(&self) {
        let follow_up = {
            let mut scan = self.scan.lock().expect("scan lock");
            scan.running = false;
            scan.follow_up.take()
        };
        if let Some(node) = follow_up {
            let _ = self.events.send(Event::LibraryChanged { plugin_id: self.manifest.id.clone(), node, change: LibraryChange::Rescan });
        }
    }

    /// Holds a rescan back while a scan runs; `false` when none runs and the rescan should be announced now.
    fn defer_rescan(&self, node: Option<String>) -> bool {
        let mut scan = self.scan.lock().expect("scan lock");
        if !scan.running {
            return false;
        }
        scan.follow_up = Some(match scan.follow_up.take() {
            Some(held) if held != node => None,
            _ => node,
        });
        true
    }
}

enum End {
    Stopped,
    Failed(String),
    /// Restarting cannot help, for example when the runtime is missing.
    Fatal(String),
}

/// Runs the plugin process until stopped, restarting it with backoff after each failure.
pub(crate) async fn supervise(runtime: Arc<Runtime>, mut stop: watch::Receiver<bool>) {
    let config = runtime.supervision.clone();
    let (mut failures, mut backoff) = (0u32, config.backoff_initial);
    loop {
        runtime.set_state(PluginState::Starting, None);
        let started = Instant::now();
        let reason = match session(&runtime, &mut stop).await {
            End::Stopped => return,
            End::Fatal(reason) => {
                runtime.set_state(PluginState::Failed, Some(reason));
                return;
            }
            End::Failed(reason) => reason,
        };
        runtime.set_client(None);
        if started.elapsed() >= config.stable_after {
            (failures, backoff) = (0, config.backoff_initial);
        }
        failures += 1;
        if failures >= config.max_failures {
            runtime.set_state(PluginState::Failed, Some(format!("{reason}; stopped restarting after {failures} failures")));
            return;
        }
        runtime.set_state(PluginState::Failed, Some(format!("{reason}; restarting in {} ms", backoff.as_millis())));
        tokio::select! {
            () = tokio::time::sleep(backoff) => {}
            _ = stop.changed() => return,
        }
        backoff = (backoff * 2).min(config.backoff_max);
    }
}

/// `node` is the host's Node.js runtime; any other program is the plugin's own, relative to its directory.
async fn command_for(runtime: &Runtime) -> Result<Command, End> {
    let Some(Entry::Stdio { command }) = &runtime.manifest.entry else {
        return Err(End::Fatal("the plugin has no stdio entry".into()));
    };
    let program = &command[0];
    let program = if program == NODE_COMMAND {
        runtime.node.locate().await.map_err(|e| End::Fatal(format!("cannot start the plugin: {e}")))?.path
    } else if program.contains(['/', '\\']) {
        let relative = Path::new(program);
        if relative.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err(End::Fatal(format!("`{program}` must stay inside the plugin directory")));
        }
        runtime.dir.join(relative)
    } else {
        PathBuf::from(program)
    };
    let mut cmd = Command::new(program);
    cmd.args(&command[1..]).current_dir(&runtime.dir).env_clear();
    for name in INHERITED_ENV {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    if let Some(data) = runtime.permissions.plugin_data_dir() {
        std::fs::create_dir_all(data).map_err(|e| End::Failed(format!("cannot create the plugin data folder: {e}")))?;
        cmd.env("MINT_STUDIO_PLUGIN_DATA", data);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    Ok(cmd)
}

async fn session(runtime: &Arc<Runtime>, stop: &mut watch::Receiver<bool>) -> End {
    let mut command = match command_for(runtime).await {
        Ok(command) => command,
        Err(end) => return end,
    };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(reason) => return End::Failed(format!("cannot start the plugin: {reason}")),
    };
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return End::Failed("cannot attach to the plugin's standard streams".into());
    };
    let Connection { client, mut incoming, mut faults } = transport::connect(stdout, stdin, runtime.supervision.request_timeout);
    runtime.revision.store(0, Ordering::Release);
    let params = json!({ "apiVersion": "1", "apiRevision": API_REVISION, "settings": runtime.settings, "folders": runtime.permissions.granted_folders(), "hostInfo": { "name": runtime.host_info.0, "version": runtime.host_info.1 } });
    let mut init = Box::pin(client.request_within("initialize", params, runtime.supervision.init_timeout));
    let mut initialized = false;

    let end = loop {
        tokio::select! {
            result = &mut init, if !initialized => match result.map_err(|e| e.to_string()).and_then(|r| accept_initialize(runtime, &client, &r)) {
                Ok(()) => initialized = true,
                Err(reason) => break End::Failed(format!("initialize failed: {reason}")),
            },
            Some(message) = incoming.recv() => {
                if let Some(reason) = dispatch(runtime, &client, message, initialized) {
                    break End::Failed(reason);
                }
            }
            Some(fault) = faults.recv() => break End::Failed(describe_fault(fault, &mut child).await),
            status = child.wait() => break End::Failed(describe_exit(status)),
            _ = stop.changed() => break End::Stopped,
            else => break End::Failed("the plugin connection was lost".into()),
        }
    };
    drop(init);

    if matches!(end, End::Stopped) && initialized {
        let _ = client.request_within("shutdown", json!({}), runtime.supervision.shutdown_grace).await;
    }
    runtime.set_client(None);
    drop(client);
    if matches!(end, End::Stopped) && tokio::time::timeout(runtime.supervision.shutdown_grace, child.wait()).await.is_ok() {
        return end;
    }
    let _ = child.kill().await;
    end
}

/// Capabilities that revision 1 added; a plugin at revision 0 cannot offer them.
const REVISION_ONE_CAPABILITIES: [&str; 2] = ["index", "locate"];

/// The initialize result may narrow the manifest's capabilities, never add to them. The plugin answers the lower of
/// its own revision and the host's (absent: 0), and offers only what that revision defines.
fn accept_initialize(runtime: &Runtime, client: &RpcClient, result: &Value) -> Result<(), String> {
    let revision = match result.get("apiRevision").map(Value::as_u64) {
        None => 0,
        Some(Some(revision)) if revision <= u64::from(API_REVISION) => revision as u32,
        Some(_) => return Err(format!("the plugin answered apiRevision {}, above the host's {API_REVISION}", result["apiRevision"])),
    };
    let granted = runtime.manifest.source.as_ref().map(|s| s.capabilities.clone()).unwrap_or_default();
    let reported: Vec<String> = result["capabilities"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_owned)).collect();
    if let Some(extra) = reported.iter().find(|c| !granted.contains(c)) {
        return Err(format!("the plugin claims capability `{extra}` that its manifest does not declare"));
    }
    if let Some(newer) = reported.iter().find(|c| revision < 1 && REVISION_ONE_CAPABILITIES.contains(&c.as_str())) {
        return Err(format!("the plugin offers `{newer}` at apiRevision 0, which does not define it"));
    }
    runtime.revision.store(revision, Ordering::Release);
    *runtime.capabilities.lock().expect("capabilities lock") = reported;
    runtime.set_client(Some(client.clone()));
    runtime.set_state(PluginState::Ready, None);
    Ok(())
}

/// Handles one message from the plugin; `Some(reason)` means it must be treated as failed.
fn dispatch(runtime: &Arc<Runtime>, client: &RpcClient, message: Incoming, initialized: bool) -> Option<String> {
    match message {
        Incoming::Request { id, method, params } => {
            let (runtime, client) = (runtime.clone(), client.clone());
            tokio::spawn(async move {
                let outcome = match method.as_str() {
                    "http.fetch" => match runtime.fetches.acquire().await {
                        Ok(_permit) => host_api::http_fetch(&runtime, params).await,
                        Err(_) => Err(RpcError::new(ErrorCode::Unavailable, "the host is shutting down")),
                    },
                    other => Err(RpcError::new(ErrorCode::Unsupported, format!("the host has no method `{other}`"))),
                };
                let _ = client.respond(id, outcome).await;
            });
            None
        }
        Incoming::Notification { method, params } => {
            if let Err(reason) = ExchangeValidator::shared().check_notification(&method, &params) {
                return Some(format!("invalid `{method}` notification: {reason}"));
            }
            let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_owned);
            let plugin_id = runtime.manifest.id.clone();
            match method.as_str() {
                "log" => {
                    let _ = runtime.events.send(Event::Log { plugin_id, level: text("level").unwrap_or_default(), message: text("message").unwrap_or_default() });
                    None
                }
                "library.changed" => {
                    if source::has_id_lists(&params) && runtime.revision() < 1 {
                        return Some("protocol violation: library.changed carries id lists, which apiRevision 0 does not define".into());
                    }
                    let node = text("node");
                    let change = source::library_change(&params, runtime.capabilities().iter().any(|c| c == "index"));
                    if change != LibraryChange::Rescan || !runtime.defer_rescan(node.clone()) {
                        let _ = runtime.events.send(Event::LibraryChanged { plugin_id, node, change });
                    }
                    None
                }
                "status" => match text("state").as_deref() {
                    Some("failed") => Some(text("message").unwrap_or_else(|| "the plugin reported failure".into())),
                    Some("degraded") if initialized => {
                        runtime.set_state(PluginState::Degraded, text("message"));
                        None
                    }
                    Some("ready") if initialized => {
                        runtime.set_state(PluginState::Ready, None);
                        None
                    }
                    _ => None,
                },
                _ => Some(format!("the plugin sent `{method}`, which the host does not accept")),
            }
        }
    }
}

async fn describe_fault(fault: Fault, child: &mut Child) -> String {
    match fault {
        Fault::Protocol(reason) => format!("protocol violation: {reason}"),
        Fault::Timeout(method) => format!("no answer to `{method}` in time"),
        Fault::Closed => match tokio::time::timeout(Duration::from_millis(500), child.wait()).await {
            Ok(status) => describe_exit(status),
            Err(_) => "the plugin closed its connection".into(),
        },
    }
}

fn describe_exit(status: std::io::Result<ExitStatus>) -> String {
    match status {
        Ok(status) => format!("the plugin process exited ({status})"),
        Err(e) => format!("the plugin process failed: {e}"),
    }
}
