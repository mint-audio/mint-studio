use std::path::Path;
use std::sync::Arc;

use mint_studio_plugin_host::keychain::MemoryKeychain;
use mint_studio_plugin_host::state::{granted_roots, StateError, STATE_VERSION};
use mint_studio_plugin_host::{HostError, PluginState, Registry};
use serde_json::{json, Value};

use crate::common::{config, plugin_dir, scratch_dir, source_manifest, wait_for_state};

const ID: &str = "org.test.saved";

fn open(root: &Path) -> Registry {
    Registry::new(config(root, Arc::new(MemoryKeychain::default()))).unwrap()
}

fn manifest() -> Value {
    source_manifest(ID, json!({
        "settings": [{ "key": "mode", "type": "string", "label": "Mode" }, { "key": "depth", "type": "number", "label": "Depth", "default": 2 }],
        "permissions": { "folders": ["user-selected"] },
    }))
}

#[tokio::test]
async fn enabled_state_settings_and_folders_survive_a_restart() {
    let scratch = scratch_dir();
    let plugins = scratch.path().join("plugins");
    plugin_dir(&plugins, "saved", manifest());
    let music = scratch.path().join("music");
    let gone = scratch.path().join("unplugged");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&gone).unwrap();

    let first = open(scratch.path());
    assert!(first.load_dirs(std::slice::from_ref(&plugins)).await.is_empty());
    assert_eq!(first.status(ID).unwrap().state, PluginState::Installed);
    first.configure(ID, [("mode".to_owned(), json!("browse-only"))].into()).await.unwrap();
    first.grant_folder(ID, &music).await.unwrap();
    first.grant_folder(ID, &gone).await.unwrap();
    let mut events = first.subscribe();
    first.enable(ID).await.unwrap();
    wait_for_state(&mut events, ID, |s, _| s == PluginState::Ready).await;
    first.disable(ID).await.unwrap();
    first.enable(ID).await.unwrap();
    wait_for_state(&mut events, ID, |s, _| s == PluginState::Ready).await;
    drop(first);

    let saved: Value = serde_json::from_slice(&std::fs::read(scratch.path().join("plugins.json")).unwrap()).unwrap();
    assert_eq!(saved["version"], STATE_VERSION);
    assert_eq!(saved["plugins"][ID]["settings"], json!({ "mode": "browse-only" }), "defaults are not stored");
    assert_eq!(saved["plugins"][ID]["enabled"], true);
    std::fs::remove_dir(&gone).unwrap();

    let second = open(scratch.path());
    let mut events = second.subscribe();
    let failures = second.load_dirs(&[plugins]).await;
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].plugin_id.as_deref() == Some(ID) && failures[0].message.contains("unplugged"), "{failures:?}");
    wait_for_state(&mut events, ID, |s, _| s == PluginState::Ready).await;
    assert_eq!(second.capabilities(ID).unwrap(), ["browse"], "the saved setting reached initialize");
    assert_eq!(second.settings(ID).unwrap()["depth"], 2);
    let folders = second.granted_folders(ID).unwrap();
    assert_eq!(folders.len(), 1);
    assert!(Path::new(&folders[0]).ends_with("music"));
    assert_eq!(second.saved(ID).folders.len(), 2, "an unavailable folder keeps its grant until the user revokes it");

    second.revoke_folder(ID, &gone).await.unwrap();
    second.disable(ID).await.unwrap();
    let saved = second.saved(ID);
    assert!(!saved.enabled && saved.folders.len() == 1);
}

#[tokio::test]
async fn remove_forgets_the_saved_choices() {
    let scratch = scratch_dir();
    let dir = plugin_dir(scratch.path(), "saved", manifest());
    let registry = open(scratch.path());
    registry.install(&dir, [("mode".to_owned(), json!("x"))].into()).unwrap();
    assert_eq!(registry.saved(ID).settings["mode"], "x");
    registry.remove(ID).await.unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(scratch.path().join("plugins.json")).unwrap()).unwrap();
    assert_eq!(saved["plugins"], json!({}));
}

#[tokio::test]
async fn an_unreadable_state_file_is_set_aside_and_reported() {
    let scratch = scratch_dir();
    let file = scratch.path().join("plugins.json");
    std::fs::write(&file, b"{ \"org.test.saved\": { \"enabled\": true } }").unwrap();
    let registry = open(scratch.path());
    let failures = registry.load_dirs(&[]).await;
    assert!(failures.len() == 1 && failures[0].path == file && failures[0].message.contains("plugins.json.unreadable-1"), "{failures:?}");
    assert!(scratch.path().join("plugins.json.unreadable-1").is_file(), "the old file is kept");
    assert!(!file.exists());
}

#[tokio::test]
async fn a_state_file_from_a_newer_host_is_not_touched() {
    let scratch = scratch_dir();
    let file = scratch.path().join("plugins.json");
    std::fs::write(&file, format!("{{\"version\": {}, \"plugins\": {{}}, \"future\": true}}", STATE_VERSION + 1)).unwrap();
    let opened = Registry::new(config(scratch.path(), Arc::new(MemoryKeychain::default())));
    assert!(matches!(opened, Err(HostError::State(_))));
    assert!(std::fs::read_to_string(&file).unwrap().contains("future"));
}

fn listing(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()).map(|p| (p.display().to_string(), std::fs::read(&p).unwrap())).collect();
    entries.sort();
    entries
}

#[tokio::test]
async fn granted_roots_are_read_from_the_app_data_folder_without_a_runtime() {
    let scratch = scratch_dir();
    let dir = plugin_dir(scratch.path(), "saved", manifest());
    let music = scratch.path().join("music");
    let gone = scratch.path().join("unplugged");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&gone).unwrap();
    let registry = open(scratch.path());
    registry.install(&dir, Default::default()).unwrap();
    registry.grant_folder(ID, &music).await.unwrap();
    registry.grant_folder(ID, &gone).await.unwrap();
    let saved = registry.saved(ID).folders;
    drop(registry);
    std::fs::remove_dir(&gone).unwrap();

    let before = listing(scratch.path());
    let roots = granted_roots(scratch.path(), ID).unwrap();
    assert_eq!(roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>(), saved, "every saved root, an unavailable one too");
    assert!(roots[0].ends_with("music") && roots[0].is_absolute());
    assert!(granted_roots(scratch.path(), "org.test.other").unwrap().is_empty(), "an unknown plugin has no roots");
    assert_eq!(listing(scratch.path()), before, "nothing is written");
}

/// A scripted grant names a path instead of picking one: only an existing folder given absolutely is granted.
#[tokio::test]
async fn a_named_grant_must_be_an_absolute_existing_folder() {
    let scratch = scratch_dir();
    let dir = plugin_dir(scratch.path(), "saved", manifest());
    let music = scratch.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let file = music.join("kick.wav");
    std::fs::write(&file, b"RIFF").unwrap();
    let registry = open(scratch.path());
    registry.install(&dir, Default::default()).unwrap();

    for refused in [file.clone(), scratch.path().join("missing"), "music".into()] {
        let err = registry.grant_folder(ID, &refused).await.unwrap_err();
        assert!(matches!(err, HostError::Denied(_)), "{} gave {err:?}", refused.display());
    }
    assert!(registry.granted_folders(ID).unwrap().is_empty());
    assert!(registry.saved(ID).folders.is_empty(), "a refused grant is not saved");

    registry.grant_folder(ID, &music).await.unwrap();
    assert_eq!(registry.granted_folders(ID).unwrap().len(), 1);
    registry.revoke_folder(ID, &music).await.unwrap();
    assert!(registry.saved(ID).folders.is_empty());
}

#[test]
fn granted_roots_of_a_missing_state_file_are_empty_and_nothing_is_created() {
    let scratch = scratch_dir();
    assert!(granted_roots(scratch.path(), ID).unwrap().is_empty());
    assert!(listing(scratch.path()).is_empty());
}

#[test]
fn granted_roots_refuse_an_unreadable_or_newer_file_and_leave_it_alone() {
    let scratch = scratch_dir();
    let file = scratch.path().join("plugins.json");
    std::fs::write(&file, b"{ \"org.test.saved\": { \"enabled\": true } }").unwrap();
    let before = listing(scratch.path());
    assert!(matches!(granted_roots(scratch.path(), ID), Err(StateError::Unreadable { .. })));
    assert_eq!(listing(scratch.path()), before, "an unreadable file is not set aside by a reader");

    std::fs::write(&file, format!("{{\"version\": {}, \"plugins\": {{}}}}", STATE_VERSION + 1)).unwrap();
    let before = listing(scratch.path());
    assert!(matches!(granted_roots(scratch.path(), ID), Err(StateError::Newer { found, .. }) if found == STATE_VERSION + 1));
    assert_eq!(listing(scratch.path()), before);
}
