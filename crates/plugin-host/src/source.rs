//! Typed SourcePlugin results for the host's library: tracks, `library.scan` pages, embedded artwork and
//! `library.changed` notifications, with the checks that keep a plugin inside its negotiated `apiRevision`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The revision of plugin API v1 this host speaks (docs/plugin-api.md, Revisions).
pub const API_REVISION: u32 = 1;

/// Track fields that revision 1 added; a plugin at revision 0 may not send them.
const REVISION_ONE_TRACK_FIELDS: [&str; 13] =
    ["genre", "year", "label", "comment", "remixer", "trackNumber", "dateAdded", "fileSize", "format", "bitrate", "sampleRate", "artworkEmbedded", "contentChangeToken"];

/// Largest decoded embedded cover a plugin may answer `track.artwork` with.
pub const MAX_ARTWORK_BYTES: usize = 4 * 1024 * 1024;

/// A source track. Only `id`, `title` and `artist` are always present; the revision 1 fields come only from a
/// plugin at revision 1. A track from `library.scan` always has `content_change_token`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_sec: Option<f64>,
    /// An `https` (or loopback `http`) URL or a `file:///` URI in a granted folder; never with `artwork_embedded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remixer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_added: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// kbit/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
    /// Hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// The cover is inside the audio file; fetch it with `Registry::artwork`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub artwork_embedded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_change_token: Option<String>,
}

/// One page of a `library.scan`, as `Scan::next_page` hands it on.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanPage {
    /// Each with `content_change_token`.
    pub tracks: Vec<Track>,
    /// Ids gone since the scan's `since` watermark (incremental scans).
    pub removed: Vec<String>,
    /// The plugin could not answer `since` and is giving a full scan: indexed tracks this scan does not return are gone.
    pub reset: bool,
    /// The plugin refused a cursor and the host started the scan again: drop what earlier pages of this scan delivered.
    pub restarted: bool,
    /// The plugin's opaque cursor for the page after this one, present on every page but the last. `Scan` passes
    /// it back itself; callers may keep it to show or log where the scan stands.
    pub next: Option<String>,
    /// Present on the last page only: store it as the source's watermark once this page is committed.
    /// Exactly one of `next` and `watermark` is present (the host checks results against the schema).
    pub watermark: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct RawScanPage {
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub removed: Vec<String>,
    #[serde(default)]
    pub reset: bool,
    pub next: Option<String>,
    pub watermark: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArtworkMime {
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/webp")]
    Webp,
}

impl ArtworkMime {
    pub fn as_str(self) -> &'static str {
        match self {
            ArtworkMime::Jpeg => "image/jpeg",
            ArtworkMime::Png => "image/png",
            ArtworkMime::Webp => "image/webp",
        }
    }

    fn matches(self, bytes: &[u8]) -> bool {
        match self {
            ArtworkMime::Jpeg => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
            ArtworkMime::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            ArtworkMime::Webp => bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
        }
    }

    /// The type of an image by its leading bytes.
    fn sniff(bytes: &[u8]) -> Option<ArtworkMime> {
        [ArtworkMime::Jpeg, ArtworkMime::Png, ArtworkMime::Webp].into_iter().find(|mime| mime.matches(bytes))
    }
}

/// An embedded cover image, as the tags hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artwork {
    pub mime: ArtworkMime,
    pub bytes: Arc<[u8]>,
}

#[derive(Deserialize)]
struct RawArtwork {
    mime: ArtworkMime,
    data: String,
}

/// Decodes a `track.artwork` result; an image that is not valid base64, too large or not what `mime` says is malformed.
pub(crate) fn decode_artwork(result: &Value) -> Result<Artwork, String> {
    let raw = RawArtwork::deserialize(result).map_err(|e| format!("track.artwork result: {e}"))?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(raw.data.as_bytes()).map_err(|e| format!("track.artwork data is not base64: {e}"))?;
    if bytes.len() > MAX_ARTWORK_BYTES {
        return Err(format!("track.artwork answered {} bytes; the limit is {MAX_ARTWORK_BYTES}", bytes.len()));
    }
    if !raw.mime.matches(&bytes) {
        return Err(format!("track.artwork data is not a {} image", raw.mime.as_str()));
    }
    Ok(Artwork { mime: raw.mime, bytes: bytes.into() })
}

/// Reads a cover the host fetched from an `artwork` URI: a JPEG, PNG or WebP image of at most 4 MiB.
pub(crate) fn fetched_artwork(bytes: Vec<u8>) -> Result<Artwork, String> {
    if bytes.len() > MAX_ARTWORK_BYTES {
        return Err(format!("the artwork is {} bytes; the limit is {MAX_ARTWORK_BYTES}", bytes.len()));
    }
    let mime = ArtworkMime::sniff(&bytes).ok_or("the artwork is not a JPEG, PNG or WebP image")?;
    Ok(Artwork { mime, bytes: bytes.into() })
}

/// The Track objects in a result of `method`, to be checked by the host before anyone else sees them.
pub(crate) fn tracks_mut<'a>(method: &str, result: &'a mut Value) -> Vec<&'a mut Value> {
    let list = |key: &str, result: &'a mut Value| -> Vec<&'a mut Value> { result.get_mut(key).and_then(Value::as_array_mut).map(|t| t.iter_mut().collect()).unwrap_or_default() };
    match method {
        "track.get" => vec![result],
        "library.search" | "library.scan" => list("tracks", result),
        "library.list" => list("nodes", result).into_iter().filter_map(|node| node.get_mut("track")).collect(),
        _ => Vec::new(),
    }
}

/// What a `library.changed` notification asks of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryChange {
    /// A plugin without `index`: refresh the browse node (the root when the event's `node` is absent).
    Browse,
    /// An `index` plugin changed without naming tracks: run `library.scan {since}`. While a scan of the plugin runs,
    /// these are held back and arrive as one event when it ends.
    Rescan,
    /// An `index` plugin named the tracks: `track.get` the added and changed ones, drop the removed ones, and leave
    /// the stored watermark where it is.
    Tracks { added: Vec<String>, changed: Vec<String>, removed: Vec<String> },
}

const ID_LISTS: [&str; 3] = ["added", "changed", "removed"];

/// Whether a `library.changed` payload carries id lists (revision 1).
pub(crate) fn has_id_lists(params: &Value) -> bool {
    ID_LISTS.iter().any(|key| params.get(key).is_some())
}

/// Reads a schema-checked `library.changed` payload for a plugin that does or does not offer `index`.
pub(crate) fn library_change(params: &Value, indexes: bool) -> LibraryChange {
    let ids = |key: &str| -> Vec<String> { params.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect() };
    match (indexes, has_id_lists(params)) {
        (false, _) => LibraryChange::Browse,
        (true, false) => LibraryChange::Rescan,
        (true, true) => LibraryChange::Tracks { added: ids("added"), changed: ids("changed"), removed: ids("removed") },
    }
}

/// Names the first revision 1 feature in a result of `method` from a plugin at `revision`, if it uses one it may not.
pub(crate) fn above_revision(revision: u32, method: &str, result: &Value) -> Option<String> {
    if revision >= 1 {
        return None;
    }
    let tracks: Vec<&Value> = match method {
        "track.get" => vec![result],
        "library.search" => result["tracks"].as_array().map(|t| t.iter().collect()).unwrap_or_default(),
        "library.list" => result["nodes"].as_array().into_iter().flatten().filter_map(|n| n.get("track")).collect(),
        _ => Vec::new(),
    };
    tracks.iter().find_map(|track| {
        let field = REVISION_ONE_TRACK_FIELDS.iter().find(|field| track.get(**field).is_some())?;
        Some(format!("{method} sent the Track field `{field}`, which apiRevision 0 does not define"))
    })
}

/// What a cached cover belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum CoverKey {
    /// A track's embedded cover, by track id.
    Embedded(String),
    /// An `artwork` URI the host fetched.
    Url(String),
}

/// Covers the host has fetched, kept by `(plugin id, CoverKey)` with the track's `contentChangeToken` (embedded covers
/// only), up to a byte budget; the oldest entries go first.
pub(crate) struct ArtworkCache {
    budget: usize,
    inner: Mutex<CacheInner>,
}

#[derive(Default)]
struct CacheInner {
    entries: HashMap<(String, CoverKey), (Option<String>, Artwork)>,
    order: VecDeque<(String, CoverKey)>,
    bytes: usize,
}

impl CacheInner {
    fn remove(&mut self, key: &(String, CoverKey)) {
        if let Some((_, art)) = self.entries.remove(key) {
            self.bytes -= art.bytes.len();
            self.order.retain(|k| k != key);
        }
    }
}

/// Default byte budget of the in-memory artwork cache.
pub const ARTWORK_CACHE_BYTES: usize = 64 * 1024 * 1024;

impl ArtworkCache {
    pub fn new(budget: usize) -> ArtworkCache {
        ArtworkCache { budget, inner: Mutex::new(CacheInner::default()) }
    }

    /// The cached cover, only if it was fetched for the same `contentChangeToken`.
    pub fn get(&self, plugin: &str, cover: &CoverKey, token: Option<&str>) -> Option<Artwork> {
        let inner = self.inner.lock().expect("artwork cache lock");
        let (cached_token, art) = inner.entries.get(&(plugin.to_owned(), cover.clone()))?;
        (cached_token.as_deref() == token).then(|| art.clone())
    }

    pub fn put(&self, plugin: &str, cover: &CoverKey, token: Option<&str>, art: Artwork) {
        if art.bytes.len() > self.budget {
            return;
        }
        let key = (plugin.to_owned(), cover.clone());
        let mut inner = self.inner.lock().expect("artwork cache lock");
        inner.remove(&key);
        while inner.bytes + art.bytes.len() > self.budget {
            let Some(oldest) = inner.order.front().cloned() else { break };
            inner.remove(&oldest);
        }
        inner.bytes += art.bytes.len();
        inner.order.push_back(key.clone());
        inner.entries.insert(key, (token.map(str::to_owned), art));
    }

    /// Drops every cover of a plugin, when it is removed.
    pub fn forget(&self, plugin: &str) {
        let mut inner = self.inner.lock().expect("artwork cache lock");
        let keys: Vec<_> = inner.entries.keys().filter(|(p, _)| p == plugin).cloned().collect();
        for key in keys {
            inner.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn png(extra: usize) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(8 + extra, 7);
        bytes
    }

    fn encoded(mime: &str, bytes: &[u8]) -> Value {
        json!({ "mime": mime, "data": base64::engine::general_purpose::STANDARD.encode(bytes) })
    }

    #[test]
    fn artwork_must_be_the_image_it_claims_and_within_the_limit() {
        let art = decode_artwork(&encoded("image/png", &png(100))).unwrap();
        assert_eq!((art.mime, art.bytes.len()), (ArtworkMime::Png, 108));
        assert!(decode_artwork(&encoded("image/jpeg", &png(100))).unwrap_err().contains("image/jpeg"));
        assert!(decode_artwork(&json!({ "mime": "image/png", "data": "iVBORw0KGgo" })).unwrap_err().contains("base64"));
        assert!(decode_artwork(&encoded("image/png", &png(MAX_ARTWORK_BYTES))).unwrap_err().contains("limit"));
        let webp = [b"RIFF".as_slice(), &[0, 0, 0, 0], b"WEBPVP8 "].concat();
        assert_eq!(decode_artwork(&encoded("image/webp", &webp)).unwrap().mime, ArtworkMime::Webp);
        assert_eq!(decode_artwork(&encoded("image/jpeg", &[0xFF, 0xD8, 0xFF, 0xE0])).unwrap().mime, ArtworkMime::Jpeg);
    }

    #[test]
    fn revision_zero_results_may_not_carry_revision_one_track_fields() {
        let plain = json!({ "id": "1", "title": "Tone", "artist": "Generator", "bpm": 120 });
        let rich = json!({ "id": "2", "title": "Sweep", "artist": "Generator", "genre": "Techno" });
        assert_eq!(above_revision(0, "track.get", &plain), None);
        assert!(above_revision(0, "track.get", &rich).unwrap().contains("genre"));
        assert!(above_revision(0, "library.search", &json!({ "tracks": [plain, rich] })).is_some());
        let nodes = json!({ "nodes": [{ "id": "n", "kind": "track", "title": "x", "track": { "id": "3", "title": "x", "artist": "y", "contentChangeToken": "1-2" } }] });
        assert!(above_revision(0, "library.list", &nodes).unwrap().contains("contentChangeToken"));
        assert_eq!(above_revision(1, "library.list", &nodes), None);
    }

    #[test]
    fn library_changed_means_what_the_plugin_can_offer() {
        let ids = json!({ "added": ["a"], "removed": ["r"] });
        assert_eq!(library_change(&ids, true), LibraryChange::Tracks { added: vec!["a".into()], changed: vec![], removed: vec!["r".into()] });
        assert_eq!(library_change(&ids, false), LibraryChange::Browse, "a plugin without index has its id lists ignored");
        assert_eq!(library_change(&json!({ "node": "n" }), true), LibraryChange::Rescan);
        assert_eq!(library_change(&json!({}), false), LibraryChange::Browse);
    }

    #[test]
    fn the_artwork_cache_keys_on_the_change_token_and_keeps_to_its_budget() {
        let art = |n: usize| Artwork { mime: ArtworkMime::Png, bytes: png(n).into() };
        let embedded = |id: &str| CoverKey::Embedded(id.to_owned());
        let cache = ArtworkCache::new(300);
        cache.put("p", &embedded("t1"), Some("v1"), art(100));
        assert!(cache.get("p", &embedded("t1"), Some("v1")).is_some());
        assert!(cache.get("p", &embedded("t1"), Some("v2")).is_none(), "a changed track needs its cover again");
        assert!(cache.get("p", &embedded("t1"), None).is_none());
        assert!(cache.get("p", &CoverKey::Url("t1".into()), Some("v1")).is_none(), "a URL is never taken for a track id");
        cache.put("p", &embedded("t2"), None, art(100));
        cache.put("q", &embedded("t1"), None, art(100));
        assert!(cache.get("p", &embedded("t1"), Some("v1")).is_none(), "the oldest cover made room");
        assert!(cache.get("p", &embedded("t2"), None).is_some());
        cache.forget("p");
        assert!(cache.get("p", &embedded("t2"), None).is_none());
        assert!(cache.get("q", &embedded("t1"), None).is_some());
        cache.put("q", &embedded("big"), None, art(400));
        assert!(cache.get("q", &embedded("big"), None).is_none(), "a cover larger than the budget is not kept");
    }

    #[test]
    fn fetched_artwork_is_typed_by_its_bytes_and_kept_to_the_limit() {
        assert_eq!(fetched_artwork(png(10)).unwrap().mime, ArtworkMime::Png);
        assert_eq!(fetched_artwork(vec![0xFF, 0xD8, 0xFF, 0xDB]).unwrap().mime, ArtworkMime::Jpeg);
        assert!(fetched_artwork(b"GIF89a....".to_vec()).unwrap_err().contains("not a JPEG"));
        assert!(fetched_artwork(png(MAX_ARTWORK_BYTES)).unwrap_err().contains("limit"));
    }

    #[test]
    fn the_tracks_of_every_track_carrying_result_are_found() {
        let track = |id: &str| json!({ "id": id, "title": "Tone", "artist": "Generator" });
        let ids = |method: &str, mut result: Value| -> Vec<String> { tracks_mut(method, &mut result).iter().map(|t| t["id"].as_str().unwrap().to_owned()).collect() };
        assert_eq!(ids("track.get", track("a")), ["a"]);
        assert_eq!(ids("library.search", json!({ "tracks": [track("a"), track("b")] })), ["a", "b"]);
        assert_eq!(ids("library.scan", json!({ "tracks": [track("c")], "watermark": "w" })), ["c"]);
        let nodes = json!({ "nodes": [{ "id": "n1", "kind": "playlist", "title": "Set" }, { "id": "n2", "kind": "track", "title": "Tone", "track": track("d") }] });
        assert_eq!(ids("library.list", nodes), ["d"]);
        assert!(ids("track.resolve", json!({ "kind": "file", "path": "/x" })).is_empty());
    }

    #[test]
    fn a_track_without_an_artist_passes_through_with_an_empty_artist() {
        let exchange = json!({ "method": "track.get", "params": { "id": "1" }, "result": { "id": "1", "title": "Tone", "artist": "" } });
        assert_eq!(crate::rpc::ExchangeValidator::shared().check(&exchange), Ok(()));
        let track: Track = serde_json::from_value(exchange["result"].clone()).unwrap();
        assert_eq!(track.artist, "");
    }

    #[test]
    fn a_scan_page_may_not_hold_more_than_500_tracks() {
        let page = |n: usize| {
            let tracks: Vec<Value> = (0..n).map(|i| json!({ "id": format!("t{i}"), "title": "Tone", "artist": "Generator", "contentChangeToken": "1" })).collect();
            json!({ "method": "library.scan", "params": { "limit": 500 }, "result": { "tracks": tracks, "watermark": "w" } })
        };
        let validator = crate::rpc::ExchangeValidator::shared();
        assert_eq!(validator.check(&page(500)), Ok(()));
        assert!(validator.check(&page(501)).is_err());
    }
}
