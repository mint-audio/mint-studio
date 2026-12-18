//! The user's choices per plugin (enabled, settings, granted folders), kept in one versioned JSON file.
//! Secrets never go here: sign-in records live in the OS keychain.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::settings::Settings;

/// The version of the state file layout this host reads and writes.
pub const STATE_VERSION: u32 = 1;

/// The state file's name inside the app's data folder, where the app keeps it.
pub const STATE_FILE_NAME: &str = "plugins.json";

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("cannot read the plugin state file {path}: {source}")]
    Read { path: String, source: std::io::Error },
    #[error("cannot save the plugin state file {path}: {source}")]
    Write { path: String, source: std::io::Error },
    #[error("the plugin state file {path} is version {found}, written by a newer Mint Studio; this one reads version {STATE_VERSION}")]
    Newer { path: String, found: u32 },
    #[error("the plugin state file {path} cannot be understood: {reason}")]
    Unreadable { path: String, reason: String },
}

/// What the user decided for one plugin.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPlugin {
    #[serde(default)]
    pub enabled: bool,
    /// The values the user supplied; manifest defaults are not stored.
    #[serde(default)]
    pub settings: Settings,
    /// Granted `user-selected` roots, in the form plugins receive them.
    #[serde(default)]
    pub folders: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    #[serde(default)]
    plugins: BTreeMap<String, SavedPlugin>,
}

#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

enum Parsed {
    Current(BTreeMap<String, SavedPlugin>),
    Newer(u32),
    Unreadable(String),
}

fn parse(bytes: &[u8]) -> Parsed {
    if let Ok(VersionOnly { version }) = serde_json::from_slice(bytes) {
        if version > STATE_VERSION {
            return Parsed::Newer(version);
        }
    }
    match serde_json::from_slice::<Document>(bytes) {
        Ok(Document { version: STATE_VERSION, plugins }) => Parsed::Current(plugins),
        Ok(Document { version, .. }) => Parsed::Unreadable(format!("it is version {version}, not {STATE_VERSION}")),
        Err(e) => Parsed::Unreadable(e.to_string()),
    }
}

/// The `user-selected` roots granted to plugin `id`, read from the state file in `app_data` for tools that run
/// without the plugin runtime. Starts no plugin and writes nothing: a missing file or an unknown plugin has no roots,
/// and an unreadable file or one from a newer host is an error and left as it is. Roots are returned as saved, so one
/// on a drive that is not connected is still listed.
pub fn granted_roots(app_data: &Path, id: &str) -> Result<Vec<PathBuf>, StateError> {
    let path = app_data.join(STATE_FILE_NAME);
    let shown = path.display().to_string();
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(StateError::Read { path: shown, source }),
    };
    match parse(&bytes) {
        Parsed::Current(plugins) => Ok(plugins.get(id).map(|saved| saved.folders.iter().map(PathBuf::from).collect()).unwrap_or_default()),
        Parsed::Newer(found) => Err(StateError::Newer { path: shown, found }),
        Parsed::Unreadable(reason) => Err(StateError::Unreadable { path: shown, reason }),
    }
}

pub(crate) struct StateFile {
    path: PathBuf,
    plugins: Mutex<BTreeMap<String, SavedPlugin>>,
}

impl StateFile {
    /// Reads the file; a missing file is an empty state. An unreadable file is moved aside so the next save cannot
    /// destroy it, and the returned notice says where it went. A file from a newer host is an error, never overwritten.
    pub fn open(path: PathBuf) -> Result<(StateFile, Option<String>), StateError> {
        let shown = path.display().to_string();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((StateFile { path, plugins: Mutex::default() }, None)),
            Err(source) => return Err(StateError::Read { path: shown, source }),
        };
        match parse(&bytes) {
            Parsed::Current(plugins) => Ok((StateFile { path, plugins: Mutex::new(plugins) }, None)),
            Parsed::Newer(found) => Err(StateError::Newer { path: shown, found }),
            Parsed::Unreadable(reason) => Self::set_aside(path, &reason),
        }
    }

    fn set_aside(path: PathBuf, reason: &str) -> Result<(StateFile, Option<String>), StateError> {
        let aside = (1..).map(|n| sibling(&path, &format!("unreadable-{n}"))).find(|p| !p.exists()).expect("a free name");
        std::fs::rename(&path, &aside).map_err(|source| StateError::Write { path: path.display().to_string(), source })?;
        let notice = format!("the plugin state file could not be read ({reason}); it was moved to {} and plugin choices start empty", aside.display());
        Ok((StateFile { path, plugins: Mutex::default() }, Some(notice)))
    }

    pub fn get(&self, id: &str) -> Option<SavedPlugin> {
        self.plugins.lock().expect("state lock").get(id).cloned()
    }

    /// Changes one plugin's record and saves the whole file atomically; on failure nothing changes.
    pub fn update(&self, id: &str, change: impl FnOnce(&mut SavedPlugin)) -> Result<(), StateError> {
        let mut plugins = self.plugins.lock().expect("state lock");
        let mut next = plugins.clone();
        change(next.entry(id.to_owned()).or_default());
        self.save(&next)?;
        *plugins = next;
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<(), StateError> {
        let mut plugins = self.plugins.lock().expect("state lock");
        if !plugins.contains_key(id) {
            return Ok(());
        }
        let mut next = plugins.clone();
        next.remove(id);
        self.save(&next)?;
        *plugins = next;
        Ok(())
    }

    /// Writes a sibling temporary file, flushes it to disk and renames it over the old one.
    fn save(&self, plugins: &BTreeMap<String, SavedPlugin>) -> Result<(), StateError> {
        let error = |source| StateError::Write { path: self.path.display().to_string(), source };
        let document = Document { version: STATE_VERSION, plugins: plugins.clone() };
        let bytes = serde_json::to_vec_pretty(&document).expect("state serialises");
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(error)?;
        }
        let temporary = sibling(&self.path, "tmp");
        let written = std::fs::File::create(&temporary).and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        });
        if let Err(e) = written.and_then(|()| std::fs::rename(&temporary, &self.path)) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error(e));
        }
        Ok(())
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{suffix}"));
    path.with_file_name(name)
}
