//! The plugin registry in app state, shaped for the webview: plugin views, source calls, and failures that name the plugin.
//! The registry itself installs plugins, keeps the user's choices and downloads audio.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mint_studio_plugin_host::audio::DEFAULT_MAX_AUDIO_BYTES;
use mint_studio_plugin_host::auth::{AccountState, LoginOptions};
use mint_studio_plugin_host::keychain::{KeychainStore, OsKeychain};
use mint_studio_plugin_host::manifest::{ExtensionPoint, FolderGrant, Manifest, SettingType, SourceAuth};
use mint_studio_plugin_host::rpc::CallError;
use mint_studio_plugin_host::runtime::NodeRuntime;
use mint_studio_plugin_host::settings::Settings;
use mint_studio_plugin_host::{HostConfig, HostError, LoadFailure, Registry, Supervision};
use serde::Serialize;
use serde_json::{json, Value};

/// Shown to the UI as a rejected command; `plugin_name` is what DESIGN.md's failed states name.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginError {
    pub code: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub message: String,
}

pub struct PluginService {
    registry: Arc<Registry>,
}

/// Where plugins keep their files. Each plugin's private `plugin-data` folder sits under `data_root`.
pub struct PluginPaths {
    pub data_root: PathBuf,
    pub state_file: PathBuf,
    pub audio_cache: PathBuf,
}

/// The Node.js that runs `["node", …]` entries (docs/plugin-api.md, Runtime). Release builds use only the runtime
/// bundled at `<resources>/node/` (packaging/tauri.resources.json); debug builds use the repo's staged copy
/// (`packaging/stage/node`, written by packaging/node/fetch-node.mjs) and otherwise `node` on `PATH`.
pub fn node_runtime(resources: Option<&Path>) -> NodeRuntime {
    let binary = if cfg!(windows) { "node.exe" } else { "node" };
    if cfg!(debug_assertions) {
        let staged = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packaging/stage/node").join(binary);
        return NodeRuntime { bundled: Some(staged), search_path: true };
    }
    NodeRuntime { bundled: resources.map(|r| r.join("node").join(binary)), search_path: false }
}

fn kebab(point: ExtensionPoint) -> &'static str {
    match point {
        ExtensionPoint::Source => "source",
        ExtensionPoint::Mapping => "mapping",
        ExtensionPoint::Effect => "effect",
        ExtensionPoint::Panel => "panel",
        ExtensionPoint::Theme => "theme",
        ExtensionPoint::Analyzer => "analyzer",
        ExtensionPoint::StemModel => "stem-model",
        ExtensionPoint::ExportTarget => "export-target",
    }
}

fn host_error(manifest: Option<&Manifest>, id: &str, error: HostError) -> PluginError {
    let code = match &error {
        HostError::Denied(_) => "permission_denied",
        HostError::Unknown(_) => "not_found",
        HostError::NoSignIn => "unsupported",
        HostError::Settings(_) | HostError::Manifest(_) => "invalid_params",
        _ => "internal",
    };
    PluginError { code: code.into(), plugin_id: id.into(), plugin_name: manifest.map_or(id, |m| m.name.as_str()).into(), message: error.to_string() }
}

fn call_error(manifest: Option<&Manifest>, id: &str, error: CallError) -> PluginError {
    let code = match &error {
        CallError::Plugin(rpc) => serde_json::to_value(rpc.code).ok().and_then(|c| c.as_str().map(str::to_owned)).unwrap_or_else(|| "internal".into()),
        CallError::InvalidParams(_) => "invalid_params".into(),
        CallError::NotRunning(_) | CallError::Timeout | CallError::Closed => "unavailable".into(),
        CallError::Protocol(_) => "internal".into(),
    };
    PluginError { code, plugin_id: id.into(), plugin_name: manifest.map_or(id, |m| m.name.as_str()).into(), message: error.to_string() }
}

/// Built-in plugins that are enabled the first time they are found: Local files needs no account, only a folder.
const ON_AT_FIRST_RUN: &[&str] = &["org.mint.source.local-files"];

impl PluginService {
    pub fn new(paths: PluginPaths, node: NodeRuntime) -> Result<PluginService, HostError> {
        Self::with_keychain(paths, node, Arc::new(OsKeychain))
    }

    pub fn with_keychain(paths: PluginPaths, node: NodeRuntime, keychain: Arc<dyn KeychainStore>) -> Result<PluginService, HostError> {
        let registry = Registry::new(HostConfig {
            data_root: paths.data_root,
            state_file: paths.state_file,
            audio_cache: paths.audio_cache,
            max_audio_bytes: DEFAULT_MAX_AUDIO_BYTES,
            node,
            host_name: "Mint Studio".into(),
            host_version: env!("CARGO_PKG_VERSION").into(),
            keychain,
            supervision: Supervision::default(),
        })?;
        Ok(PluginService { registry: Arc::new(registry) })
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    fn manifest(&self, id: &str) -> Option<Manifest> {
        self.registry.manifest(id)
    }

    /// Installs every `<dir>/*/manifest.json` and restores what the user chose: settings, folders, enabled plugins. A
    /// built-in plugin the user has never turned on or off starts enabled (docs/plugin-api.md, Lifecycle).
    pub async fn load_dirs(&self, dirs: &[PathBuf]) -> Vec<LoadFailure> {
        let mut failures = self.registry.load_dirs(dirs).await;
        for id in ON_AT_FIRST_RUN.iter().filter(|id| self.registry.status(id).is_some() && !self.registry.has_saved(id)) {
            if let Err(e) = self.registry.enable(id).await {
                failures.push(LoadFailure { path: self.registry.plugin_dir(id).unwrap_or_default(), plugin_id: Some((*id).to_owned()), message: e.to_string() });
            }
        }
        failures
    }

    fn view(&self, id: &str) -> Option<Value> {
        let manifest = self.manifest(id)?;
        let status = self.registry.status(id)?;
        let values = self.registry.settings(id).unwrap_or_default();
        let folders = self.registry.granted_folders(id).unwrap_or_default();
        let auth = match manifest.source.as_ref().map(|s| &s.auth) {
            Some(SourceAuth::OidcPkce { configurable, scopes }) => json!({"kind": "oidc-pkce", "configurable": configurable, "scopes": scopes}),
            Some(SourceAuth::Token { configurable }) => json!({"kind": "token", "configurable": configurable}),
            Some(SourceAuth::Folder { multiple }) => json!({"kind": "folder", "multiple": multiple}),
            Some(SourceAuth::None) | None => json!({"kind": "none"}),
        };
        let settings: Vec<Value> = manifest
            .settings
            .iter()
            .map(|s| {
                let kind = match s.kind {
                    SettingType::String => "string",
                    SettingType::Url => "url",
                    SettingType::Boolean => "boolean",
                    SettingType::Number => "number",
                };
                json!({"key": s.key, "type": kind, "label": s.label, "required": s.required, "value": values.get(&s.key)})
            })
            .collect();
        Some(json!({
            "id": manifest.id,
            "version": manifest.version,
            "name": manifest.name,
            "description": manifest.description.clone().unwrap_or_default(),
            "extensionPoints": manifest.extension_points.iter().map(|p| kebab(*p)).collect::<Vec<_>>(),
            "permissions": {
                "network": self.registry.network_hosts(id).unwrap_or_default(),
                "folders": manifest.permissions.folders.iter().map(|f| match f { FolderGrant::UserSelected => "user-selected", FolderGrant::PluginData => "plugin-data" }).collect::<Vec<_>>(),
                "keychain": manifest.permissions.keychain,
            },
            "lifecycle": status.state.to_string(),
            "statusMessage": status.message,
            "capabilities": self.registry.capabilities(id).unwrap_or_else(|_| manifest.source.as_ref().map(|s| s.capabilities.clone()).unwrap_or_default()),
            "auth": auth,
            "settings": settings,
            "grantedFolders": folders,
        }))
    }

    pub fn list(&self) -> Vec<Value> {
        self.registry.list().iter().filter_map(|status| self.view(&status.id)).collect()
    }

    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), PluginError> {
        let outcome = if enabled { self.registry.enable(id).await } else { self.registry.disable(id).await };
        outcome.map(drop).map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    pub async fn configure(&self, id: &str, settings: Settings) -> Result<(), PluginError> {
        self.registry.configure(id, settings).await.map(drop).map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    pub async fn grant_folder(&self, id: &str, folder: &Path) -> Result<(), PluginError> {
        self.registry.grant_folder(id, folder).await.map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    pub async fn revoke_folder(&self, id: &str, folder: &Path) -> Result<(), PluginError> {
        self.registry.revoke_folder(id, folder).await.map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    /// Whether the user has the plugin on (it runs, or is starting or failing), as the state file records it.
    pub fn is_enabled(&self, id: &str) -> bool {
        self.registry.saved(id).enabled
    }

    /// The folders a plugin is granted now.
    pub fn granted_folders(&self, id: &str) -> Result<Vec<String>, PluginError> {
        self.registry.granted_folders(id).map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    /// The account of a plugin that signs in; a folder or no-auth plugin has none, which is `unsupported`, not "signed out".
    pub async fn auth_state(&self, id: &str) -> Result<AccountState, PluginError> {
        self.registry.account_state(id).await.map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    /// The host-brokered OIDC flow; `open_browser` shows the URL in the system browser.
    pub async fn sign_in(&self, id: &str, open_browser: impl FnOnce(String)) -> Result<AccountState, PluginError> {
        self.registry.sign_in(id, LoginOptions::default(), |url| open_browser(url.to_string())).await.map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    pub async fn sign_out(&self, id: &str) -> Result<(), PluginError> {
        self.registry.sign_out(id).await.map_err(|e| host_error(self.manifest(id).as_ref(), id, e))
    }

    async fn call(&self, id: &str, method: &str, params: Value) -> Result<Value, PluginError> {
        self.registry.call(id, method, params).await.map_err(|e| call_error(self.manifest(id).as_ref(), id, e))
    }

    pub async fn list_library(&self, id: &str, node: Option<String>, cursor: Option<String>) -> Result<Value, PluginError> {
        let mut params = json!({"limit": 200});
        if let Some(node) = node {
            params["node"] = node.into();
        }
        if let Some(cursor) = cursor {
            params["cursor"] = cursor.into();
        }
        self.call(id, "library.list", params).await
    }

    pub async fn search(&self, id: &str, query: &str) -> Result<Value, PluginError> {
        self.call(id, "library.search", json!({"query": query, "limit": 200})).await
    }

    /// The local audio file of a track: a `file` result in a granted folder, or a `url` result downloaded into the audio cache.
    pub async fn resolve_file(&self, id: &str, track_id: &str) -> Result<PathBuf, PluginError> {
        self.registry.resolve_audio(id, track_id, None).await.map(|file| file.path).map_err(|e| call_error(self.manifest(id).as_ref(), id, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_studio_plugin_host::keychain::MemoryKeychain;
    use std::time::{Duration, Instant};

    fn scratch(name: &str) -> PathBuf {
        let dir = crate::testutil::scratch_dir(name);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn repo_plugins() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../plugins")
    }

    /// A service whose data folder is `data` under `root`; services on the same `root` share the state file.
    fn open_service(root: &Path, data: &str) -> PluginService {
        let paths = PluginPaths { data_root: root.join(data), state_file: root.join("plugins.json"), audio_cache: root.join("audio") };
        PluginService::with_keychain(paths, node_runtime(None), Arc::new(MemoryKeychain::default())).unwrap()
    }

    async fn ready(service: &PluginService, id: &str) {
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            if service.registry.status(id).is_some_and(|s| s.state.is_serving()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("plugin never became ready: {:?}", service.registry.status(id));
    }

    #[tokio::test]
    async fn local_files_lists_resolves_and_remembers_the_grant() {
        let root = scratch("plugins-local");
        let music = root.join("music");
        std::fs::create_dir_all(&music).unwrap();
        std::fs::write(music.join("tone.wav"), b"RIFF").unwrap();
        let service = open_service(&root, "data");
        let failures = service.load_dirs(&[repo_plugins()]).await;
        assert!(failures.is_empty(), "{failures:?}");
        let listed = service.list();
        let id = "org.mint.source.local-files";
        assert!(service.is_enabled(id), "Local files is on at first run");
        assert!(listed.iter().any(|p| p["id"] == id && p["lifecycle"] != "installed" && p["lifecycle"] != "disabled"), "{listed:?}");

        service.grant_folder(id, &music).await.unwrap();
        ready(&service, id).await;
        let library = service.list_library(id, None, None).await.unwrap();
        assert!(!library["nodes"].as_array().unwrap().is_empty(), "{library}");
        let search = service.search(id, "tone").await.unwrap();
        let track = &search["tracks"][0];
        assert_eq!(track["title"], "tone");
        let file = service.resolve_file(id, track["id"].as_str().unwrap()).await.unwrap();
        assert!(file.ends_with("tone.wav"));

        let again = open_service(&root, "data2");
        assert!(again.load_dirs(&[repo_plugins()]).await.is_empty());
        ready(&again, id).await;
        assert_eq!(again.list().iter().find(|p| p["id"] == id).unwrap()["grantedFolders"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_built_in_source_the_user_turned_off_stays_off() {
        let root = scratch("plugins-stays-off");
        let service = open_service(&root, "data");
        service.load_dirs(&[repo_plugins()]).await;
        service.set_enabled("org.mint.source.local-files", false).await.unwrap();
        let again = open_service(&root, "data");
        again.load_dirs(&[repo_plugins()]).await;
        assert!(!again.is_enabled("org.mint.source.local-files"));
        assert_eq!(again.list().iter().find(|p| p["id"] == "org.mint.source.local-files").unwrap()["lifecycle"], "installed", "restored, not started");
    }

    #[tokio::test]
    async fn a_disabled_source_answers_unavailable_and_names_the_plugin() {
        let root = scratch("plugins-disabled");
        let service = open_service(&root, "data");
        service.load_dirs(&[repo_plugins()]).await;
        service.set_enabled("org.mint.source.local-files", false).await.unwrap();
        let error = service.search("org.mint.source.local-files", "x").await.unwrap_err();
        assert_eq!((error.code.as_str(), error.plugin_name.as_str()), ("unavailable", "Local files"));
    }
}
