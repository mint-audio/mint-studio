//! Finding the Node.js runtime that runs `["node", …]` plugin entries: the configured (bundled) executable,
//! or `node` on `PATH` when the host allows it, checked for a supported version before any plugin starts.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::OnceCell;

/// The entry program name that means "the host's Node.js runtime".
pub const NODE_COMMAND: &str = "node";
/// The oldest Node.js release plugins may rely on (the SDK's `engines.node`).
pub const MIN_NODE_VERSION: NodeVersion = NodeVersion { major: 22, minor: 0, patch: 0 };
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct NodeVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl NodeVersion {
    /// Parses `node --version` output such as `v22.18.0`.
    pub fn parse(text: &str) -> Option<NodeVersion> {
        let mut parts = text.trim().strip_prefix('v')?.splitn(3, '.');
        let mut next = || parts.next()?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok();
        Some(NodeVersion { major: next()?, minor: next()?, patch: next()? })
    }
}

impl std::fmt::Display for NodeVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Where the host looks for Node.js. Release builds set `bundled` to the runtime shipped with the app and
/// leave `search_path` off; development builds turn `search_path` on.
#[derive(Debug, Clone, Default)]
pub struct NodeRuntime {
    pub bundled: Option<PathBuf>,
    pub search_path: bool,
}

impl NodeRuntime {
    pub fn bundled(path: PathBuf) -> NodeRuntime {
        NodeRuntime { bundled: Some(path), search_path: false }
    }

    pub fn from_path() -> NodeRuntime {
        NodeRuntime { bundled: None, search_path: true }
    }
}

/// A usable runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    pub path: PathBuf,
    pub version: NodeVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeError {
    #[error("the Node.js runtime was not found (looked {0})")]
    NotFound(String),
    #[error("the Node.js runtime at {path} is version {found}; plugins need {MIN_NODE_VERSION} or newer")]
    TooOld { path: String, found: NodeVersion },
    #[error("the Node.js runtime at {path} cannot be used: {reason}")]
    Unusable { path: String, reason: String },
}

/// Finds and checks the runtime once; a failure is retried on the next request, so installing Node.js
/// or fixing the bundle takes effect without restarting the host.
pub(crate) struct NodeLocator {
    config: NodeRuntime,
    found: OnceCell<NodeInfo>,
}

impl NodeLocator {
    pub fn new(config: NodeRuntime) -> NodeLocator {
        NodeLocator { config, found: OnceCell::new() }
    }

    pub async fn locate(&self) -> Result<NodeInfo, RuntimeError> {
        self.found.get_or_try_init(|| async { check(&self.candidate()?).await }).await.cloned()
    }

    fn candidate(&self) -> Result<PathBuf, RuntimeError> {
        let mut looked = Vec::new();
        if let Some(bundled) = &self.config.bundled {
            if bundled.is_file() {
                return Ok(bundled.clone());
            }
            looked.push(format!("for the bundled runtime at {}", bundled.display()));
        }
        if self.config.search_path {
            if let Some(found) = search_path(std::env::var_os("PATH").as_deref()) {
                return Ok(found);
            }
            looked.push("for `node` on PATH".into());
        }
        if looked.is_empty() {
            looked.push("nowhere: no runtime is configured".into());
        }
        Err(RuntimeError::NotFound(looked.join(" and ")))
    }
}

fn search_path(path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { NODE_COMMAND };
    std::env::split_paths(path?).map(|dir| dir.join(name)).find(|candidate| candidate.is_file())
}

async fn check(path: &Path) -> Result<NodeInfo, RuntimeError> {
    let unusable = |reason: String| RuntimeError::Unusable { path: path.display().to_string(), reason };
    let mut command = Command::new(path);
    command.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let output = tokio::time::timeout(VERSION_TIMEOUT, command.output())
        .await
        .map_err(|_| unusable("`--version` did not answer in time".into()))?
        .map_err(|e| unusable(e.to_string()))?;
    if !output.status.success() {
        return Err(unusable(format!("`--version` exited with {}", output.status)));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let version = NodeVersion::parse(&text).ok_or_else(|| unusable(format!("`--version` printed {:?}", text.trim())))?;
    if version < MIN_NODE_VERSION {
        return Err(RuntimeError::TooOld { path: path.display().to_string(), found: version });
    }
    Ok(NodeInfo { path: path.to_owned(), version })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_and_order() {
        assert_eq!(NodeVersion::parse("v22.18.0\n"), Some(NodeVersion { major: 22, minor: 18, patch: 0 }));
        assert_eq!(NodeVersion::parse("v23.0.0-nightly2025"), Some(NodeVersion { major: 23, minor: 0, patch: 0 }));
        assert_eq!(NodeVersion::parse("22.1.0"), None);
        assert!(NodeVersion::parse("v20.11.1").unwrap() < MIN_NODE_VERSION);
    }
}
