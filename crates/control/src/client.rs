//! Who is asking: client kind, permissions and the folders path params may name.

use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::protocol::{ErrorBody, ErrorCode};
use crate::registry::Access;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Ui,
    Cli,
    Mcp,
}

/// Folders path params may name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathAccess {
    /// Any path (the UI, a CLI with no grants).
    Any,
    /// Reads inside `read` or `write` folders, writes inside `write` folders only.
    Granted { read: Vec<PathBuf>, write: Vec<PathBuf> },
}

/// One client of the executor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub kind: ClientKind,
    pub name: String,
    /// Over the control channel: relative paths are refused and Booth rules apply.
    pub remote: bool,
    pub allow_write: bool,
    pub allow_live: bool,
    pub paths: PathAccess,
}

impl Client {
    /// The app's own UI.
    pub fn ui() -> Self {
        Client { kind: ClientKind::Ui, name: "ui".into(), remote: false, allow_write: true, allow_live: true, paths: PathAccess::Any }
    }

    /// The CLI running in-process; relative paths resolve against the working directory.
    pub fn cli(allow_live: bool) -> Self {
        Client { kind: ClientKind::Cli, name: "mint".into(), remote: false, allow_write: true, allow_live, paths: PathAccess::Any }
    }

    /// `mint mcp` running in-process: reads inside `read_roots` (data dir, Local files folders) and `grants`,
    /// writes inside `grants` only.
    pub fn mcp(allow_write: bool, allow_live: bool, read_roots: Vec<PathBuf>, grants: Vec<PathBuf>) -> Self {
        Client {
            kind: ClientKind::Mcp,
            name: "mint mcp".into(),
            remote: false,
            allow_write,
            allow_live,
            paths: PathAccess::Granted { read: read_roots, write: grants },
        }
    }

    /// Checks one path param; `pointer` is its JSON pointer for the error.
    pub(crate) fn check_path(&self, raw: &str, access: Access, pointer: &str) -> Result<(), ErrorBody> {
        let refuse = |why: String| Err(ErrorBody::new(ErrorCode::RefusedPath, why).with_param(pointer));
        let path = Path::new(raw);
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else if self.remote || self.kind == ClientKind::Mcp {
            return refuse(format!("{raw} is relative; give an absolute path."));
        } else {
            match std::env::current_dir() {
                Ok(cwd) => cwd.join(path),
                Err(e) => return Err(ErrorBody::new(ErrorCode::Internal, format!("working directory unreadable: {e}"))),
            }
        };
        let PathAccess::Granted { read, write } = &self.paths else { return Ok(()) };
        let resolved = match resolve(&absolute) {
            Ok(p) => p,
            Err(e) => return refuse(format!("{raw} does not resolve: {e}")),
        };
        let roots: Vec<&PathBuf> = match access {
            Access::Read => read.iter().chain(write.iter()).collect(),
            Access::Write => write.iter().collect(),
        };
        let inside = roots.iter().any(|root| resolve(root).is_ok_and(|root| resolved.starts_with(&root)));
        if inside {
            Ok(())
        } else {
            let what = if access == Access::Write { "writes to" } else { "reads from" };
            refuse(format!("{raw} is outside the folders this client {what}; grant one with --grant."))
        }
    }
}

/// The path with symlinks and `..` resolved. A path that does not exist yet (an export target) resolves its
/// nearest existing ancestor and appends the rest, which may not contain `..` or a link: a dangling link would
/// resolve to its own name here while a writer opening the path follows it elsewhere.
pub(crate) fn resolve(path: &Path) -> io::Result<PathBuf> {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        match existing.canonicalize() {
            Ok(mut base) => {
                for part in missing.iter().rev() {
                    base.push(part);
                }
                return Ok(base);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if existing.symlink_metadata().is_ok() {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} is a link to nothing", existing.display())));
                }
                let name = match existing.components().next_back() {
                    Some(Component::Normal(name)) => name.to_owned(),
                    _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "a missing part of the path is not a plain name")),
                };
                missing.push(name);
                existing = existing.parent().ok_or(e)?;
            }
            Err(e) => return Err(e),
        }
    }
}
