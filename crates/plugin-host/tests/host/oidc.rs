use std::process::Stdio;
use std::sync::Arc;

use mint_studio_plugin_host::auth::{LoginOptions, SignIn};
use mint_studio_plugin_host::keychain::KeychainStore;
use mint_studio_plugin_host::{PluginState, Registry};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::common::{plugin_dir, registry, scratch_dir, wait_for_state};

const ID: &str = "org.test.mint";

struct Mock {
    url: String,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    _child: Child,
}

async fn start_mock() -> Mock {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let module = url::Url::from_file_path(base.join("../../spikes/oidc/mock-mint.mjs").canonicalize().unwrap()).unwrap();
    let mut child = Command::new("node")
        .arg(base.join("tests/fixtures/mock-mint.mjs"))
        .env("MOCK_MINT_MODULE", module.as_str())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("node is needed to run the mock Mint server");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first = lines.next_line().await.unwrap().expect("the mock prints its URL");
    let url = first.strip_prefix("MOCK Mint on ").expect("mock banner").trim().to_owned();
    Mock { url, stdin: child.stdin.take().unwrap(), lines, _child: child }
}

impl Mock {
    async fn expire_access_tokens(&mut self) {
        self.stdin.write_all(b"expire\n").await.unwrap();
        self.stdin.flush().await.unwrap();
        assert_eq!(self.lines.next_line().await.unwrap().as_deref(), Some("expired"));
    }
}

/// Stands in for the browser: the mock approves at once and redirects back to the host's loopback listener.
async fn browser(authorize: url::Url) {
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let response = client.get(authorize).send().await.unwrap();
    let back = response.headers()["location"].to_str().unwrap().to_owned();
    reqwest::get(back).await.unwrap();
}

async fn fetch_me(registry: &Registry, base: &str) -> Result<String, mint_studio_plugin_host::rpc::CallError> {
    let result = registry.call(ID, "library.search", json!({ "query": format!("fetch:{base}/api/v1/me|bearer"), "limit": 20 })).await?;
    Ok(result["tracks"][0]["title"].as_str().unwrap().to_owned())
}

async fn installed(mock: &Mock) -> (Registry, Arc<dyn KeychainStore>, tempfile::TempDir) {
    installed_with(mock, json!(["browse", "search", "metadata", "likes.read"])).await
}

async fn installed_with(mock: &Mock, capabilities: Value) -> (Registry, Arc<dyn KeychainStore>, tempfile::TempDir) {
    let scratch = scratch_dir();
    let (registry, keychain) = registry(scratch.path());
    let manifest = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fixtures/plugin-manifest/valid/mint-source.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&manifest).unwrap();
    manifest["id"] = json!(ID);
    manifest["entry"]["command"] = json!(["node", "plugin.mjs"]);
    manifest["source"]["capabilities"] = capabilities;
    let dir = plugin_dir(scratch.path(), "mint", manifest);
    let mut settings = std::collections::BTreeMap::new();
    settings.insert("serverUrl".to_owned(), json!(mock.url));
    registry.install(&dir, settings).unwrap();
    (registry, keychain, scratch)
}


#[tokio::test]
async fn signs_in_with_pkce_refreshes_and_signs_out() {
    let mut mock = start_mock().await;
    let (registry, keychain, _scratch) = installed(&mock).await;
    let mut events = registry.subscribe();
    assert_eq!(registry.account_state(ID).await.unwrap().state, SignIn::SignedOut);

    let state = registry.sign_in(ID, LoginOptions::default(), |url| {
        assert_eq!(url.path(), "/oauth/authorize");
        assert!(url.query_pairs().any(|(k, v)| k == "code_challenge_method" && v == "S256"));
        tokio::spawn(browser(url));
    }).await.unwrap();
    assert_eq!(state.state, SignIn::SignedIn);
    assert!(keychain.get(ID, "token").unwrap().is_some_and(|t| t.contains("refresh_token")), "the refresh token is in the keychain");

    registry.enable(ID).await.unwrap();
    wait_for_state(&mut events, ID, |s, _| s == PluginState::Ready).await;
    let signed_in = fetch_me(&registry, &mock.url).await.unwrap();
    assert!(signed_in.contains("\"status\":200"), "{signed_in}");

    mock.expire_access_tokens().await;
    let refreshed = fetch_me(&registry, &mock.url).await.unwrap();
    assert!(refreshed.contains("\"status\":200"), "an expired access token is refreshed with the rotating refresh token: {refreshed}");
    let rotated = keychain.get(ID, "token").unwrap().unwrap();
    mock.expire_access_tokens().await;
    fetch_me(&registry, &mock.url).await.unwrap();
    assert_ne!(rotated, keychain.get(ID, "token").unwrap().unwrap(), "each refresh stores the new refresh token");

    let record: Value = serde_json::from_str(&keychain.get(ID, "token").unwrap().unwrap()).unwrap();
    registry.sign_out(ID).await.unwrap();
    let replay = reqwest::Client::new()
        .post(format!("{}/oauth/token", mock.url))
        .form(&[("grant_type", "refresh_token"), ("client_id", record["client_id"].as_str().unwrap()), ("refresh_token", record["refresh_token"].as_str().unwrap())])
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), 400, "the server revoked the refresh token");
    assert_eq!(registry.account_state(ID).await.unwrap().state, SignIn::SignedOut);
    assert!(!keychain.get(ID, "token").unwrap().unwrap().contains("refresh_token\":\""), "no refresh token is kept");
    let after = fetch_me(&registry, &mock.url).await.unwrap();
    assert!(after.starts_with("error:unauthenticated"), "{after}");
}

#[tokio::test]
async fn a_wrong_state_is_refused() {
    let mock = start_mock().await;
    let (registry, keychain, _scratch) = installed(&mock).await;
    let outcome = registry.sign_in(ID, LoginOptions { timeout: std::time::Duration::from_secs(10), ..Default::default() }, |url| {
        tokio::spawn(async move {
            let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
            let response = client.get(url).send().await.unwrap();
            let mut back = url::Url::parse(response.headers()["location"].to_str().unwrap()).unwrap();
            let pairs: Vec<(String, String)> = back.query_pairs().map(|(k, v)| (k.to_string(), if k == "state" { "forged".into() } else { v.into_owned() })).collect();
            back.query_pairs_mut().clear().extend_pairs(pairs);
            let _ = reqwest::get(back).await;
        });
    }).await;
    assert!(outcome.is_err());
    assert!(keychain.get(ID, "token").unwrap().is_none());
}

#[tokio::test]
async fn host_bearer_audio_is_downloaded_and_survives_an_expired_access_token() {
    let mut mock = start_mock().await;
    let (registry, keychain, _scratch) = installed_with(&mock, json!(["browse", "search", "resolve"])).await;
    let mut events = registry.subscribe();
    registry.sign_in(ID, LoginOptions::default(), |url| {
        tokio::spawn(browser(url));
    }).await.unwrap();
    registry.enable(ID).await.unwrap();
    wait_for_state(&mut events, ID, |s, _| s == PluginState::Ready).await;
    let base = mock.url.clone();
    let track = |n: u32| json!({ "results": [{ "kind": "url", "url": format!("{base}/api/player/audio/{n}"), "auth": "host-bearer", "format": "wav" }] }).to_string();

    let first = registry.resolve_audio(ID, &track(1), None).await.unwrap();
    let bytes = std::fs::read(&first.path).unwrap();
    assert!(bytes.starts_with(b"RIFF") && bytes.len() == 8044, "{} bytes", bytes.len());
    assert!(first.path.to_string_lossy().ends_with(".wav"));

    let before = keychain.get(ID, "token").unwrap().unwrap();
    mock.expire_access_tokens().await;
    let second = registry.resolve_audio(ID, &track(2), None).await.unwrap();
    assert_eq!(std::fs::read(&second.path).unwrap(), bytes, "the expired access token was refreshed and the download completed");
    assert_ne!(before, keychain.get(ID, "token").unwrap().unwrap(), "the rotated refresh token was saved");

    registry.sign_out(ID).await.unwrap();
    let error = registry.resolve_audio(ID, &track(3), None).await.unwrap_err();
    assert!(matches!(&error, mint_studio_plugin_host::rpc::CallError::Plugin(e) if e.code == mint_studio_plugin_host::rpc::ErrorCode::Unauthenticated), "{error}");
}

#[tokio::test]
async fn artwork_on_the_sign_in_server_is_fetched_with_the_access_token() {
    let mock = start_mock().await;
    let (registry, _keychain, _scratch) = installed(&mock).await;
    let mut events = registry.subscribe();
    registry.enable(ID).await.unwrap();
    wait_for_state(&mut events, ID, |s, _| s == PluginState::Ready).await;
    // The mock's API answers JSON, not an image: a signed-in fetch gets as far as the image check, an anonymous one does not.
    let artwork = |n: u32| -> mint_studio_plugin_host::source::Track {
        serde_json::from_value(json!({ "id": format!("t{n}"), "title": "Tone", "artist": "Fictional Artist", "artwork": format!("{}/api/v1/me?n={n}", mock.url) })).unwrap()
    };
    let code = |error: mint_studio_plugin_host::rpc::CallError| match error {
        mint_studio_plugin_host::rpc::CallError::Plugin(e) => (e.code, e.message),
        other => panic!("{other}"),
    };

    let (anonymous, _) = code(registry.artwork(ID, &artwork(1)).await.unwrap_err());
    assert_eq!(anonymous, mint_studio_plugin_host::rpc::ErrorCode::Unauthenticated, "signed out, the fetch is anonymous");
    registry.sign_in(ID, LoginOptions::default(), |url| {
        tokio::spawn(browser(url));
    }).await.unwrap();
    let (signed_in, message) = code(registry.artwork(ID, &artwork(2)).await.unwrap_err());
    assert_eq!(signed_in, mint_studio_plugin_host::rpc::ErrorCode::Unavailable);
    assert!(message.contains("not a JPEG"), "the server accepted the access token: {message}");
}
