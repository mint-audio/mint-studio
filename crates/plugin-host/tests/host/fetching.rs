use std::sync::atomic::Ordering;
use std::sync::Arc;

use mint_studio_plugin_host::keychain::{MemoryKeychain, PluginKeychain};
use mint_studio_plugin_host::manifest::PermissionRequest;
use mint_studio_plugin_host::permissions::Permissions;
use mint_studio_plugin_host::{PluginState, Registry};
use serde_json::{json, Value};

use crate::common::{plugin_dir, registry, scratch_dir, source_manifest, wait_for_state, TestServer};

struct Fixture {
    registry: Registry,
    server: TestServer,
    other: TestServer,
    scratch: tempfile::TempDir,
}

/// A running plugin allowed to reach `server` only, never `other`.
async fn running(extra: Value) -> Fixture {
    let scratch = scratch_dir();
    let server = TestServer::start().await;
    let other = TestServer::start().await;
    let (registry, _) = registry(scratch.path());
    let mut manifest_extra = json!({ "permissions": { "network": [format!("127.0.0.1:{}", server.port), "example.com"] } });
    for (key, value) in extra.as_object().unwrap() {
        manifest_extra["permissions"][key] = value.clone();
    }
    let dir = plugin_dir(scratch.path(), "f", source_manifest("org.test.f", manifest_extra));
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable("org.test.f").await.unwrap();
    wait_for_state(&mut events, "org.test.f", |s, _| s == PluginState::Ready).await;
    Fixture { registry, server, other, scratch }
}

async fn fetched(f: &Fixture, request: &str) -> String {
    let result = f.registry.call("org.test.f", "library.search", json!({ "query": format!("fetch:{request}"), "limit": 20 })).await.unwrap();
    result["tracks"][0]["title"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_declared_loopback_host_is_reachable_and_cookies_are_not_passed_on() {
    let f = running(json!({})).await;
    let ok = fetched(&f, &f.server.url("/ok")).await;
    assert!(ok.contains("\"status\":200") && ok.contains("hello"), "{ok}");
    let cookie = fetched(&f, &f.server.url("/cookie")).await;
    assert!(!cookie.to_lowercase().contains("set-cookie"), "{cookie}");
}

#[tokio::test]
async fn fetches_outside_the_declared_hosts_are_denied() {
    let f = running(json!({})).await;
    assert!(fetched(&f, "https://evil.example.org/ok").await.starts_with("error:permission_denied"));
    assert!(fetched(&f, &f.other.url("/ok")).await.starts_with("error:permission_denied"));
    assert!(f.other.requests.load(Ordering::SeqCst) == 0, "the undeclared server never saw a request");
}

#[tokio::test]
async fn plain_http_is_refused_except_to_loopback() {
    let f = running(json!({})).await;
    assert!(fetched(&f, "http://example.com/").await.starts_with("error:permission_denied"));
}

#[tokio::test]
async fn every_redirect_hop_is_checked() {
    let f = running(json!({})).await;
    assert!(fetched(&f, &f.server.url("/to-evil")).await.starts_with("error:permission_denied"));
    let to_other = fetched(&f, &f.server.url(&format!("/to-port?port={}", f.other.port))).await;
    assert!(to_other.starts_with("error:permission_denied"), "{to_other}");
    assert!(f.other.requests.load(Ordering::SeqCst) == 0);
    assert!(fetched(&f, &f.server.url("/loop")).await.starts_with("error:"));
}

#[tokio::test]
async fn plugins_cannot_set_credentials_and_have_no_bearer_without_sign_in() {
    let f = running(json!({})).await;
    assert!(fetched(&f, &format!("{}|authorization-header", f.server.url("/ok"))).await.starts_with("error:invalid_params"));
    assert!(fetched(&f, &format!("{}|bearer", f.server.url("/ok"))).await.starts_with("error:unauthenticated"));
    assert!(f.server.requests.load(Ordering::SeqCst) == 0);
}

#[tokio::test]
async fn size_and_time_caps_apply() {
    let f = running(json!({})).await;
    assert!(fetched(&f, &format!("{}|small-cap", f.server.url("/big"))).await.starts_with("error:"));
    assert!(fetched(&f, &format!("{}|short-timeout", f.server.url("/slow"))).await.starts_with("error:"));
}

#[tokio::test]
async fn a_resolved_file_must_lie_in_a_granted_folder() {
    let f = running(json!({ "folders": ["user-selected"] })).await;
    let music = f.scratch.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let track = music.join("a.wav");
    std::fs::write(&track, b"RIFF").unwrap();
    let resolve = |path: &std::path::Path| f.registry.call("org.test.f", "track.resolve", json!({ "id": path.to_str().unwrap() }));

    let denied = resolve(&track).await.unwrap_err().to_string();
    assert!(denied.contains("outside the folders"), "{denied}");
    f.registry.grant_folder("org.test.f", &music).await.unwrap();
    resolve(&track).await.unwrap();
    let sneaky = music.join("..").join("f").join("manifest.json");
    assert!(resolve(&sneaky).await.is_err(), "`..` cannot leave the granted folder");
}

#[tokio::test]
async fn only_declared_keychain_slots_are_usable() {
    let permissions = Permissions::resolve(&PermissionRequest { keychain: vec!["token".into()], ..Default::default() }, &Default::default(), std::path::PathBuf::from("unused"));
    let keychain = PluginKeychain::new(Arc::new(MemoryKeychain::default()), "org.test.k".into(), Arc::new(permissions));
    keychain.set("token", "secret".into()).await.unwrap();
    assert_eq!(keychain.get("token").await.unwrap().as_deref(), Some("secret"));
    assert!(keychain.set("other", "secret".into()).await.is_err());
    assert!(keychain.get("other").await.is_err());
}
