use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use url::Url;

use crate::audio::{AudioCache, AudioFile, Quality, UrlSource};
use crate::auth::{AccountState, AuthError, LoginOptions, OidcConfig, OidcSession, TOKEN_SLOT};
use crate::fetch::Broker;
use crate::host_api;
use crate::keychain::{KeychainError, KeychainStore, PluginKeychain};
use crate::manifest::{Entry, Manifest, ManifestError, SourceAuth};
use crate::permissions::{PermissionDenied, Permissions};
use crate::rpc::{CallError, ErrorCode, RpcError};
use crate::runtime::{NodeInfo, NodeLocator, NodeRuntime, RuntimeError};
use crate::settings::{self, Settings, SettingsError};
use crate::source::{self, Artwork, ArtworkCache, CoverKey, RawScanPage, ScanPage, Track, ARTWORK_CACHE_BYTES};
use crate::state::{SavedPlugin, StateError, StateFile};
use crate::supervisor::{self, Event, PluginState, PluginStatus, Runtime, RuntimeParts, Supervision};

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error("plugin {0} is already installed")]
    AlreadyInstalled(String),
    #[error("plugin {0} is not installed")]
    Unknown(String),
    #[error("an update cannot change the plugin id ({0} to {1})")]
    IdChanged(String, String),
    #[error("this plugin has no host sign-in, or its server URL is not set")]
    NoSignIn,
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Denied(#[from] PermissionDenied),
    #[error(transparent)]
    Keychain(#[from] KeychainError),
    #[error("cannot start the HTTP client: {0}")]
    HttpClient(String),
    #[error(transparent)]
    State(#[from] StateError),
    #[error("cannot remove the plugin's cached audio: {0}")]
    AudioCache(std::io::Error),
}

pub struct HostConfig {
    /// Parent of each plugin's private `plugin-data` folder.
    pub data_root: PathBuf,
    /// The versioned file with each plugin's enabled state, settings and granted folders.
    pub state_file: PathBuf,
    /// Parent of the per-plugin caches of audio downloaded from `url` results.
    pub audio_cache: PathBuf,
    /// Largest audio file the host downloads for one track (see `audio::DEFAULT_MAX_AUDIO_BYTES`).
    pub max_audio_bytes: u64,
    /// Where the Node.js runtime for `["node", …]` entries comes from.
    pub node: NodeRuntime,
    pub host_name: String,
    pub host_version: String,
    pub keychain: Arc<dyn KeychainStore>,
    pub supervision: Supervision,
}

struct Running {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

struct Slot {
    runtime: Mutex<Arc<Runtime>>,
    /// Also serialises lifecycle operations on this plugin.
    running: tokio::sync::Mutex<Option<Running>>,
}

impl Slot {
    fn runtime(&self) -> Arc<Runtime> {
        self.runtime.lock().expect("runtime lock").clone()
    }
}

/// A plugin folder that could not be installed, or a problem restoring the user's choices for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadFailure {
    pub path: PathBuf,
    pub plugin_id: Option<String>,
    pub message: String,
}

/// Installed plugins, their lifecycle and the calls into them. A plugin failing never affects the host or other plugins.
/// Every change the user makes (install, enable, settings, folders, update, remove) is saved to the state file.
pub struct Registry {
    config: HostConfig,
    http: reqwest::Client,
    events: broadcast::Sender<Event>,
    plugins: Mutex<BTreeMap<String, Arc<Slot>>>,
    state: StateFile,
    state_notice: Mutex<Option<String>>,
    audio: AudioCache,
    artwork: ArtworkCache,
    node: Arc<NodeLocator>,
}

fn capability_for(method: &str) -> Option<&'static str> {
    match method {
        "library.list" => Some("browse"),
        "library.search" => Some("search"),
        "track.get" => Some("metadata"),
        "track.resolve" => Some("resolve"),
        "library.scan" => Some("index"),
        "track.locate" => Some("locate"),
        _ => None,
    }
}

/// Methods that apiRevision 1 added; the host never calls them on a plugin at revision 0.
const REVISION_ONE_METHODS: [&str; 3] = ["track.artwork", "library.scan", "track.locate"];

/// How many times one scan starts over after the plugin refuses its cursor before the scan fails.
const MAX_SCAN_RESTARTS: u32 = 2;

fn host_refusal(code: ErrorCode, message: impl Into<String>) -> CallError {
    CallError::Plugin(RpcError::new(code, message))
}

impl Registry {
    pub fn new(config: HostConfig) -> Result<Registry, HostError> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("{}/{}", config.host_name, config.host_version))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| HostError::HttpClient(e.to_string()))?;
        let (state, notice) = StateFile::open(config.state_file.clone())?;
        Ok(Registry {
            audio: AudioCache::new(config.audio_cache.clone(), config.max_audio_bytes),
            artwork: ArtworkCache::new(ARTWORK_CACHE_BYTES),
            node: Arc::new(NodeLocator::new(config.node.clone())),
            config,
            http,
            events: broadcast::channel(256).0,
            plugins: Mutex::new(BTreeMap::new()),
            state,
            state_notice: Mutex::new(notice),
        })
    }

    /// The Node.js runtime plugins run on, or why there is none; for diagnostics in Settings.
    pub async fn node_runtime(&self) -> Result<NodeInfo, RuntimeError> {
        self.node.locate().await
    }

    /// State changes, plugin logs and library changes of every plugin.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    fn slot(&self, id: &str) -> Result<Arc<Slot>, HostError> {
        self.plugins.lock().expect("plugins lock").get(id).cloned().ok_or_else(|| HostError::Unknown(id.to_owned()))
    }

    fn build_runtime(&self, manifest: Manifest, dir: &Path, settings: Settings, state: PluginState) -> Arc<Runtime> {
        let manifest = Arc::new(manifest);
        let permissions = Arc::new(Permissions::resolve(&manifest.permissions, &settings, self.config.data_root.join(&manifest.id)));
        let auth = match manifest.source.as_ref().map(|s| &s.auth) {
            Some(SourceAuth::OidcPkce { configurable, scopes }) => configurable
                .first()
                .and_then(|key| settings.get(key)?.as_str())
                .and_then(|server| Url::parse(server).ok())
                .map(|server_url| {
                    let broker = Broker::new(self.http.clone(), permissions.clone());
                    let keychain = PluginKeychain::new(self.config.keychain.clone(), manifest.id.clone(), permissions.clone());
                    OidcSession::new(OidcConfig { server_url, scopes: scopes.clone() }, Arc::new(broker), keychain)
                }),
            _ => None,
        };
        Arc::new(Runtime::new(RuntimeParts {
            manifest,
            dir: dir.to_owned(),
            settings,
            broker: Broker::new(self.http.clone(), permissions.clone()),
            permissions,
            auth,
            node: self.node.clone(),
            supervision: self.config.supervision.clone(),
            host_info: (self.config.host_name.clone(), self.config.host_version.clone()),
            events: self.events.clone(),
            state,
        }))
    }

    fn publish(&self, runtime: &Runtime) -> PluginStatus {
        let status = runtime.status();
        let _ = self.events.send(Event::State(status.clone()));
        status
    }

    /// Installs a plugin the user added from `dir`: validates `dir/manifest.json` and saves the settings with no
    /// folders and not enabled, replacing any earlier choices for that id. The plugin is installed but not running.
    pub fn install(&self, dir: &Path, supplied: Settings) -> Result<PluginStatus, HostError> {
        let manifest = Manifest::load(dir)?;
        let settings = settings::resolve(&manifest, supplied.clone())?;
        let id = manifest.id.clone();
        self.insert(manifest, dir, settings, || self.state.update(&id, |saved| *saved = SavedPlugin { enabled: false, settings: supplied, folders: Vec::new() }))
    }

    /// Adds the plugin unless its id is taken; `record` runs first, under the same lock, and failing stops the install.
    fn insert(&self, manifest: Manifest, dir: &Path, settings: Settings, record: impl FnOnce() -> Result<(), StateError>) -> Result<PluginStatus, HostError> {
        let mut plugins = self.plugins.lock().expect("plugins lock");
        if plugins.contains_key(&manifest.id) {
            return Err(HostError::AlreadyInstalled(manifest.id));
        }
        record()?;
        let id = manifest.id.clone();
        let runtime = self.build_runtime(manifest, dir, settings, PluginState::Installed);
        let status = self.publish(&runtime);
        plugins.insert(id, Arc::new(Slot { runtime: Mutex::new(runtime), running: tokio::sync::Mutex::new(None) }));
        Ok(status)
    }

    /// Installs every `<dir>/*/manifest.json` with the user's saved choices: settings, granted folders, and starting
    /// the plugins that were enabled. Anything that cannot be restored is returned, with an unreadable state file first.
    pub async fn load_dirs(&self, dirs: &[PathBuf]) -> Vec<LoadFailure> {
        let notice = self.state_notice.lock().expect("notice lock").take();
        let mut failures: Vec<LoadFailure> = notice.map(|message| LoadFailure { path: self.config.state_file.clone(), plugin_id: None, message }).into_iter().collect();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            let mut found: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.join("manifest.json").is_file()).collect();
            found.sort();
            for plugin in found {
                self.restore(&plugin, &mut failures).await;
            }
        }
        failures
    }

    async fn restore(&self, dir: &Path, failures: &mut Vec<LoadFailure>) {
        let mut fail = |id: Option<&str>, message: String| failures.push(LoadFailure { path: dir.to_owned(), plugin_id: id.map(str::to_owned), message });
        let manifest = match Manifest::load(dir) {
            Ok(manifest) => manifest,
            Err(e) => return fail(None, e.to_string()),
        };
        let id = manifest.id.clone();
        let saved = self.state.get(&id).unwrap_or_default();
        let mut supplied = saved.settings.clone();
        supplied.retain(|key, _| manifest.settings.iter().any(|s| &s.key == key));
        let settings = match settings::resolve(&manifest, supplied) {
            Ok(settings) => settings,
            Err(e) => {
                fail(Some(&id), format!("the saved settings no longer fit the plugin and were not applied: {e}"));
                match settings::resolve(&manifest, Settings::new()) {
                    Ok(defaults) => defaults,
                    Err(e) => return fail(Some(&id), e.to_string()),
                }
            }
        };
        match self.insert(manifest, dir, settings, || Ok(())) {
            Ok(_) => {}
            Err(HostError::AlreadyInstalled(_)) => return fail(Some(&id), format!("another folder already provides {id}; this copy was skipped")),
            Err(e) => return fail(Some(&id), e.to_string()),
        }
        let Ok(slot) = self.slot(&id) else { return };
        let runtime = slot.runtime();
        for folder in &saved.folders {
            if let Err(e) = runtime.permissions.grant_folder(Path::new(folder)) {
                fail(Some(&id), format!("the granted folder {folder} is not available: {e}"));
            }
        }
        if saved.enabled {
            let mut running = slot.running.lock().await;
            Self::start(&runtime, &mut running);
        }
    }

    /// The manifest of an installed plugin.
    pub fn manifest(&self, id: &str) -> Option<Manifest> {
        self.slot(id).ok().map(|s| (*s.runtime().manifest).clone())
    }

    /// The settings the plugin runs with: the user's values with manifest defaults filled in.
    pub fn settings(&self, id: &str) -> Option<Settings> {
        self.slot(id).ok().map(|s| s.runtime().settings.clone())
    }

    /// The folder an installed plugin was loaded from.
    pub fn plugin_dir(&self, id: &str) -> Option<PathBuf> {
        self.slot(id).ok().map(|s| s.runtime().dir.clone())
    }

    /// Whether the state file holds any choice for the plugin: none on its first run.
    pub fn has_saved(&self, id: &str) -> bool {
        self.state.get(id).is_some()
    }

    /// What the state file records for the plugin, including folders that were unavailable at startup.
    pub fn saved(&self, id: &str) -> SavedPlugin {
        self.state.get(id).unwrap_or_default()
    }

    pub fn status(&self, id: &str) -> Option<PluginStatus> {
        self.slot(id).ok().map(|s| s.runtime().status())
    }

    pub fn list(&self) -> Vec<PluginStatus> {
        self.plugins.lock().expect("plugins lock").values().map(|s| s.runtime().status()).collect()
    }

    /// Hosts the plugin may currently reach, templates resolved, for showing to the user.
    pub fn network_hosts(&self, id: &str) -> Result<Vec<String>, HostError> {
        Ok(self.slot(id)?.runtime().permissions.network_hosts())
    }

    /// Capabilities the running plugin offers, after `initialize` narrowed them.
    pub fn capabilities(&self, id: &str) -> Result<Vec<String>, HostError> {
        Ok(self.slot(id)?.runtime().capabilities())
    }

    /// Starts the plugin and records that the user wants it running.
    pub async fn enable(&self, id: &str) -> Result<PluginStatus, HostError> {
        let slot = self.slot(id)?;
        let mut running = slot.running.lock().await;
        self.state.update(id, |saved| saved.enabled = true)?;
        if running.as_ref().is_some_and(|r| !r.task.is_finished()) {
            return Ok(slot.runtime().status());
        }
        let runtime = slot.runtime();
        Self::start(&runtime, &mut running);
        Ok(runtime.status())
    }

    fn start(runtime: &Arc<Runtime>, running: &mut Option<Running>) {
        runtime.set_state(PluginState::Enabled, None);
        if let Some(key) = settings::missing_required(&runtime.manifest, &runtime.settings) {
            runtime.set_state(PluginState::Failed, Some(format!("the setting `{key}` is required")));
            return;
        }
        match &runtime.manifest.entry {
            None => runtime.set_state(PluginState::Ready, None),
            Some(Entry::Http { .. }) => runtime.set_state(PluginState::Failed, Some("plugins with an http entry are not supported by this host yet".into())),
            Some(Entry::Stdio { .. }) => {
                let (stop, stop_rx) = watch::channel(false);
                *running = Some(Running { stop, task: tokio::spawn(supervisor::supervise(runtime.clone(), stop_rx)) });
            }
        }
    }

    async fn halt(running: &mut Option<Running>) {
        if let Some(Running { stop, task }) = running.take() {
            let _ = stop.send(true);
            let _ = task.await;
        }
    }

    /// Stops the plugin, signs it out (tokens are dropped on disable) and leaves it disabled.
    /// A failure to revoke at the server is reported in the status message; the local sign-out still happened.
    pub async fn disable(&self, id: &str) -> Result<PluginStatus, HostError> {
        let slot = self.slot(id)?;
        let mut running = slot.running.lock().await;
        Self::halt(&mut running).await;
        let runtime = slot.runtime();
        let message = match &runtime.auth {
            Some(auth) => auth.sign_out().await.err().map(|e| format!("signed out locally, but the server could not be told: {e}")),
            None => None,
        };
        runtime.set_state(PluginState::Disabled, message);
        self.state.update(id, |saved| saved.enabled = false)?;
        Ok(runtime.status())
    }

    /// Disables the plugin, deletes its keychain entries, cached audio and saved choices.
    /// Its data folder is left for the user to remove.
    pub async fn remove(&self, id: &str) -> Result<(), HostError> {
        self.disable(id).await?;
        let slot = self.slot(id)?;
        let runtime = slot.runtime();
        let keychain = PluginKeychain::new(self.config.keychain.clone(), id.to_owned(), runtime.permissions.clone());
        for key in &runtime.manifest.permissions.keychain {
            keychain.delete(key).await?;
        }
        self.audio.forget(id).map_err(HostError::AudioCache)?;
        self.artwork.forget(id);
        self.state.remove(id)?;
        self.plugins.lock().expect("plugins lock").remove(id);
        Ok(())
    }

    /// Replaces the settings; a running plugin restarts so its permissions and `initialize` settings agree.
    pub async fn configure(&self, id: &str, supplied: Settings) -> Result<PluginStatus, HostError> {
        let slot = self.slot(id)?;
        let mut running = slot.running.lock().await;
        let old = slot.runtime();
        let settings = settings::resolve(&old.manifest, supplied.clone())?;
        self.state.update(id, |saved| saved.settings = supplied)?;
        self.swap(&slot, &mut running, (*old.manifest).clone(), &old.dir, settings).await
    }

    /// Installs a new version from `dir`. It keeps its settings and runs again only if it asks for no new permissions;
    /// otherwise it stays disabled until the user enables it.
    pub async fn update(&self, id: &str, dir: &Path) -> Result<PluginStatus, HostError> {
        let manifest = Manifest::load(dir)?;
        if manifest.id != id {
            return Err(HostError::IdChanged(id.to_owned(), manifest.id));
        }
        let slot = self.slot(id)?;
        let mut running = slot.running.lock().await;
        let old = slot.runtime();
        let settings = settings::resolve(&manifest, old.settings.clone())?;
        let needs_consent = manifest.permissions.exceeds(&old.manifest.permissions);
        if needs_consent {
            self.state.update(id, |saved| saved.enabled = false)?;
        }
        let status = if needs_consent {
            Self::halt(&mut running).await;
            let runtime = self.build_runtime(manifest, dir, settings, PluginState::Disabled);
            runtime.permissions.inherit_folders(&old.permissions);
            runtime.set_state(PluginState::Disabled, Some("the new version asks for more permissions; review them and enable the plugin".into()));
            *slot.runtime.lock().expect("runtime lock") = runtime.clone();
            runtime.status()
        } else {
            self.swap(&slot, &mut running, manifest, dir, settings).await?
        };
        Ok(status)
    }

    /// Replaces a plugin's runtime, restarting it if the user had enabled it.
    async fn swap(&self, slot: &Slot, running: &mut Option<Running>, manifest: Manifest, dir: &Path, settings: Settings) -> Result<PluginStatus, HostError> {
        let old = slot.runtime();
        let was_active = !matches!(old.status().state, PluginState::Installed | PluginState::Disabled);
        Self::halt(running).await;
        let runtime = self.build_runtime(manifest, dir, settings, old.status().state);
        runtime.permissions.inherit_folders(&old.permissions);
        *slot.runtime.lock().expect("runtime lock") = runtime.clone();
        if was_active {
            Self::start(&runtime, running);
        }
        Ok(self.publish(&runtime))
    }

    /// The `apiRevision` agreed with the running plugin in `initialize` (0 for a plugin that predates revision 1).
    pub fn api_revision(&self, id: &str) -> Result<u32, HostError> {
        Ok(self.slot(id)?.runtime().revision())
    }

    /// Sends a request to a running plugin. Capabilities the plugin does not offer, and methods above the agreed
    /// `apiRevision`, are `unsupported`; a `track.locate` path outside the granted roots is `permission_denied`
    /// without asking the plugin; a resolved file must lie in a folder granted to the plugin. A `file:` artwork URI
    /// that is not a file inside a granted folder is dropped from the Track. A result that uses a feature above the
    /// agreed revision, or a malformed `track.artwork` image, is a protocol violation.
    pub async fn call(&self, id: &str, method: &str, params: Value) -> Result<Value, CallError> {
        let (client, result) = self.request(id, method, params).await?;
        if method == "track.artwork" {
            source::decode_artwork(&result).map_err(|reason| client.violation(reason))?;
        }
        Ok(result)
    }

    async fn request(&self, id: &str, method: &str, params: Value) -> Result<(crate::transport::RpcClient, Value), CallError> {
        let runtime = self.slot(id).map_err(|e| CallError::NotRunning(e.to_string()))?.runtime();
        let client = runtime.client()?;
        let revision = runtime.revision();
        if let Some(capability) = capability_for(method) {
            if !runtime.capabilities().iter().any(|c| c == capability) {
                return Err(host_refusal(ErrorCode::Unsupported, format!("the plugin does not offer `{capability}`")));
            }
        }
        if revision < 1 && REVISION_ONE_METHODS.contains(&method) {
            return Err(host_refusal(ErrorCode::Unsupported, format!("the plugin speaks apiRevision {revision}, which has no `{method}`")));
        }
        if method == "track.locate" {
            let path = params["path"].as_str().unwrap_or_default();
            runtime.permissions.check_in_roots(Path::new(path)).map_err(|e| host_refusal(ErrorCode::PermissionDenied, e.to_string()))?;
        }
        let mut result = client.request(method, params).await?;
        if let Some(reason) = source::above_revision(revision, method, &result) {
            return Err(client.violation(reason));
        }
        for track in source::tracks_mut(method, &mut result) {
            let local = track["artwork"].as_str().and_then(|uri| Url::parse(uri).ok()).filter(|url| url.scheme() == "file");
            if local.is_some_and(|url| url.to_file_path().map_or(true, |path| runtime.permissions.check_path(&path).is_err())) {
                track.as_object_mut().expect("a schema-checked Track is an object").remove("artwork");
            }
        }
        if method == "track.resolve" && result["kind"] == "file" {
            let path = result["path"].as_str().unwrap_or_default();
            runtime.permissions.check_path(Path::new(path)).map_err(|e| host_refusal(ErrorCode::PermissionDenied, e.to_string()))?;
        }
        Ok((client, result))
    }

    /// `track.get` as a typed track, for example for the ids of a `LibraryChange::Tracks`.
    pub async fn track(&self, id: &str, track_id: &str) -> Result<Track, CallError> {
        let result = self.call(id, "track.get", json!({ "id": track_id })).await?;
        serde_json::from_value(result).map_err(|e| CallError::Protocol(format!("track.get result: {e}")))
    }

    /// The cover of `track`. An embedded one (`artwork_embedded`) comes from `track.artwork`, cached per
    /// `content_change_token`; an `artwork` URI is fetched by the host (see `host_api::fetch_artwork`) and cached by
    /// URI. A track with neither is `not_found` without asking the plugin.
    pub async fn artwork(&self, id: &str, track: &Track) -> Result<Artwork, CallError> {
        let (cover, token) = match (&track.artwork, track.artwork_embedded) {
            (_, true) => (CoverKey::Embedded(track.id.clone()), track.content_change_token.as_deref()),
            (Some(uri), false) => (CoverKey::Url(uri.clone()), None),
            (None, false) => return Err(host_refusal(ErrorCode::NotFound, "the track has no artwork")),
        };
        if let Some(art) = self.artwork.get(id, &cover, token) {
            return Ok(art);
        }
        let art = match &cover {
            CoverKey::Embedded(track_id) => {
                let (client, result) = self.request(id, "track.artwork", json!({ "id": track_id })).await?;
                source::decode_artwork(&result).map_err(|reason| client.violation(reason))?
            }
            CoverKey::Url(uri) => {
                let runtime = self.slot(id).map_err(|e| CallError::NotRunning(e.to_string()))?.runtime();
                host_api::fetch_artwork(&runtime, uri).await.map_err(CallError::Plugin)?
            }
        };
        self.artwork.put(id, &cover, token, art.clone());
        Ok(art)
    }

    /// The source track id of the audio file at `path` (absolute), for a plugin with `locate`. A path outside every
    /// granted root is `permission_denied` and the plugin is not asked; `not_found` means the source holds no track
    /// for the file. Follow with `track` for its metadata.
    pub async fn locate(&self, id: &str, path: &Path) -> Result<String, CallError> {
        let text = path.to_str().ok_or_else(|| host_refusal(ErrorCode::PermissionDenied, format!("{} is not a path plugins can be given", path.display())))?;
        let result = self.call(id, "track.locate", json!({ "path": text })).await?;
        result["id"].as_str().map(str::to_owned).ok_or_else(|| CallError::Protocol("track.locate answered without an id".into()))
    }

    /// Starts a `library.scan` of a plugin with `index`: a full scan without `since`, otherwise an incremental one
    /// from that watermark. One scan per plugin runs at a time (another is `unavailable`); rescan notifications
    /// that arrive during it are held back and sent as one `LibraryChange::Rescan` when the `Scan` is dropped.
    pub fn scan(&self, id: &str, since: Option<&str>, limit: u32) -> Result<Scan<'_>, CallError> {
        let runtime = self.slot(id).map_err(|e| CallError::NotRunning(e.to_string()))?.runtime();
        runtime.client()?;
        if !runtime.capabilities().iter().any(|c| c == "index") || runtime.revision() < 1 {
            return Err(host_refusal(ErrorCode::Unsupported, "the plugin does not offer `index`"));
        }
        if !runtime.begin_scan() {
            return Err(host_refusal(ErrorCode::Unavailable, "a scan of this source is already running"));
        }
        Ok(Scan {
            registry: self,
            plugin_id: id.to_owned(),
            since: since.map(str::to_owned),
            limit,
            cursor: None,
            first_page: true,
            restarts: 0,
            finished: false,
            runtime,
        })
    }

    /// Resolves a track to a local file to prepare. A `file` result must lie in a granted folder. A `url` result is
    /// downloaded by the host into its audio cache (resumable `Range` requests, the size limit, the plugin's network
    /// permissions, and the bearer token attached by the host when `auth` is `host-bearer`); a finished download is
    /// returned again without asking the plugin.
    pub async fn resolve_audio(&self, id: &str, track_id: &str, quality: Option<Quality>) -> Result<AudioFile, CallError> {
        let entry = self.audio.entry(id, track_id, quality);
        let _working = entry.lock().await;
        if let Some(file) = entry.complete() {
            return Ok(file);
        }
        let mut params = json!({ "id": track_id });
        if let Some(quality) = quality {
            params["quality"] = json!(quality);
        }
        let resolved = self.call(id, "track.resolve", params.clone()).await?;
        if resolved["kind"] == "file" {
            let path = PathBuf::from(resolved["path"].as_str().unwrap_or_default());
            return Ok(AudioFile { path, format: resolved["format"].as_str().map(str::to_owned), cached: false });
        }
        let runtime = self.slot(id).map_err(|e| CallError::NotRunning(e.to_string()))?.runtime();
        let source = UrlSource::parse(&resolved).map_err(CallError::Plugin)?;
        let renew = || {
            let params = params.clone();
            async move {
                let again = self.call(id, "track.resolve", params).await.map_err(|e| match e {
                    CallError::Plugin(error) => error,
                    other => RpcError::new(ErrorCode::Unavailable, other.to_string()),
                })?;
                if again["kind"] != "url" {
                    return Err(RpcError::new(ErrorCode::Internal, "the plugin renewed an expired audio link with a file"));
                }
                UrlSource::parse(&again)
            }
        };
        self.audio.download(&runtime, &entry, source, renew).await.map_err(CallError::Plugin)
    }

    fn sign_in_runtime(&self, id: &str) -> Result<Arc<Runtime>, HostError> {
        let runtime = self.slot(id)?.runtime();
        match runtime.auth {
            Some(_) => Ok(runtime),
            None => Err(HostError::NoSignIn),
        }
    }

    async fn announce(runtime: &Runtime, state: &AccountState) {
        if let Ok(client) = runtime.client() {
            let _ = client.notify("auth.changed", json!(state)).await;
        }
    }

    /// Runs the browser sign-in; `open_browser` receives the URL to show the user.
    pub async fn sign_in(&self, id: &str, options: LoginOptions, open_browser: impl FnOnce(Url)) -> Result<AccountState, HostError> {
        let runtime = self.sign_in_runtime(id)?;
        let auth = runtime.auth.as_ref().ok_or(HostError::NoSignIn)?;
        runtime.permissions.check_keychain_slot(TOKEN_SLOT)?;
        let state = auth.login(options, open_browser).await?;
        Self::announce(&runtime, &state).await;
        Ok(state)
    }

    pub async fn sign_out(&self, id: &str) -> Result<(), HostError> {
        let runtime = self.sign_in_runtime(id)?;
        let auth = runtime.auth.as_ref().ok_or(HostError::NoSignIn)?;
        let outcome = auth.sign_out().await;
        let state = auth.state().await?;
        Self::announce(&runtime, &state).await;
        Ok(outcome?)
    }

    pub async fn account_state(&self, id: &str) -> Result<AccountState, HostError> {
        let runtime = self.sign_in_runtime(id)?;
        let auth = runtime.auth.as_ref().ok_or(HostError::NoSignIn)?;
        Ok(auth.state().await?)
    }

    /// Grants a folder the user picked for a plugin with `auth.kind: folder`, saves it and tells a running plugin.
    pub async fn grant_folder(&self, id: &str, folder: &Path) -> Result<(), HostError> {
        let runtime = self.slot(id)?.runtime();
        let before = runtime.permissions.granted_folders();
        runtime.permissions.grant_folder(folder)?;
        let added: Vec<String> = runtime.permissions.granted_folders().into_iter().filter(|f| !before.contains(f)).collect();
        let saved = self.state.update(id, |saved| saved.folders.extend(added.iter().filter(|f| !saved.folders.contains(f)).cloned().collect::<Vec<_>>()));
        if let Err(e) = saved {
            for folder in &added {
                runtime.permissions.revoke_folder(Path::new(folder));
            }
            return Err(e.into());
        }
        Self::announce_folders(&runtime).await;
        Ok(())
    }

    /// Withdraws a granted folder (also one that was unavailable at startup), saves that and tells a running plugin.
    pub async fn revoke_folder(&self, id: &str, folder: &Path) -> Result<(), HostError> {
        let runtime = self.slot(id)?.runtime();
        let before = runtime.permissions.granted_folders();
        runtime.permissions.revoke_folder(folder);
        let after = runtime.permissions.granted_folders();
        let given = folder.to_string_lossy();
        self.state.update(id, |saved| saved.folders.retain(|f| *f != given && (after.contains(f) || !before.contains(f))))?;
        Self::announce_folders(&runtime).await;
        Ok(())
    }

    /// The folders currently granted to the plugin, as it sees them.
    pub fn granted_folders(&self, id: &str) -> Result<Vec<String>, HostError> {
        Ok(self.slot(id)?.runtime().permissions.granted_folders())
    }

    async fn announce_folders(runtime: &Runtime) {
        if let Ok(client) = runtime.client() {
            let _ = client.notify("folders.changed", json!({ "folders": runtime.permissions.granted_folders() })).await;
        }
    }
}

/// A running `library.scan`, page by page. Dropping it ends the scan.
pub struct Scan<'a> {
    registry: &'a Registry,
    plugin_id: String,
    since: Option<String>,
    limit: u32,
    cursor: Option<String>,
    /// The next page starts a pass over the source (the first, or the first after a restart).
    first_page: bool,
    restarts: u32,
    finished: bool,
    runtime: Arc<Runtime>,
}

impl Scan<'_> {
    /// The next page, or `None` once the page with the watermark has been returned. A cursor the plugin refuses
    /// (`invalid_params`) starts the scan over, and that page says `restarted`. Any error ends the scan.
    pub async fn next_page(&mut self) -> Result<Option<ScanPage>, CallError> {
        if self.finished {
            return Ok(None);
        }
        let page = self.fetch().await;
        if !matches!(page, Ok(ref page) if page.watermark.is_none()) {
            self.finished = true;
        }
        page.map(Some)
    }

    async fn fetch(&mut self) -> Result<ScanPage, CallError> {
        let mut restarted = false;
        let (client, result) = loop {
            let mut params = json!({ "limit": self.limit });
            if let Some(since) = &self.since {
                params["since"] = json!(since);
            }
            if let Some(cursor) = &self.cursor {
                params["cursor"] = json!(cursor);
            }
            match self.registry.request(&self.plugin_id, "library.scan", params).await {
                Err(CallError::Plugin(error)) if error.code == ErrorCode::InvalidParams && self.cursor.is_some() && self.restarts < MAX_SCAN_RESTARTS => {
                    self.restarts += 1;
                    self.cursor = None;
                    self.first_page = true;
                    restarted = true;
                }
                outcome => break outcome?,
            }
        };
        let raw: RawScanPage = serde_json::from_value(result).map_err(|e| CallError::Protocol(format!("library.scan result: {e}")))?;
        if raw.tracks.len() > self.limit as usize {
            return Err(client.violation(format!("library.scan answered {} tracks for a limit of {}", raw.tracks.len(), self.limit)));
        }
        if raw.reset && !self.first_page {
            return Err(client.violation("library.scan set `reset` on a page other than the first".into()));
        }
        self.first_page = false;
        self.cursor = raw.next.clone();
        Ok(ScanPage { tracks: raw.tracks, removed: raw.removed, reset: raw.reset, restarted, next: raw.next, watermark: raw.watermark })
    }
}

impl Drop for Scan<'_> {
    fn drop(&mut self) {
        self.runtime.end_scan();
    }
}
