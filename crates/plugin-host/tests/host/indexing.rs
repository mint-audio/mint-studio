//! The revision 1 `index`, embedded artwork and `locate` features against the test plugin's generated library.

use std::path::Path;
use std::time::Duration;

use mint_studio_plugin_host::rpc::{CallError, ErrorCode};
use mint_studio_plugin_host::source::{ArtworkMime, LibraryChange, ScanPage, Track};
use mint_studio_plugin_host::{Event, PluginState, Registry};
use tokio::sync::broadcast;

use crate::common::{ask, indexed_manifest, registry, scratch_dir, start, wait_for_state, TestServer, ALL_CAPABILITIES, COVER_WEBP};

const ID: &str = "org.test.index";

fn code(error: &CallError) -> Option<ErrorCode> {
    match error {
        CallError::Plugin(rpc) => Some(rpc.code),
        _ => None,
    }
}

async fn indexed(registry: &Registry, root: &Path, mode: &str, folders: &[&Path]) {
    start(registry, root, indexed_manifest(ID, 1, mode, &ALL_CAPABILITIES), folders).await;
}

/// Every page of one scan.
async fn scan_all(registry: &Registry, since: Option<&str>, limit: u32) -> Vec<ScanPage> {
    let mut scan = registry.scan(ID, since, limit).unwrap();
    let mut pages = Vec::new();
    while let Some(page) = scan.next_page().await.unwrap() {
        pages.push(page);
    }
    pages
}

fn ids(pages: &[ScanPage]) -> Vec<String> {
    pages.iter().flat_map(|p| p.tracks.iter().map(|t| t.id.clone())).collect()
}

/// The next library change of the test plugin.
async fn next_change(events: &mut broadcast::Receiver<Event>) -> (Option<String>, LibraryChange) {
    let waiting = async {
        loop {
            match events.recv().await {
                Ok(Event::LibraryChanged { plugin_id, node, change }) if plugin_id == ID => return (node, change),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => panic!("event channel closed"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), waiting).await.expect("no library change arrived")
}

/// 0.1 s of a 440 Hz sine as 16-bit mono WAV.
fn sine_wav(path: &Path) {
    let rate = 44_100u32;
    let samples: Vec<i16> = (0..rate / 10).map(|n| ((n as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 12_000.0) as i16).collect();
    let data_len = (samples.len() * 2) as u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[tokio::test]
async fn a_full_scan_pages_through_every_track_and_an_incremental_one_brings_only_changes() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    indexed(&registry, scratch.path(), "normal", &[]).await;

    let full = scan_all(&registry, None, 2).await;
    assert_eq!(full.len(), 3);
    assert_eq!(ids(&full), ["t1", "t2", "t3", "t4", "t5"]);
    assert!(full.iter().flat_map(|p| &p.tracks).all(|t| t.content_change_token.is_some()));
    assert_eq!(full.iter().map(|p| p.watermark.as_deref()).collect::<Vec<_>>(), [None, None, Some("w-5")], "only the last page carries the watermark");
    let cursors: Vec<Option<&str>> = full.iter().map(|p| p.next.as_deref()).collect();
    assert!(cursors[0].is_some_and(|c| c.ends_with(":2:5:0")) && cursors[1].is_some_and(|c| c.ends_with(":4:5:0")), "{cursors:?}");
    assert_eq!(cursors[2], None, "the last page carries no cursor");
    assert!(full.iter().all(|p| !p.reset && !p.restarted && p.removed.is_empty()));

    ask(&registry, ID, "change:t2,t9").await.unwrap();
    ask(&registry, ID, "remove:t3").await.unwrap();
    let incremental = scan_all(&registry, Some("w-5"), 500).await;
    assert_eq!(incremental.len(), 1);
    let page = &incremental[0];
    assert_eq!(ids(&incremental), ["t2", "t9"]);
    assert_eq!(page.tracks[0].content_change_token.as_deref(), Some("2-t2"), "the changed track has a new token");
    assert_eq!((page.removed.as_slice(), page.watermark.as_deref(), page.reset), (["t3".to_owned()].as_slice(), Some("w-8"), false));
    assert!(scan_all(&registry, Some("w-8"), 500).await[0].tracks.is_empty(), "nothing changed since the last watermark");
}

#[tokio::test]
async fn an_unknown_watermark_resets_and_a_refused_cursor_restarts_the_scan() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    indexed(&registry, scratch.path(), "normal", &[]).await;

    let reset = scan_all(&registry, Some("w-unknown"), 3).await;
    assert_eq!(reset.iter().map(|p| p.reset).collect::<Vec<_>>(), [true, false]);
    assert_eq!(ids(&reset).len(), 5, "a reset is a full scan");

    let mut scan = registry.scan(ID, None, 2).unwrap();
    let first = scan.next_page().await.unwrap().unwrap();
    assert_eq!(ids(&[first]), ["t1", "t2"]);
    ask(&registry, ID, "expire-cursors").await.unwrap();
    let again = scan.next_page().await.unwrap().unwrap();
    assert!(again.restarted, "the scan started over without the cursor");
    assert_eq!(ids(&[again]), ["t1", "t2"]);
    let mut rest = Vec::new();
    while let Some(page) = scan.next_page().await.unwrap() {
        assert!(!page.restarted);
        rest.push(page);
    }
    assert_eq!(ids(&rest), ["t3", "t4", "t5"]);
    assert_eq!(rest.last().unwrap().watermark.as_deref(), Some("w-5"));
    assert!(scan.next_page().await.unwrap().is_none(), "a finished scan stays finished");
}

#[tokio::test]
async fn a_reset_after_the_first_page_breaks_the_protocol() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    indexed(&registry, scratch.path(), "late-reset", &[]).await;
    let mut events = registry.subscribe();
    let mut scan = registry.scan(ID, None, 2).unwrap();
    scan.next_page().await.unwrap().unwrap();
    assert!(matches!(scan.next_page().await, Err(CallError::Protocol(_))));
    assert!(scan.next_page().await.unwrap().is_none(), "a failed scan is over");
    let (_, message) = wait_for_state(&mut events, ID, |s, _| s == PluginState::Failed).await;
    assert!(message.unwrap().contains("reset"));
}

#[tokio::test]
async fn one_scan_runs_at_a_time_and_rescans_asked_for_during_it_arrive_once_after() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    indexed(&registry, scratch.path(), "normal", &[]).await;
    let mut events = registry.subscribe();

    ask(&registry, ID, r#"notify:[{"node":"house"}]"#).await.unwrap();
    assert_eq!(next_change(&mut events).await, (Some("house".into()), LibraryChange::Rescan), "with no scan running a rescan is asked for at once");

    let scan = registry.scan(ID, None, 2).unwrap();
    let busy = registry.scan(ID, None, 2).err().unwrap();
    assert_eq!(code(&busy), Some(ErrorCode::Unavailable), "{busy}");
    ask(&registry, ID, r#"notify:[{},{"node":"house"},{}]"#).await.unwrap();
    ask(&registry, ID, r#"notify:[{"added":["t9"],"changed":["t2"],"removed":["t3"]}]"#).await.unwrap();
    let tracks = LibraryChange::Tracks { added: vec!["t9".into()], changed: vec!["t2".into()], removed: vec!["t3".into()] };
    assert_eq!(next_change(&mut events).await, (None, tracks), "id lists pass straight through; the rescans before them were held back");

    drop(scan);
    assert_eq!(next_change(&mut events).await, (None, LibraryChange::Rescan), "the held-back rescans arrive as one");
    registry.scan(ID, None, 2).unwrap();
    ask(&registry, ID, r#"notify:[{"node":"techno"}]"#).await.unwrap();
    assert_eq!(next_change(&mut events).await, (Some("techno".into()), LibraryChange::Rescan));
}

#[tokio::test]
async fn a_plugin_without_index_has_its_id_lists_ignored() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    start(&registry, scratch.path(), indexed_manifest(ID, 1, "normal", &["browse", "search", "metadata"]), &[]).await;
    let mut events = registry.subscribe();
    ask(&registry, ID, r#"notify:[{"node":"n","added":["t1"]}]"#).await.unwrap();
    assert_eq!(next_change(&mut events).await, (Some("n".into()), LibraryChange::Browse));
    assert_eq!(code(&registry.scan(ID, None, 10).err().unwrap()), Some(ErrorCode::Unsupported));
    assert_eq!(registry.status(ID).unwrap().state, PluginState::Ready);
}

#[tokio::test]
async fn embedded_artwork_is_fetched_once_per_content_change_token() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    indexed(&registry, scratch.path(), "normal", &[]).await;

    let t1 = registry.track(ID, "t1").await.unwrap();
    let art = registry.artwork(ID, &t1).await.unwrap();
    assert_eq!(art.mime, ArtworkMime::Png);
    assert!(art.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(registry.artwork(ID, &t1).await.unwrap(), art);
    assert_eq!(ask(&registry, ID, "calls:track.artwork").await.unwrap(), "1", "the second request came from the cache");

    let edited = Track { content_change_token: Some("2-t1".into()), ..t1 };
    registry.artwork(ID, &edited).await.unwrap();
    assert_eq!(ask(&registry, ID, "calls:track.artwork").await.unwrap(), "2", "a changed track is asked again");

    let t2 = registry.track(ID, "t2").await.unwrap();
    assert_eq!(code(&registry.artwork(ID, &t2).await.unwrap_err()), Some(ErrorCode::NotFound));
    assert_eq!(ask(&registry, ID, "calls:track.artwork").await.unwrap(), "2", "a track without artworkEmbedded is never asked for");
}

#[tokio::test]
async fn artwork_that_is_not_the_image_it_claims_breaks_the_protocol() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    indexed(&registry, scratch.path(), "bad-artwork", &[]).await;
    let mut events = registry.subscribe();
    let t1 = registry.track(ID, "t1").await.unwrap();
    assert!(matches!(registry.artwork(ID, &t1).await, Err(CallError::Protocol(_))));
    let (_, message) = wait_for_state(&mut events, ID, |s, _| s == PluginState::Failed).await;
    assert!(message.unwrap().contains("image/jpeg"));
}

#[tokio::test]
async fn a_scan_page_with_more_tracks_than_the_limit_breaks_the_protocol() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    indexed(&registry, scratch.path(), "overfull-scan", &[]).await;
    let mut events = registry.subscribe();
    let mut scan = registry.scan(ID, None, 2).unwrap();
    assert!(matches!(scan.next_page().await, Err(CallError::Protocol(_))));
    let (_, message) = wait_for_state(&mut events, ID, |s, _| s == PluginState::Failed).await;
    assert!(message.unwrap().contains("3 tracks for a limit of 2"));
}

const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 1, 2, 3, 4];

fn file_uri(path: &Path) -> String {
    url::Url::from_file_path(path).unwrap().to_string()
}

fn with_artwork(uri: &str) -> Track {
    serde_json::from_value(serde_json::json!({ "id": "x", "title": "Tone", "artist": "Generator", "artwork": uri })).unwrap()
}

#[tokio::test]
async fn file_artwork_must_lie_in_a_granted_folder_and_the_host_reads_it() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let (music, elsewhere) = (scratch.path().join("music"), scratch.path().join("elsewhere"));
    for dir in [&music, &elsewhere] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("cover.png"), PNG).unwrap();
    }
    indexed(&registry, scratch.path(), "normal", &[&music]).await;
    let (inside, outside, gone) = (file_uri(&music.join("cover.png")), file_uri(&elsewhere.join("cover.png")), file_uri(&music.join("gone.png")));
    ask(&registry, ID, &format!("cover:t2|{inside}")).await.unwrap();
    ask(&registry, ID, &format!("cover:t3|{outside}")).await.unwrap();
    ask(&registry, ID, &format!("cover:t4|{gone}")).await.unwrap();

    let artwork = |tracks: &[Track], id: &str| tracks.iter().find(|t| t.id == id).unwrap().artwork.clone();
    let scanned: Vec<Track> = scan_all(&registry, None, 500).await.into_iter().flat_map(|p| p.tracks).collect();
    assert_eq!(artwork(&scanned, "t2"), Some(inside.clone()));
    assert_eq!((artwork(&scanned, "t3"), artwork(&scanned, "t4")), (None, None), "covers outside the granted folders, or gone, are dropped");
    assert_eq!(registry.track(ID, "t2").await.unwrap().artwork, Some(inside.clone()));
    assert_eq!(registry.track(ID, "t3").await.unwrap().artwork, None, "track.get is checked too");
    let searched = registry.call(ID, "library.search", serde_json::json!({ "query": "rich", "limit": 5 })).await.unwrap();
    assert_eq!(searched["tracks"][0]["artwork"].as_str(), Some(inside.as_str()), "library.search is checked and keeps a cover inside");

    let t2 = registry.track(ID, "t2").await.unwrap();
    let art = registry.artwork(ID, &t2).await.unwrap();
    assert_eq!((art.mime, &art.bytes[..]), (ArtworkMime::Png, &PNG[..]));
    std::fs::remove_file(music.join("cover.png")).unwrap();
    assert_eq!(registry.artwork(ID, &t2).await.unwrap(), art, "a fetched cover is cached by its URI");

    assert_eq!(code(&registry.artwork(ID, &with_artwork(&outside)).await.unwrap_err()), Some(ErrorCode::PermissionDenied));
    assert_eq!(code(&registry.artwork(ID, &with_artwork(&gone)).await.unwrap_err()), Some(ErrorCode::NotFound));
    assert_eq!(registry.status(ID).unwrap().state, PluginState::Ready, "a cover outside the roots is the plugin's mistake, not a broken session");
}

#[tokio::test]
async fn url_artwork_is_fetched_by_the_host_within_the_plugins_network_permissions() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let (server, other) = (TestServer::start().await, TestServer::start().await);
    let mut manifest = indexed_manifest(ID, 1, "normal", &ALL_CAPABILITIES);
    manifest["permissions"]["network"] = serde_json::json!([format!("127.0.0.1:{}", server.port)]);
    start(&registry, scratch.path(), manifest, &[]).await;

    let cover = with_artwork(&server.url("/cover.webp"));
    let art = registry.artwork(ID, &cover).await.unwrap();
    assert_eq!((art.mime, &art.bytes[..]), (ArtworkMime::Webp, COVER_WEBP.as_bytes()));
    registry.artwork(ID, &cover).await.unwrap();
    assert_eq!(server.requests.load(std::sync::atomic::Ordering::SeqCst), 1, "the second request came from the cache");

    let not_image = registry.artwork(ID, &with_artwork(&server.url("/ok"))).await.unwrap_err();
    assert!(matches!(&not_image, CallError::Plugin(e) if e.code == ErrorCode::Unavailable && e.message.contains("not a JPEG")), "{not_image}");
    assert_eq!(code(&registry.artwork(ID, &with_artwork(&server.url("/missing.png"))).await.unwrap_err()), Some(ErrorCode::NotFound));
    assert_eq!(code(&registry.artwork(ID, &with_artwork(&other.url("/cover.webp"))).await.unwrap_err()), Some(ErrorCode::PermissionDenied));
    assert_eq!(other.requests.load(std::sync::atomic::Ordering::SeqCst), 0, "a host outside the network permissions is never asked");
    let none: Track = serde_json::from_value(serde_json::json!({ "id": "y", "title": "Tone", "artist": "Generator" })).unwrap();
    assert_eq!(code(&registry.artwork(ID, &none).await.unwrap_err()), Some(ErrorCode::NotFound));
}

#[tokio::test]
async fn locate_finds_files_in_granted_roots_and_the_host_refuses_paths_outside_them() {
    let scratch = scratch_dir();
    let (registry, _) = registry(scratch.path());
    let (music, elsewhere) = (scratch.path().join("music"), scratch.path().join("elsewhere"));
    sine_wav(&music.join("House/Night Drive.wav"));
    sine_wav(&elsewhere.join("Pulse.wav"));
    std::fs::write(music.join("notes.txt"), "not audio").unwrap();
    indexed(&registry, scratch.path(), "normal", &[&music]).await;
    let music = music.canonicalize().unwrap();

    assert_eq!(registry.locate(ID, &music.join("House/Night Drive.wav")).await.unwrap(), "House/Night Drive.wav");
    for inside in [music.join("notes.txt"), music.join("House/Missing.wav")] {
        assert_eq!(code(&registry.locate(ID, &inside).await.unwrap_err()), Some(ErrorCode::NotFound), "{}", inside.display());
    }
    assert_eq!(ask(&registry, ID, "calls:track.locate").await.unwrap(), "3");

    let outside = vec![elsewhere.join("Pulse.wav"), music.join("../elsewhere/Pulse.wav"), music.join("House/Gone/../../../elsewhere/Pulse.wav"), "relative/Pulse.wav".into()];
    #[cfg(unix)]
    let outside = {
        std::os::unix::fs::symlink(&elsewhere, music.join("link")).unwrap();
        [outside, vec![music.join("link/Pulse.wav")]].concat()
    };
    for path in &outside {
        let error = registry.locate(ID, path).await.unwrap_err();
        assert_eq!(code(&error), Some(ErrorCode::PermissionDenied), "{}: {error}", path.display());
    }
    assert_eq!(ask(&registry, ID, "calls:track.locate").await.unwrap(), "3", "the host refused those without asking the plugin");
}
