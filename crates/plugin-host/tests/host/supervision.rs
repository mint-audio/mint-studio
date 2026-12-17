use mint_studio_plugin_host::{HostError, PluginState};
use serde_json::{json, Value};

use crate::common::{plugin_dir, registry, scratch_dir, source_manifest, wait_for_state};

async fn search(registry: &mint_studio_plugin_host::Registry, id: &str, query: &str) -> Result<Value, mint_studio_plugin_host::rpc::CallError> {
    registry.call(id, "library.search", json!({ "query": query, "limit": 20 })).await
}

fn title(result: &Value) -> String {
    result["tracks"][0]["title"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_plugin_walks_through_its_lifecycle() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let dir = plugin_dir(scratch.path(), "a", source_manifest("org.test.a", json!({})));
    let mut events = registry.subscribe();

    assert_eq!(registry.install(&dir, Default::default()).unwrap().state, PluginState::Installed);
    assert!(matches!(registry.install(&dir, Default::default()), Err(HostError::AlreadyInstalled(_))));
    registry.enable("org.test.a").await.unwrap();
    wait_for_state(&mut events, "org.test.a", |s, _| s == PluginState::Ready).await;
    assert_eq!(registry.capabilities("org.test.a").unwrap(), ["browse", "search", "resolve"]);
    search(&registry, "org.test.a", "anything").await.unwrap();

    registry.disable("org.test.a").await.unwrap();
    assert_eq!(registry.status("org.test.a").unwrap().state, PluginState::Disabled);
    assert!(search(&registry, "org.test.a", "anything").await.is_err());
}

#[tokio::test]
async fn a_crashing_plugin_is_restarted_and_the_host_and_others_carry_on() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let crashy = plugin_dir(scratch.path(), "crashy", source_manifest("org.test.crashy", json!({})));
    let steady = plugin_dir(scratch.path(), "steady", source_manifest("org.test.steady", json!({})));
    let mut events = registry.subscribe();
    for dir in [&crashy, &steady] {
        registry.install(dir, Default::default()).unwrap();
    }
    for id in ["org.test.crashy", "org.test.steady"] {
        registry.enable(id).await.unwrap();
        wait_for_state(&mut events, id, |s, _| s == PluginState::Ready).await;
    }

    let before = title(&search(&registry, "org.test.crashy", "pid").await.unwrap());
    assert!(search(&registry, "org.test.crashy", "crash").await.is_err());
    let (_, message) = wait_for_state(&mut events, "org.test.crashy", |s, _| s == PluginState::Failed).await;
    assert!(message.unwrap().contains("exited"));
    wait_for_state(&mut events, "org.test.crashy", |s, _| s == PluginState::Ready).await;

    let after = title(&search(&registry, "org.test.crashy", "pid").await.unwrap());
    assert_ne!(before, after, "the plugin runs in a new process");
    search(&registry, "org.test.steady", "anything").await.unwrap();
    assert_eq!(registry.status("org.test.steady").unwrap().state, PluginState::Ready);
}

#[tokio::test]
async fn a_plugin_that_keeps_crashing_is_given_up_on() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let dir = plugin_dir(scratch.path(), "doomed", source_manifest("org.test.doomed", json!({ "settings": [{ "key": "mode", "type": "string", "label": "Mode", "default": "crash-on-init" }]})));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable("org.test.doomed").await.unwrap();
    let (_, message) = wait_for_state(&mut events, "org.test.doomed", |s, m| s == PluginState::Failed && m.is_some_and(|m| m.contains("stopped restarting"))).await;
    assert!(message.unwrap().contains("stopped restarting"));
    assert!(search(&registry, "org.test.doomed", "x").await.is_err());
}

#[tokio::test]
async fn an_unanswered_request_times_out_and_the_plugin_restarts() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let dir = plugin_dir(scratch.path(), "slow", source_manifest("org.test.slow", json!({})));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable("org.test.slow").await.unwrap();
    wait_for_state(&mut events, "org.test.slow", |s, _| s == PluginState::Ready).await;
    assert!(search(&registry, "org.test.slow", "hang").await.is_err());
    wait_for_state(&mut events, "org.test.slow", |s, m| s == PluginState::Failed && m.is_some_and(|m| m.contains("no answer"))).await;
    wait_for_state(&mut events, "org.test.slow", |s, _| s == PluginState::Ready).await;
}

#[tokio::test]
async fn protocol_violations_and_invalid_results_fail_the_plugin_only() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let dir = plugin_dir(scratch.path(), "bad", source_manifest("org.test.bad", json!({})));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable("org.test.bad").await.unwrap();
    wait_for_state(&mut events, "org.test.bad", |s, _| s == PluginState::Ready).await;

    assert!(search(&registry, "org.test.bad", "garbage").await.is_err());
    wait_for_state(&mut events, "org.test.bad", |s, m| s == PluginState::Failed && m.is_some_and(|m| m.contains("protocol"))).await;
    wait_for_state(&mut events, "org.test.bad", |s, _| s == PluginState::Ready).await;
    assert!(search(&registry, "org.test.bad", "badresult").await.is_err(), "a result that breaks the schema is refused");
}

#[tokio::test]
async fn status_notifications_move_the_plugin_between_states() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let dir = plugin_dir(scratch.path(), "st", source_manifest("org.test.st", json!({})));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable("org.test.st").await.unwrap();
    wait_for_state(&mut events, "org.test.st", |s, _| s == PluginState::Ready).await;
    search(&registry, "org.test.st", "status-degraded").await.unwrap();
    let (_, message) = wait_for_state(&mut events, "org.test.st", |s, _| s == PluginState::Degraded).await;
    assert_eq!(message.as_deref(), Some("slow upstream"));
}

#[tokio::test]
async fn capabilities_can_only_narrow_and_unoffered_ones_are_unsupported() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let settings = json!([{ "key": "mode", "type": "string", "label": "Mode", "default": "browse-only" }]);
    let dir = plugin_dir(scratch.path(), "n", source_manifest("org.test.n", json!({ "settings": settings })));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable("org.test.n").await.unwrap();
    wait_for_state(&mut events, "org.test.n", |s, _| s == PluginState::Ready).await;
    assert_eq!(registry.capabilities("org.test.n").unwrap(), ["browse"]);
    let error = search(&registry, "org.test.n", "x").await.unwrap_err();
    assert!(error.to_string().contains("search"), "{error}");
}

#[tokio::test]
async fn an_update_asking_for_more_permissions_stays_disabled() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let v1 = plugin_dir(scratch.path(), "v1", source_manifest("org.test.up", json!({})));
    let wider = source_manifest("org.test.up", json!({ "version": "1.1.0", "permissions": { "network": ["example.com"] } }));
    let v2 = plugin_dir(scratch.path(), "v2", wider);
    let mut events = registry.subscribe();
    registry.install(&v1, Default::default()).unwrap();
    registry.enable("org.test.up").await.unwrap();
    wait_for_state(&mut events, "org.test.up", |s, _| s == PluginState::Ready).await;
    let status = registry.update("org.test.up", &v2).await.unwrap();
    assert_eq!(status.state, PluginState::Disabled);
    assert!(registry.network_hosts("org.test.up").unwrap().contains(&"example.com".to_owned()));
}

#[tokio::test]
async fn a_plugin_claiming_capabilities_its_manifest_lacks_fails() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let settings = json!([{ "key": "mode", "type": "string", "label": "Mode", "default": "claims-extra" }]);
    let dir = plugin_dir(scratch.path(), "x", source_manifest("org.test.x", json!({ "settings": settings })));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable("org.test.x").await.unwrap();
    let (_, message) = wait_for_state(&mut events, "org.test.x", |s, _| s == PluginState::Failed).await;
    assert!(message.unwrap().contains("likes.read"));
}

fn folders_seen(result: &Value) -> Value {
    serde_json::from_str(&title(result)).unwrap()
}

#[tokio::test]
async fn granted_folders_reach_the_plugin_at_start_and_when_they_change() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let (music, more) = (scratch.path().join("music"), scratch.path().join("more"));
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&more).unwrap();
    let dir = plugin_dir(scratch.path(), "fo", source_manifest("org.test.fo", json!({ "permissions": { "folders": ["user-selected"] } })));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.grant_folder("org.test.fo", &music).await.unwrap();
    registry.enable("org.test.fo").await.unwrap();
    wait_for_state(&mut events, "org.test.fo", |s, _| s == PluginState::Ready).await;

    let root = |p: &std::path::Path| p.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
    assert_eq!(folders_seen(&search(&registry, "org.test.fo", "folders").await.unwrap()), json!([root(&music)]), "initialize carries the granted roots");

    registry.grant_folder("org.test.fo", &more).await.unwrap();
    assert_eq!(folders_seen(&search(&registry, "org.test.fo", "folders").await.unwrap()), json!([root(&music), root(&more)]), "folders.changed carries the full list");
    registry.revoke_folder("org.test.fo", &music).await.unwrap();
    assert_eq!(folders_seen(&search(&registry, "org.test.fo", "folders").await.unwrap()), json!([root(&more)]));

    registry.configure("org.test.fo", Default::default()).await.unwrap();
    wait_for_state(&mut events, "org.test.fo", |s, _| s == PluginState::Ready).await;
    assert_eq!(folders_seen(&search(&registry, "org.test.fo", "folders").await.unwrap()), json!([root(&more)]), "grants survive a restart for new settings");
}

#[tokio::test]
async fn folders_are_empty_without_grants_and_cannot_be_granted_undeclared() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let dir = plugin_dir(scratch.path(), "nf", source_manifest("org.test.nf", json!({})));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    assert!(registry.grant_folder("org.test.nf", scratch.path()).await.is_err());
    registry.enable("org.test.nf").await.unwrap();
    wait_for_state(&mut events, "org.test.nf", |s, _| s == PluginState::Ready).await;
    assert_eq!(folders_seen(&search(&registry, "org.test.nf", "folders").await.unwrap()), json!([]));
}
