use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mint_studio_plugin_host::keychain::MemoryKeychain;
use mint_studio_plugin_host::rpc::{CallError, ErrorCode};
use mint_studio_plugin_host::{PluginState, Registry};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::common::{config, plugin_dir, scratch_dir, source_manifest, wait_for_state};

const ID: &str = "org.test.audio";
const LENGTH: usize = 200_000;

fn content(length: usize, seed: usize) -> Vec<u8> {
    (0..length).map(|i| ((i * 31 + seed) % 251) as u8).collect()
}

#[derive(Debug, Clone)]
struct Seen {
    path: String,
    range: Option<String>,
    if_range: Option<String>,
    authorization: bool,
    status: u16,
}

/// Serves generated audio with `Range` support and a few ways to fail, and records every request.
#[derive(Clone)]
struct AudioServer {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    /// While set, `/always-drop` closes every response after 30 000 body bytes.
    dropping: Arc<AtomicBool>,
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| line.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()))
}

/// The status, headers and body for `range` of `body`, as a server with `Range` support answers.
fn ranged(body: &[u8], range: Option<&str>, etag: Option<&str>) -> (u16, String, Vec<u8>) {
    let tag = etag.map(|e| format!("ETag: {e}\r\n")).unwrap_or_default();
    let Some(spec) = range.and_then(|r| r.strip_prefix("bytes=")) else {
        return (200, format!("{tag}Accept-Ranges: bytes\r\n"), body.to_vec());
    };
    let start: usize = spec.trim_end_matches('-').parse().unwrap();
    if start >= body.len() {
        return (416, format!("Content-Range: bytes */{}\r\n", body.len()), Vec::new());
    }
    (206, format!("{tag}Content-Range: bytes {start}-{}/{}\r\n", body.len() - 1, body.len()), body[start..].to_vec())
}

impl AudioServer {
    async fn start() -> AudioServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = AudioServer { port: listener.local_addr().unwrap().port(), seen: Arc::default(), dropping: Arc::new(AtomicBool::new(true)) };
        let counts: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
        let state = server.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let (state, counts) = (state.clone(), counts.clone());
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
                    let target = head.lines().next().unwrap().split(' ').nth(1).unwrap().to_owned();
                    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
                    let range = header(&head, "range");
                    let n = {
                        let mut counts = counts.lock().unwrap();
                        let n = counts.entry(path.to_owned()).or_default();
                        *n += 1;
                        *n
                    };
                    let full = content(LENGTH, 0);
                    // Body bytes to send before closing the connection mid-response.
                    let mut cut = None;
                    let (status, extra, body) = match path {
                        "/full" => ranged(&full, range, Some("\"v1\"")),
                        "/drop" => {
                            cut = (n == 1).then_some(50_000);
                            ranged(&full, range, Some("\"v1\""))
                        }
                        "/always-drop" => {
                            cut = state.dropping.load(Ordering::SeqCst).then_some(30_000);
                            ranged(&full, range, Some("\"v1\""))
                        }
                        // Announces 200 000 bytes, sends 150 000, and is 100 000 different bytes from then on.
                        "/shrink" if n == 1 => {
                            cut = Some(150_000);
                            ranged(&full, range, None)
                        }
                        "/shrink" => ranged(&content(100_000, 7), range, None),
                        "/no-range" => (200, String::new(), full),
                        "/forbidden" => (403, String::new(), Vec::new()),
                        "/to-other" => (302, format!("Location: http://127.0.0.1:{}/full\r\n", query.trim_start_matches("port=")), Vec::new()),
                        _ => (404, String::new(), Vec::new()),
                    };
                    state.seen.lock().unwrap().push(Seen {
                        path: path.to_owned(),
                        range: range.map(str::to_owned),
                        if_range: header(&head, "if-range").map(str::to_owned),
                        authorization: header(&head, "authorization").is_some(),
                        status,
                    });
                    let response = format!("HTTP/1.1 {status} X\r\n{extra}Content-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.write_all(&body[..cut.unwrap_or(body.len()).min(body.len())]).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        server
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn seen(&self, path: &str) -> Vec<Seen> {
        self.seen.lock().unwrap().iter().filter(|s| s.path == path).cloned().collect()
    }
}

struct Fixture {
    registry: Registry,
    server: AudioServer,
    scratch: tempfile::TempDir,
}

async fn running(max_audio_bytes: Option<u64>) -> Fixture {
    let scratch = scratch_dir();
    let server = AudioServer::start().await;
    let mut config = config(scratch.path(), Arc::new(MemoryKeychain::default()));
    if let Some(max) = max_audio_bytes {
        config.max_audio_bytes = max;
    }
    let registry = Registry::new(config).unwrap();
    let manifest = source_manifest(ID, json!({ "permissions": { "network": [format!("127.0.0.1:{}", server.port), "example.com"] } }));
    let dir = plugin_dir(scratch.path(), "audio-plugin", manifest);
    let mut events = registry.subscribe();
    registry.install(&dir, Default::default()).unwrap();
    registry.enable(ID).await.unwrap();
    wait_for_state(&mut events, ID, |s, _| s == PluginState::Ready).await;
    Fixture { registry, server, scratch }
}

/// A track id the test plugin answers with these `track.resolve` results in turn.
fn track(results: Value) -> String {
    json!({ "results": results }).to_string()
}

fn url_result(url: String) -> Value {
    json!({ "kind": "url", "url": url, "format": "wav" })
}

fn code(error: CallError) -> (ErrorCode, String) {
    match error {
        CallError::Plugin(e) => (e.code, e.message),
        other => panic!("expected an error result, got {other}"),
    }
}

fn cache_files(f: &Fixture) -> Vec<String> {
    let dir = f.scratch.path().join("audio").join(ID);
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

#[tokio::test]
async fn a_url_result_is_downloaded_with_range_into_a_reused_cache_file() {
    let f = running(None).await;
    let id = track(json!([url_result(f.server.url("/full"))]));
    let file = f.registry.resolve_audio(ID, &id, None).await.unwrap();
    assert!(file.cached && file.path.to_string_lossy().ends_with(".audio.wav"), "{file:?}");
    assert_eq!(std::fs::read(&file.path).unwrap(), content(LENGTH, 0));
    let seen = f.server.seen("/full");
    assert_eq!((seen[0].range.as_deref(), seen[0].status, seen[0].authorization), (Some("bytes=0-"), 206, false));

    let again = f.registry.resolve_audio(ID, &id, None).await.unwrap();
    assert_eq!(again.path, file.path);
    assert_eq!(f.server.seen("/full").len(), 1, "a finished download is not fetched again");
}

#[tokio::test]
async fn an_interrupted_download_resumes_from_where_it_stopped() {
    let f = running(None).await;
    let file = f.registry.resolve_audio(ID, &track(json!([url_result(f.server.url("/drop"))])), None).await.unwrap();
    assert_eq!(std::fs::read(&file.path).unwrap(), content(LENGTH, 0));
    let seen = f.server.seen("/drop");
    let ranges: Vec<_> = seen.iter().map(|s| (s.range.as_deref(), s.if_range.as_deref(), s.status)).collect();
    assert_eq!(ranges, [(Some("bytes=0-"), None, 206), (Some("bytes=50000-"), Some("\"v1\""), 206)]);
}

#[tokio::test]
async fn a_partial_download_is_kept_and_resumed_by_the_next_request() {
    let f = running(None).await;
    let id = track(json!([url_result(f.server.url("/always-drop"))]));
    let (code_, message) = code(f.registry.resolve_audio(ID, &id, None).await.unwrap_err());
    assert_eq!(code_, ErrorCode::Unavailable, "{message}");
    assert!(message.contains("interrupted"), "{message}");
    let tries = f.server.seen("/always-drop").len();

    f.server.dropping.store(false, Ordering::SeqCst);
    let file = f.registry.resolve_audio(ID, &id, None).await.unwrap();
    assert_eq!(std::fs::read(&file.path).unwrap(), content(LENGTH, 0));
    let resumed = &f.server.seen("/always-drop")[tries];
    assert_eq!(resumed.range.as_deref(), Some(&*format!("bytes={}-", tries * 30_000)));
    assert_eq!(resumed.status, 206);
}

#[tokio::test]
async fn a_416_after_the_audio_changed_starts_over() {
    let f = running(None).await;
    let file = f.registry.resolve_audio(ID, &track(json!([url_result(f.server.url("/shrink"))])), None).await.unwrap();
    assert_eq!(std::fs::read(&file.path).unwrap(), content(100_000, 7));
    let seen: Vec<_> = f.server.seen("/shrink").iter().map(|s| (s.range.clone().unwrap(), s.status)).collect();
    assert_eq!(seen, [("bytes=0-".to_owned(), 206), ("bytes=150000-".to_owned(), 416), ("bytes=0-".to_owned(), 206)]);
}

#[tokio::test]
async fn a_server_without_range_support_still_works() {
    let f = running(None).await;
    let file = f.registry.resolve_audio(ID, &track(json!([url_result(f.server.url("/no-range"))])), None).await.unwrap();
    assert_eq!(std::fs::read(&file.path).unwrap(), content(LENGTH, 0));
}

#[tokio::test]
async fn audio_over_the_size_limit_is_refused_and_not_kept() {
    let f = running(Some(10_000)).await;
    let (code_, message) = code(f.registry.resolve_audio(ID, &track(json!([url_result(f.server.url("/full"))])), None).await.unwrap_err());
    assert_eq!(code_, ErrorCode::Unavailable);
    assert!(message.contains("10000 byte limit"), "{message}");
    assert!(cache_files(&f).iter().all(|name| !name.ends_with(".part")), "{:?}", cache_files(&f));

    let declared = json!([{ "kind": "url", "url": f.server.url("/no-range"), "sizeBytes": 20_000 }]);
    assert!(f.registry.resolve_audio(ID, &track(declared), None).await.is_err());
    assert!(f.server.seen("/no-range").is_empty(), "a declared size over the limit is refused before any request");
}

#[tokio::test]
async fn audio_urls_follow_the_https_and_network_rules() {
    let f = running(None).await;
    let other = AudioServer::start().await;
    for url in ["http://example.com/a.wav".to_owned(), other.url("/full"), f.server.url(&format!("/to-other?port={}", other.port))] {
        let (code_, message) = code(f.registry.resolve_audio(ID, &track(json!([url_result(url.clone())])), None).await.unwrap_err());
        assert_eq!(code_, ErrorCode::PermissionDenied, "{url}: {message}");
    }
    assert!(other.seen.lock().unwrap().is_empty(), "an undeclared host never sees a request");
}

#[tokio::test]
async fn an_expired_link_is_resolved_again() {
    let f = running(None).await;
    let results = json!([
        { "kind": "url", "url": f.server.url("/forbidden"), "expiresAt": "2000-01-01T00:00:00Z" },
        { "kind": "url", "url": f.server.url("/full"), "expiresAt": "2999-01-01T00:00:00Z", "format": "wav" },
    ]);
    let file = f.registry.resolve_audio(ID, &track(results), None).await.unwrap();
    assert_eq!(std::fs::read(&file.path).unwrap(), content(LENGTH, 0));
    assert!(f.server.seen("/forbidden").is_empty(), "an expired link is not tried");
}

#[tokio::test]
async fn host_bearer_without_sign_in_is_unauthenticated() {
    let f = running(None).await;
    let result = json!([{ "kind": "url", "url": f.server.url("/full"), "auth": "host-bearer" }]);
    assert_eq!(code(f.registry.resolve_audio(ID, &track(result), None).await.unwrap_err()).0, ErrorCode::Unauthenticated);
    assert!(f.server.seen("/full").is_empty());
}

#[tokio::test]
async fn a_file_result_is_returned_as_is_and_never_cached() {
    let f = running(None).await;
    let (code_, _) = code(f.registry.resolve_audio(ID, f.scratch.path().join("audio-plugin").join("plugin.mjs").to_str().unwrap(), None).await.unwrap_err());
    assert_eq!(code_, ErrorCode::PermissionDenied, "a file outside the granted folders is refused");
    assert!(cache_files(&f).is_empty());
}
