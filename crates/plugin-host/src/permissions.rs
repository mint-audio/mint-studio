use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use url::Url;

use crate::manifest::{template_key, FolderGrant, PermissionRequest};
use crate::settings::Settings;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PermissionDenied(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
struct HostRule {
    host: String,
    /// `None` means the default port of whichever scheme is used.
    port: Option<u16>,
}

impl HostRule {
    fn parse_literal(entry: &str) -> Option<HostRule> {
        match entry.split_once(':') {
            Some((host, port)) => Some(HostRule { host: host.to_owned(), port: Some(port.parse().ok()?) }),
            None => Some(HostRule { host: entry.to_owned(), port: None }),
        }
    }

    fn from_setting_url(value: &str) -> Option<HostRule> {
        let url = Url::parse(value).ok()?;
        Some(HostRule { host: url.host_str()?.to_owned(), port: url.port() })
    }

    fn matches(&self, url: &Url) -> bool {
        url.host_str() == Some(self.host.as_str()) && self.port.or_else(|| default_port(url.scheme())) == url.port_or_known_default()
    }

    fn display(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "https" => Some(443),
        "http" => Some(80),
        _ => None,
    }
}

/// What a plugin may do, resolved from its manifest and settings and enforced by the host.
#[derive(Debug)]
pub struct Permissions {
    network: Vec<HostRule>,
    folders: BTreeSet<FolderGrant>,
    keychain: BTreeSet<String>,
    plugin_data: PathBuf,
    user_folders: Mutex<Vec<PathBuf>>,
}

impl Permissions {
    /// A `{setting}` template whose setting is unset or not a URL grants nothing.
    pub fn resolve(request: &PermissionRequest, settings: &Settings, plugin_data: PathBuf) -> Permissions {
        let network = request
            .network
            .iter()
            .filter_map(|entry| match template_key(entry) {
                Some(key) => HostRule::from_setting_url(settings.get(key)?.as_str()?),
                None => HostRule::parse_literal(entry),
            })
            .collect();
        Permissions {
            network,
            folders: request.folders.iter().copied().collect(),
            keychain: request.keychain.iter().cloned().collect(),
            plugin_data,
            user_folders: Mutex::new(Vec::new()),
        }
    }

    /// Hosts the plugin may reach, templates resolved, for showing to the user.
    pub fn network_hosts(&self) -> Vec<String> {
        self.network.iter().map(HostRule::display).collect()
    }

    pub fn check_url(&self, url: &Url) -> Result<(), PermissionDenied> {
        if self.network.iter().any(|rule| rule.matches(url)) {
            Ok(())
        } else {
            Err(PermissionDenied(format!("{} is not in this plugin's network permissions", url.host_str().unwrap_or("this host"))))
        }
    }

    pub fn check_keychain_slot(&self, slot: &str) -> Result<(), PermissionDenied> {
        if self.keychain.contains(slot) {
            Ok(())
        } else {
            Err(PermissionDenied(format!("keychain slot `{slot}` is not declared")))
        }
    }

    pub fn plugin_data_dir(&self) -> Option<&Path> {
        self.folders.contains(&FolderGrant::PluginData).then_some(self.plugin_data.as_path())
    }

    /// Records a folder the user picked; only plugins that declare `user-selected` may be granted one.
    pub fn grant_folder(&self, folder: &Path) -> Result<(), PermissionDenied> {
        if !self.folders.contains(&FolderGrant::UserSelected) {
            return Err(PermissionDenied("the plugin does not declare the user-selected folders permission".into()));
        }
        let folder = folder.canonicalize().map_err(|e| PermissionDenied(format!("cannot use folder {}: {e}", folder.display())))?;
        let mut granted = self.user_folders.lock().expect("folder grants lock");
        if !granted.contains(&folder) {
            granted.push(folder);
        }
        Ok(())
    }

    /// Withdraws a folder grant; it is not an error if the folder was never granted.
    pub fn revoke_folder(&self, folder: &Path) {
        let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
        self.user_folders.lock().expect("folder grants lock").retain(|granted| *granted != folder);
    }

    /// The granted roots as absolute paths in the form plugins receive them (no Windows `\\?\` prefix).
    pub fn granted_folders(&self) -> Vec<String> {
        let granted = self.user_folders.lock().expect("folder grants lock");
        granted.iter().map(|root| plain_path(root)).collect()
    }

    /// Carries over the folders granted to an earlier version of the same plugin, if this one still declares `user-selected`.
    pub fn inherit_folders(&self, earlier: &Permissions) {
        if self.folders.contains(&FolderGrant::UserSelected) {
            let carried = earlier.user_folders.lock().expect("folder grants lock").clone();
            *self.user_folders.lock().expect("folder grants lock") = carried;
        }
    }

    /// Resolves symlinks and `..`, then requires the file to lie inside a granted folder.
    pub fn check_path(&self, path: &Path) -> Result<PathBuf, PermissionDenied> {
        let resolved = path.canonicalize().map_err(|e| PermissionDenied(format!("cannot read {}: {e}", path.display())))?;
        let user = self.user_folders.lock().expect("folder grants lock");
        let roots = user.iter().cloned().chain(self.plugin_data_dir().and_then(|d| d.canonicalize().ok()));
        if roots.into_iter().any(|root| resolved.starts_with(root)) {
            Ok(resolved)
        } else {
            Err(PermissionDenied(format!("{} is outside the folders granted to this plugin", path.display())))
        }
    }
}

fn plain_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_owned(),
        _ => text.into_owned(),
    }
}

impl PermissionRequest {
    /// Whether this request asks for anything `granted` did not already include.
    pub fn exceeds(&self, granted: &PermissionRequest) -> bool {
        let more = |a: &[String], b: &[String]| a.iter().any(|x| !b.contains(x));
        more(&self.network, &granted.network) || more(&self.keychain, &granted.keychain) || self.folders.iter().any(|f| !granted.folders.contains(f))
    }
}
