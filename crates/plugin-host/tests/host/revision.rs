//! apiRevision negotiation (docs/plugin-api.md, Revisions), against a current plugin and one written before revisions.

use mint_studio_plugin_host::rpc::{CallError, ErrorCode};
use mint_studio_plugin_host::source::{Track, API_REVISION};
use mint_studio_plugin_host::{PluginState, Registry};
use serde_json::json;

use crate::common::{ask, indexed_manifest, plugin_dir, registry, scratch_dir, start, wait_for_state, ALL_CAPABILITIES};

const OLD_CAPABILITIES: [&str; 4] = ["browse", "search", "metadata", "resolve"];

fn code(error: &CallError) -> Option<ErrorCode> {
    match error {
        CallError::Plugin(rpc) => Some(rpc.code),
        _ => None,
    }
}

fn embedded(id: &str) -> Track {
    serde_json::from_value(json!({ "id": id, "title": "Tone", "artist": "Generator", "artworkEmbedded": true })).unwrap()
}

/// Installs a plugin and waits for it to fail, returning the reason shown to the user.
async fn fails_to_start(registry: &Registry, root: &std::path::Path, manifest: serde_json::Value) -> String {
    let id = manifest["id"].as_str().unwrap().to_owned();
    let dir = plugin_dir(root, &id, manifest);
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable(&id).await.unwrap();
    wait_for_state(&mut events, &id, |s, _| s == PluginState::Failed).await.1.unwrap()
}

#[tokio::test]
async fn a_current_plugin_agrees_on_revision_one_and_sends_the_new_track_fields() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    start(&registry, scratch.path(), indexed_manifest("org.test.current", 1, "normal", &ALL_CAPABILITIES), &[]).await;

    assert_eq!(API_REVISION, 1);
    assert_eq!(registry.api_revision("org.test.current").unwrap(), 1);
    assert_eq!(registry.capabilities("org.test.current").unwrap(), ALL_CAPABILITIES);
    let track = registry.track("org.test.current", "t2").await.unwrap();
    assert_eq!((track.genre.as_deref(), track.year, track.track_number, track.sample_rate), (Some("Test tones"), Some(2026), Some(2), Some(48000)));
    assert_eq!((track.format.as_deref(), track.content_change_token.as_deref(), track.artwork_embedded), (Some("wav"), Some("1-t2"), false));
    assert!(registry.track("org.test.current", "t1").await.unwrap().artwork_embedded);
    assert_eq!(ask(&registry, "org.test.current", "rich").await.unwrap(), "Tone 2", "revision 1 fields pass at revision 1");
}

#[tokio::test]
async fn an_old_plugin_runs_at_revision_zero_and_is_never_asked_for_the_new_methods() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let music = scratch.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    start(&registry, scratch.path(), indexed_manifest("org.test.old", 0, "normal", &OLD_CAPABILITIES), &[&music]).await;

    assert_eq!(registry.api_revision("org.test.old").unwrap(), 0);
    assert_eq!(ask(&registry, "org.test.old", "pid").await.map(|t| !t.is_empty()), Ok(true), "revision 0 requests work as before");

    let artwork = registry.artwork("org.test.old", &embedded("t1")).await.unwrap_err();
    assert_eq!(code(&artwork), Some(ErrorCode::Unsupported), "{artwork}");
    let raw = registry.call("org.test.old", "track.artwork", json!({ "id": "t1" })).await.unwrap_err();
    assert_eq!(code(&raw), Some(ErrorCode::Unsupported), "{raw}");
    assert_eq!(registry.scan("org.test.old", None, 100).err().as_ref().and_then(code), Some(ErrorCode::Unsupported));
    let locate = registry.locate("org.test.old", &music.join("a.wav")).await.unwrap_err();
    assert_eq!(code(&locate), Some(ErrorCode::Unsupported), "{locate}");
    assert_eq!(ask(&registry, "org.test.old", "calls:track.artwork").await.unwrap(), "0", "the plugin never saw a revision 1 method");
    assert_eq!(registry.status("org.test.old").unwrap().state, PluginState::Ready);
}

#[tokio::test]
async fn an_old_plugin_that_sends_revision_one_track_fields_breaks_the_protocol() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    start(&registry, scratch.path(), indexed_manifest("org.test.leaky", 0, "normal", &OLD_CAPABILITIES), &[]).await;
    let mut events = registry.subscribe();
    let error = ask(&registry, "org.test.leaky", "rich").await.unwrap_err();
    assert!(matches!(error, CallError::Protocol(_)), "{error}");
    let (_, message) = wait_for_state(&mut events, "org.test.leaky", |s, _| s == PluginState::Failed).await;
    assert!(message.unwrap().contains("apiRevision 0"));
}

#[tokio::test]
async fn an_old_plugin_that_sends_id_lists_breaks_the_protocol() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    start(&registry, scratch.path(), indexed_manifest("org.test.lists", 0, "normal", &OLD_CAPABILITIES), &[]).await;
    let mut events = registry.subscribe();
    // The host may drop the plugin before its answer to the search arrives.
    let _ = ask(&registry, "org.test.lists", r#"notify:[{"added":["t1"]}]"#).await;
    let (_, message) = wait_for_state(&mut events, "org.test.lists", |s, _| s == PluginState::Failed).await;
    assert!(message.unwrap().contains("id lists"));
}

#[tokio::test]
async fn a_plugin_may_not_offer_index_at_revision_zero_or_answer_above_the_host() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let message = fails_to_start(&registry, scratch.path(), indexed_manifest("org.test.early", 0, "normal", &ALL_CAPABILITIES)).await;
    assert!(message.contains("`index` at apiRevision 0"), "{message}");
    let message = fails_to_start(&registry, scratch.path(), indexed_manifest("org.test.ahead", 1, "claims-revision-2", &ALL_CAPABILITIES)).await;
    assert!(message.contains("apiRevision 2"), "{message}");
}
