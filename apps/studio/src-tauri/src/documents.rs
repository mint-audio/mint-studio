//! Plain JSON documents in the app data directory: `<root>/<kind>/<name>.json`.
//! Profiles, installed themes and settings live here so users can read, copy and share them.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Profiles,
    Themes,
    Settings,
}

impl Kind {
    fn dir(self) -> &'static str {
        match self {
            Kind::Profiles => "profiles",
            Kind::Themes => "themes",
            Kind::Settings => "settings",
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "code", content = "message", rename_all = "snake_case")]
pub enum DocumentError {
    InvalidName(String),
    Io(String),
}

impl From<io::Error> for DocumentError {
    fn from(error: io::Error) -> Self {
        DocumentError::Io(error.to_string())
    }
}

/// Same rule as the UI: starts with a letter or digit, then letters, digits, space, dot, dash or underscore (at most 64), no trailing space or dot.
pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    name.chars().count() <= 64
        && first.is_ascii_alphanumeric()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'))
        && !name.ends_with(' ')
        && !name.ends_with('.')
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn dir(&self, kind: Kind) -> PathBuf {
        self.root.join(kind.dir())
    }

    fn file(&self, kind: Kind, name: &str) -> Result<PathBuf, DocumentError> {
        if !is_valid_name(name) {
            return Err(DocumentError::InvalidName(format!("\"{name}\" is not a valid name")));
        }
        Ok(self.dir(kind).join(format!("{name}.json")))
    }

    pub fn list(&self, kind: Kind) -> Result<Vec<String>, DocumentError> {
        let entries = match fs::read_dir(self.dir(kind)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut names = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Some(name) = path.file_stem().and_then(|s| s.to_str()).filter(|n| is_valid_name(n)) {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn read(&self, kind: Kind, name: &str) -> Result<Option<String>, DocumentError> {
        match fs::read_to_string(self.file(kind, name)?) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes through a temporary file and renames it, so a crash never leaves half a profile.
    pub fn write(&self, kind: Kind, name: &str, content: &str) -> Result<(), DocumentError> {
        let path = self.file(kind, name)?;
        fs::create_dir_all(self.dir(kind))?;
        let partial = path.with_extension("json.partial");
        fs::write(&partial, content)?;
        fs::rename(&partial, &path)?;
        Ok(())
    }

    pub fn remove(&self, kind: Kind, name: &str) -> Result<(), DocumentError> {
        match fs::remove_file(self.file(kind, name)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
