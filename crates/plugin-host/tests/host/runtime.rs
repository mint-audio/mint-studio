use std::path::{Path, PathBuf};
use std::sync::Arc;

use mint_studio_plugin_host::keychain::MemoryKeychain;
use mint_studio_plugin_host::runtime::{NodeRuntime, RuntimeError};
use mint_studio_plugin_host::{PluginState, Registry};
use serde_json::json;

use crate::common::{config, plugin_dir, scratch_dir, source_manifest, wait_for_state};

const ID: &str = "org.test.runtime";

fn with_node(root: &Path, node: NodeRuntime) -> Registry {
    let mut config = config(root, Arc::new(MemoryKeychain::default()));
    config.node = node;
    Registry::new(config).unwrap()
}

fn node_on_path() -> PathBuf {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|d| d.join(name)).find(|p| p.is_file()).expect("node is needed for these tests")
}

/// A stand-in runtime that reports an old version.
#[cfg(windows)]
fn old_node(dir: &Path) -> PathBuf {
    let path = dir.join("node-old.cmd");
    std::fs::write(&path, "@echo v18.19.0\r\n").unwrap();
    path
}

/// A stand-in runtime that reports an old version.
#[cfg(unix)]
fn old_node(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("node-old");
    std::fs::write(&path, "#!/bin/sh\necho v18.19.0\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn start(registry: &Registry, root: &Path) -> (PluginState, Option<String>) {
    let dir = plugin_dir(root, "runtime", source_manifest(ID, json!({})));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable(ID).await.unwrap();
    wait_for_state(&mut events, ID, |s, _| matches!(s, PluginState::Ready | PluginState::Failed)).await
}

#[tokio::test]
async fn the_bundled_runtime_is_used_without_path() {
    let scratch = scratch_dir();
    let registry = with_node(scratch.path(), NodeRuntime::bundled(node_on_path()));
    assert_eq!(start(&registry, scratch.path()).await.0, PluginState::Ready);
    assert!(registry.node_runtime().await.unwrap().version.major >= 22);
}

#[tokio::test]
async fn a_missing_runtime_fails_the_plugin_once_with_a_named_reason() {
    let scratch = scratch_dir();
    let missing = scratch.path().join("runtime").join("node.exe");
    let registry = with_node(scratch.path(), NodeRuntime::bundled(missing.clone()));
    let (state, message) = start(&registry, scratch.path()).await;
    let message = message.unwrap();
    assert_eq!(state, PluginState::Failed);
    assert!(message.contains("Node.js runtime was not found") && message.contains(&missing.display().to_string()), "{message}");
    assert!(!message.contains("restarting"), "a missing runtime is not retried: {message}");
    assert!(matches!(registry.node_runtime().await, Err(RuntimeError::NotFound(_))));
}

#[tokio::test]
async fn an_old_runtime_is_refused_with_its_version() {
    let scratch = scratch_dir();
    let registry = with_node(scratch.path(), NodeRuntime::bundled(old_node(scratch.path())));
    let (state, message) = start(&registry, scratch.path()).await;
    let message = message.unwrap();
    assert_eq!(state, PluginState::Failed);
    assert!(message.contains("version 18.19.0") && message.contains("22.0.0 or newer"), "{message}");
}

#[tokio::test]
async fn no_configured_runtime_and_no_path_search_is_reported() {
    let scratch = scratch_dir();
    let registry = with_node(scratch.path(), NodeRuntime::default());
    let message = start(&registry, scratch.path()).await.1.unwrap();
    assert!(message.contains("no runtime is configured"), "{message}");
}
