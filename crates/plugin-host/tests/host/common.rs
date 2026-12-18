use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use mint_studio_plugin_host::audio::DEFAULT_MAX_AUDIO_BYTES;
use mint_studio_plugin_host::keychain::MemoryKeychain;
use mint_studio_plugin_host::runtime::NodeRuntime;
use mint_studio_plugin_host::state::STATE_FILE_NAME;
use mint_studio_plugin_host::{Event, HostConfig, PluginState, Registry, Supervision};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

pub fn scratch_dir() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("plugin-host-").tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("scratch dir")
}

pub fn fast_supervision() -> Supervision {
    Supervision {
        init_timeout: Duration::from_secs(10),
        request_timeout: Duration::from_secs(2),
        shutdown_grace: Duration::from_secs(2),
        backoff_initial: Duration::from_millis(50),
        backoff_max: Duration::from_millis(200),
        max_failures: 3,
        stable_after: Duration::from_secs(60),
    }
}

pub fn config(data_root: &Path, keychain: Arc<MemoryKeychain>) -> HostConfig {
    HostConfig {
        data_root: data_root.to_owned(),
        state_file: data_root.join(STATE_FILE_NAME),
        audio_cache: data_root.join("audio"),
        max_audio_bytes: DEFAULT_MAX_AUDIO_BYTES,
        node: NodeRuntime::from_path(),
        host_name: "Mint Studio".into(),
        host_version: "0.1.0".into(),
        keychain,
        supervision: fast_supervision(),
    }
}

pub fn registry(data_root: &Path) -> (Registry, Arc<MemoryKeychain>) {
    let keychain = Arc::new(MemoryKeychain::default());
    (Registry::new(config(data_root, keychain.clone())).expect("registry"), keychain)
}

/// Writes `manifest` and the misbehaving test plugin into a new folder under `root`.
pub fn plugin_dir(root: &Path, name: &str, manifest: serde_json::Value) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test-plugin/plugin.mjs"), dir.join("plugin.mjs")).unwrap();
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    dir
}

pub fn source_manifest(id: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut manifest = serde_json::json!({
        "id": id,
        "version": "1.0.0",
        "name": "Test source",
        "apiVersion": "1",
        "entry": { "transport": "stdio", "command": ["node", "plugin.mjs"] },
        "extensionPoints": ["source"],
        "source": { "capabilities": ["browse", "search", "resolve"], "auth": { "kind": "none" } },
    });
    for (key, value) in extra.as_object().unwrap() {
        manifest[key] = value.clone();
    }
    manifest
}

/// A folder source with every revision 1 capability, running the test plugin at its own `revision` in `mode`.
pub fn indexed_manifest(id: &str, revision: u32, mode: &str, capabilities: &[&str]) -> serde_json::Value {
    source_manifest(
        id,
        serde_json::json!({
            "settings": [
                { "key": "revision", "type": "number", "label": "Revision", "default": revision },
                { "key": "mode", "type": "string", "label": "Mode", "default": mode },
            ],
            "source": { "capabilities": capabilities, "auth": { "kind": "folder", "multiple": true } },
            "permissions": { "folders": ["user-selected"] },
        }),
    )
}

pub const ALL_CAPABILITIES: [&str; 6] = ["browse", "search", "metadata", "resolve", "index", "locate"];

/// Installs and enables a plugin from `manifest`, granting `folders`, and waits until it serves requests.
pub async fn start(registry: &Registry, root: &Path, manifest: serde_json::Value, folders: &[&Path]) {
    let id = manifest["id"].as_str().unwrap().to_owned();
    let dir = plugin_dir(root, &id, manifest);
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    for folder in folders {
        registry.grant_folder(&id, folder).await.unwrap();
    }
    registry.enable(&id).await.unwrap();
    wait_for_state(&mut events, &id, |s, _| s == PluginState::Ready).await;
}

/// The title of the first track a test-plugin search answers with; the test plugin reports through it.
pub async fn ask(registry: &Registry, id: &str, query: &str) -> Result<String, mint_studio_plugin_host::rpc::CallError> {
    let result = registry.call(id, "library.search", serde_json::json!({ "query": query, "limit": 20 })).await?;
    Ok(result["tracks"][0]["title"].as_str().unwrap_or_default().to_owned())
}

/// Waits until `wanted` matches a state event of plugin `id`, returning its message.
pub async fn wait_for_state(events: &mut broadcast::Receiver<Event>, id: &str, wanted: impl Fn(PluginState, Option<&str>) -> bool) -> (PluginState, Option<String>) {
    let waiting = async {
        loop {
            match events.recv().await {
                Ok(Event::State(status)) if status.id == id && wanted(status.state, status.message.as_deref()) => return (status.state, status.message),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => panic!("event channel closed"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), waiting).await.expect("timed out waiting for the plugin state")
}


/// What the test server's `/cover.webp` answers: the header of a WebP image (its size field is not checked).
pub const COVER_WEBP: &str = "RIFF\0\0\0\0WEBPVP8 generated";

/// A loopback HTTP server with a few canned routes; records what it was asked.
pub struct TestServer {
    pub port: u16,
    pub requests: Arc<AtomicUsize>,
}

impl TestServer {
    pub async fn start() -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(AtomicUsize::new(0));
        let log = requests.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let log = log.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 2048];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&buf).into_owned();
                    let path = head.lines().next().unwrap().split(' ').nth(1).unwrap().to_owned();
                    log.fetch_add(1, Ordering::SeqCst);
                    let (status, extra, body) = match path.split_once('?').map_or((path.as_str(), ""), |(p, q)| (p, q)) {
                        ("/ok", _) => ("200 OK", String::new(), "hello".to_owned()),
                        ("/cover.webp", _) => ("200 OK", String::new(), COVER_WEBP.to_owned()),
                        ("/cookie", _) => ("200 OK", "Set-Cookie: session=secret\r\n".to_owned(), "hello".to_owned()),
                        ("/big", _) => ("200 OK", String::new(), "x".repeat(2000)),
                        ("/slow", _) => {
                            tokio::time::sleep(Duration::from_secs(5)).await;
                            ("200 OK", String::new(), "late".to_owned())
                        }
                        ("/to-evil", _) => ("302 Found", "Location: https://evil.example.org/ok\r\n".to_owned(), String::new()),
                        ("/loop", _) => ("302 Found", "Location: /loop\r\n".to_owned(), String::new()),
                        ("/to-port", target) => ("302 Found", format!("Location: http://127.0.0.1:{}/ok\r\n", target.trim_start_matches("port=")), String::new()),
                        _ => ("404 Not Found", String::new(), "nope".to_owned()),
                    };
                    let response = format!("HTTP/1.1 {status}\r\n{extra}Content-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        TestServer { port, requests }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}
