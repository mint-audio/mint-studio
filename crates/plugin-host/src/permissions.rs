use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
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

    /// Records a folder the user picked or named; only plugins that declare `user-selected` may be granted one, and only
    /// an existing folder given by an absolute path.
    pub fn grant_folder(&self, folder: &Path) -> Result<(), PermissionDenied> {
        if !self.folders.contains(&FolderGrant::UserSelected) {
            return Err(PermissionDenied("the plugin does not declare the user-selected folders permission".into()));
        }
        if folder.is_relative() {
            return Err(PermissionDenied(format!("cannot use folder {}: give an absolute path", folder.display())));
        }
        let folder = folder.canonicalize().map_err(|e| PermissionDenied(format!("cannot use folder {}: {e}", folder.display())))?;
        if !folder.is_dir() {
            return Err(PermissionDenied(format!("cannot use folder {}: it is not a folder", plain_path(&folder))));
        }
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

impl Permissions {
    /// Requires an absolute `path` to lie inside a granted user-selected root, as `track.locate` needs. The file need
    /// not exist: the part that exists is resolved (symlinks included) and the rest may not climb out with `..`.
    pub fn check_in_roots(&self, path: &Path) -> Result<(), PermissionDenied> {
        let outside = || PermissionDenied(format!("{} is outside the folders granted to this plugin", path.display()));
        if !path.is_absolute() {
            return Err(PermissionDenied(format!("{} is not an absolute path", path.display())));
        }
        let resolved = resolve_existing(path).ok_or_else(outside)?;
        let roots = self.user_folders.lock().expect("folder grants lock");
        if roots.iter().any(|root| resolved.starts_with(root) || resolved.starts_with(plain_path(root))) {
            Ok(())
        } else {
            Err(outside())
        }
    }
}

/// Canonicalizes the longest existing ancestor of `path` and appends the missing names. When nothing on the path
/// resolves (a Windows volume that is offline), the path is taken as written. `None` when a missing part is `..`
/// (it could climb out of the resolved directory).
fn resolve_existing(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        if let Ok(base) = existing.canonicalize() {
            return Some(missing.into_iter().rev().fold(base, |dir, name| dir.join(name)));
        }
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                missing.push(name);
                existing = parent;
            }
            _ => break,
        }
    }
    as_written(path)
}

/// `path` without `.` components; `None` if it has a `..`.
fn as_written(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => return None,
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Some(out)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_plugin() -> Permissions {
        let request = PermissionRequest { folders: vec![FolderGrant::UserSelected], ..Default::default() };
        Permissions::resolve(&request, &Settings::new(), PathBuf::from("plugin-data"))
    }

    #[test]
    fn a_granted_root_that_has_gone_away_still_holds_its_paths() {
        let scratch = tempfile::tempdir().unwrap();
        let music = scratch.path().join("Music");
        std::fs::create_dir_all(music.join("House")).unwrap();
        let permissions = folder_plugin();
        permissions.grant_folder(&music).unwrap();
        let music = music.canonicalize().unwrap();
        std::fs::remove_dir_all(&music).unwrap();

        assert_eq!(permissions.check_in_roots(&music.join("House/Night Drive.wav")), Ok(()), "an unplugged root is not outside itself");
        assert!(permissions.check_in_roots(&music.join("House/../../Elsewhere/Pulse.wav")).is_err());
        assert!(permissions.check_in_roots(&scratch.path().join("Elsewhere/Pulse.wav")).is_err());
    }

    #[test]
    fn a_path_none_of_which_resolves_is_taken_as_written_without_climbing() {
        let nowhere = Path::new("no-such-volume-7f3a/Music/./House/Night Drive.wav");
        assert_eq!(resolve_existing(nowhere), Some(PathBuf::from("no-such-volume-7f3a/Music/House/Night Drive.wav")));
        assert_eq!(resolve_existing(Path::new("no-such-volume-7f3a/Music/../Pulse.wav")), None);
    }

    /// A root on a drive that is not mounted: nothing of the path canonicalizes, not even the drive.
    #[cfg(windows)]
    #[test]
    fn a_path_on_an_offline_drive_under_a_granted_root_is_inside_it() {
        let letter = ('D'..='Z').rev().find(|l| !Path::new(&format!("{l}:\\")).exists()).expect("a free drive letter");
        let permissions = folder_plugin();
        permissions.user_folders.lock().unwrap().push(PathBuf::from(format!(r"\\?\{letter}:\Music")));
        assert_eq!(permissions.check_in_roots(Path::new(&format!(r"{letter}:\Music\House\Night Drive.wav"))), Ok(()));
        assert!(permissions.check_in_roots(Path::new(&format!(r"{letter}:\Music\..\Pulse.wav"))).is_err());
        assert!(permissions.check_in_roots(Path::new(&format!(r"{letter}:\Other\Pulse.wav"))).is_err());
    }
}
