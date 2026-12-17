//! Host-side download of `track.resolve` results of kind `url` into a local, seekable cache file, so the
//! app always prepares audio from a path. Downloads use `Range` and resume; the bearer token stays in the host.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use url::Url;

use crate::fetch::{is_forbidden_header, transport, FetchError, FetchRequest};
use crate::rpc::{ErrorCode, ErrorData, RpcError};
use crate::supervisor::Runtime;

/// Default cap on one cached track (an hour of 24-bit stereo FLAC fits comfortably).
pub const DEFAULT_MAX_AUDIO_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Attempts per download; each one resumes where the previous stopped.
const MAX_ATTEMPTS: u32 = 4;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for the next piece of the body before the attempt counts as interrupted.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
const META_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Original,
    High,
    Low,
}

impl Quality {
    fn as_str(self) -> &'static str {
        match self {
            Quality::Original => "original",
            Quality::High => "high",
            Quality::Low => "low",
        }
    }
}

/// Audio ready for preparation: a granted local file or a completed cache file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AudioFile {
    pub path: PathBuf,
    pub format: Option<String>,
    /// True when the host downloaded it from a `url` result.
    pub cached: bool,
}

/// A `url` result of `track.resolve`, checked.
#[derive(Debug, Clone)]
pub(crate) struct UrlSource {
    url: Url,
    host_bearer: bool,
    headers: HeaderMap,
    expires_at: Option<SystemTime>,
    format: Option<String>,
    size_bytes: Option<u64>,
}

fn internal(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::Internal, message)
}

fn unavailable(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::Unavailable, message)
}

impl UrlSource {
    /// `resolved` already matched the contract schema; this reads it into host types.
    pub fn parse(resolved: &Value) -> Result<UrlSource, RpcError> {
        let url = Url::parse(resolved["url"].as_str().unwrap_or_default()).map_err(|e| internal(format!("the resolved URL is not valid: {e}")))?;
        let mut headers = HeaderMap::new();
        for (name, value) in resolved["headers"].as_object().into_iter().flatten() {
            let name = HeaderName::try_from(name.as_str()).map_err(|_| internal(format!("`{name}` is not a header name")))?;
            if is_forbidden_header(&name) || name == RANGE || name == IF_RANGE {
                return Err(internal(format!("the plugin may not set the {name} header")));
            }
            let value = value.as_str().and_then(|v| HeaderValue::try_from(v).ok()).ok_or_else(|| internal(format!("the {name} header value is not valid")))?;
            headers.insert(name, value);
        }
        let expires_at = resolved["expiresAt"].as_str().map(|t| parse_rfc3339(t).ok_or_else(|| internal(format!("expiresAt `{t}` is not an RFC 3339 time")))).transpose()?;
        Ok(UrlSource {
            url,
            host_bearer: resolved["auth"] == "host-bearer",
            headers,
            expires_at,
            format: resolved["format"].as_str().map(str::to_owned),
            size_bytes: resolved["sizeBytes"].as_u64(),
        })
    }

    fn expired(&self) -> bool {
        self.expires_at.is_some_and(|t| t <= SystemTime::now())
    }
}

/// Progress and identity of one cache entry, saved beside it so an interrupted download resumes after a restart.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Meta {
    version: u32,
    complete: bool,
    /// Name of the completed file in the entry's folder.
    file: Option<String>,
    total: Option<u64>,
    /// Strong `ETag` or `Last-Modified`, sent as `If-Range` when resuming.
    validator: Option<String>,
    format: Option<String>,
}

/// One `(plugin id, track id, quality)` slot of the cache.
pub(crate) struct Entry {
    dir: PathBuf,
    stem: String,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl Entry {
    fn part(&self) -> PathBuf {
        self.dir.join(format!("{}.part", self.stem))
    }

    fn meta_path(&self) -> PathBuf {
        self.dir.join(format!("{}.meta.json", self.stem))
    }

    fn read_meta(&self) -> Option<Meta> {
        let meta: Meta = serde_json::from_slice(&std::fs::read(self.meta_path()).ok()?).ok()?;
        (meta.version == META_VERSION).then_some(meta)
    }

    fn write_meta(&self, meta: &Meta) -> Result<(), RpcError> {
        let path = self.meta_path();
        let temporary = self.dir.join(format!("{}.meta.tmp", self.stem));
        std::fs::write(&temporary, serde_json::to_vec(meta).expect("meta serialises"))
            .and_then(|()| std::fs::rename(&temporary, &path))
            .map_err(|e| unavailable(format!("cannot write the audio cache in {}: {e}", self.dir.display())))
    }

    /// Serialises work on one entry.
    pub async fn lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.lock.lock().await
    }

    /// The finished file, if this entry holds one whose size still matches.
    pub fn complete(&self) -> Option<AudioFile> {
        let meta = self.read_meta().filter(|m| m.complete)?;
        let path = self.dir.join(meta.file?);
        let size = std::fs::metadata(&path).ok()?.len();
        meta.total.is_none_or(|total| total == size).then_some(AudioFile { path, format: meta.format, cached: true })
    }
}

/// Downloaded audio under `root/<plugin id>/`, keyed by a hash of the track id and quality.
pub(crate) struct AudioCache {
    root: PathBuf,
    max_bytes: u64,
    locks: Mutex<HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>>,
}

enum Failure {
    /// Try again, resuming; the reason is shown if attempts run out.
    Retry(String),
    /// The link expired at the server; ask the plugin for a fresh one.
    Expired,
    Fatal(RpcError),
}

impl From<RpcError> for Failure {
    fn from(error: RpcError) -> Failure {
        Failure::Fatal(error)
    }
}

impl AudioCache {
    pub fn new(root: PathBuf, max_bytes: u64) -> AudioCache {
        AudioCache { root, max_bytes, locks: Mutex::default() }
    }

    pub fn entry(&self, plugin_id: &str, track_id: &str, quality: Option<Quality>) -> Entry {
        let digest = Sha256::digest(format!("{track_id}\0{}", quality.map_or("", Quality::as_str)).as_bytes());
        let stem: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
        let dir = self.root.join(plugin_id);
        let mut locks = self.locks.lock().expect("cache locks");
        locks.retain(|_, lock| lock.strong_count() > 0);
        let key = dir.join(&stem);
        let lock = locks.get(&key).and_then(Weak::upgrade).unwrap_or_else(|| {
            let lock = Arc::new(tokio::sync::Mutex::new(()));
            locks.insert(key, Arc::downgrade(&lock));
            lock
        });
        Entry { dir, stem, lock }
    }

    /// Removes everything cached for a plugin.
    pub fn forget(&self, plugin_id: &str) -> std::io::Result<()> {
        match std::fs::remove_dir_all(self.root.join(plugin_id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Downloads `source` into `entry` (the caller holds the entry's lock). `re_resolve` asks the plugin for a new
    /// link when the current one has expired.
    pub async fn download<F, Fut>(&self, runtime: &Runtime, entry: &Entry, mut source: UrlSource, mut re_resolve: F) -> Result<AudioFile, RpcError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<UrlSource, RpcError>>,
    {
        std::fs::create_dir_all(&entry.dir).map_err(|e| unavailable(format!("cannot create the audio cache {}: {e}", entry.dir.display())))?;
        let mut meta = entry.read_meta().filter(|m| !m.complete).unwrap_or_default();
        if meta.version != META_VERSION {
            meta = Meta { version: META_VERSION, ..Meta::default() };
            truncate(&entry.part())?;
        }
        let mut renewed = false;
        let mut attempts = 0;
        loop {
            if source.expired() {
                if renewed {
                    return Err(unavailable("the source keeps handing out audio links that have already expired"));
                }
                source = re_resolve().await?;
                renewed = true;
                continue;
            }
            if source.size_bytes.is_some_and(|n| n > self.max_bytes) {
                return Err(RpcError::from(FetchError::TooLarge(self.max_bytes)));
            }
            attempts += 1;
            match self.attempt(runtime, entry, &source, &mut meta).await {
                Ok(()) => break,
                Err(Failure::Fatal(error)) => {
                    if error.code != ErrorCode::Unauthenticated && error.code != ErrorCode::RateLimited {
                        discard(entry);
                    }
                    return Err(error);
                }
                Err(Failure::Expired) if source.expires_at.is_some() && !renewed => source.expires_at = Some(UNIX_EPOCH),
                Err(Failure::Expired) => return Err(RpcError::new(ErrorCode::PermissionDenied, "the server refused the audio link")),
                Err(Failure::Retry(reason)) if attempts >= MAX_ATTEMPTS => return Err(unavailable(format!("{reason}; gave up after {attempts} attempts"))),
                Err(Failure::Retry(_)) => {}
            }
        }
        let name = match meta.format.as_deref().and_then(extension) {
            Some(ext) => format!("{}.audio.{ext}", entry.stem),
            None => format!("{}.audio", entry.stem),
        };
        let path = entry.dir.join(&name);
        std::fs::rename(entry.part(), &path).map_err(|e| unavailable(format!("cannot finish the cached audio {}: {e}", path.display())))?;
        meta.complete = true;
        meta.file = Some(name);
        meta.total = Some(std::fs::metadata(&path).map_err(|e| unavailable(e.to_string()))?.len());
        entry.write_meta(&meta)?;
        Ok(AudioFile { path, format: meta.format, cached: true })
    }

    async fn send(&self, runtime: &Runtime, source: &UrlSource, offset: u64, validator: Option<&str>) -> Result<reqwest::Response, Failure> {
        let mut request = FetchRequest::get(source.url.clone());
        request.headers = source.headers.clone();
        request.headers.insert(RANGE, HeaderValue::try_from(format!("bytes={offset}-")).expect("range header"));
        if let (true, Some(validator)) = (offset > 0, validator.and_then(|v| HeaderValue::try_from(v).ok())) {
            request.headers.insert(IF_RANGE, validator);
        }
        let send = |request: FetchRequest| async move {
            match tokio::time::timeout(RESPONSE_TIMEOUT, runtime.broker.send(request)).await {
                Ok(Ok(response)) => Ok(response),
                Ok(Err(FetchError::Transport(reason))) => Err(Failure::Retry(format!("cannot reach the audio server: {reason}"))),
                Ok(Err(other)) => Err(Failure::Fatal(other.into())),
                Err(_) => Err(Failure::Retry("the audio server did not answer in time".into())),
            }
        };
        if !source.host_bearer {
            return send(request).await;
        }
        let auth = runtime.auth.as_ref().ok_or_else(|| RpcError::new(ErrorCode::Unauthenticated, "this plugin has no host sign-in"))?;
        request.bearer = Some(auth.access_token(false).await.map_err(RpcError::from)?);
        let first = send(request.clone()).await?;
        if first.status() != reqwest::StatusCode::UNAUTHORIZED {
            return Ok(first);
        }
        request.bearer = Some(auth.access_token(true).await.map_err(RpcError::from)?);
        let retried = send(request).await?;
        if retried.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(RpcError::new(ErrorCode::Unauthenticated, "the server rejected the sign-in; sign in again").into());
        }
        Ok(retried)
    }

    /// One request: resumes from the partial file and appends what arrives.
    async fn attempt(&self, runtime: &Runtime, entry: &Entry, source: &UrlSource, meta: &mut Meta) -> Result<(), Failure> {
        let part = entry.part();
        let offset = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let mut response = self.send(runtime, source, offset, meta.validator.as_deref()).await?;
        let status = response.status().as_u16();
        let (start, total) = match status {
            206 => match parse_content_range(response.headers()) {
                Some(range) => range,
                None => return Err(Failure::Fatal(unavailable("the audio server sent a partial response without a usable Content-Range"))),
            },
            200 => (0, response.content_length()),
            416 => {
                truncate(&part)?;
                *meta = Meta { version: META_VERSION, ..Meta::default() };
                return Err(if offset == 0 {
                    Failure::Fatal(unavailable("the audio server has no bytes for this track (HTTP 416)"))
                } else {
                    Failure::Retry("the audio changed on the server (HTTP 416); starting over".into())
                });
            }
            401 => return Err(Failure::Fatal(RpcError::new(ErrorCode::Unauthenticated, "the audio server asks for a sign-in"))),
            403 | 410 => return Err(Failure::Expired),
            404 => return Err(Failure::Fatal(RpcError::new(ErrorCode::NotFound, "the audio server does not have this track (HTTP 404)"))),
            429 => {
                let mut error = RpcError::new(ErrorCode::RateLimited, "the audio server asks to slow down (HTTP 429)");
                error.data = response.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()?.trim().parse().ok()).map(|retry_after_sec| ErrorData { retry_after_sec });
                return Err(Failure::Fatal(error));
            }
            500..=599 => return Err(Failure::Retry(format!("the audio server failed (HTTP {status})"))),
            _ => return Err(Failure::Fatal(unavailable(format!("the audio server answered HTTP {status}")))),
        };
        if total.is_some_and(|t| t > self.max_bytes) {
            return Err(Failure::Fatal(FetchError::TooLarge(self.max_bytes).into()));
        }
        if start != offset {
            truncate(&part)?;
            if start != 0 {
                *meta = Meta { version: META_VERSION, ..Meta::default() };
                return Err(Failure::Retry(format!("the audio server sent bytes from {start} when asked for {offset}")));
            }
        }
        if start == 0 {
            let headers = response.headers();
            let format = source.format.clone().or_else(|| headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).and_then(format_for_mime).map(str::to_owned));
            *meta = Meta { version: META_VERSION, complete: false, file: None, total, validator: validator(headers), format };
        }
        meta.total = total.or(meta.total);
        entry.write_meta(meta)?;

        let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&part).await.map_err(|e| unavailable(format!("cannot write {}: {e}", part.display())))?;
        let mut length = start;
        let interrupted = loop {
            let chunk = match tokio::time::timeout(STALL_TIMEOUT, response.chunk()).await {
                Ok(Ok(Some(chunk))) => chunk,
                Ok(Ok(None)) => break None,
                Ok(Err(e)) => break Some(format!("the download was interrupted: {}", transport(e))),
                Err(_) => break Some("the download stalled".into()),
            };
            length += chunk.len() as u64;
            if length > self.max_bytes {
                return Err(Failure::Fatal(FetchError::TooLarge(self.max_bytes).into()));
            }
            if meta.total.is_some_and(|t| length > t) {
                return Err(Failure::Fatal(unavailable("the audio server sent more bytes than it announced")));
            }
            file.write_all(&chunk).await.map_err(|e| unavailable(format!("cannot write {}: {e}", part.display())))?;
        };
        file.flush().await.and(file.sync_all().await).map_err(|e| unavailable(format!("cannot write {}: {e}", part.display())))?;
        if let Some(reason) = interrupted {
            return Err(Failure::Retry(reason));
        }
        match meta.total {
            Some(total) if length < total => Err(Failure::Retry(format!("the download ended after {length} of {total} bytes"))),
            _ => Ok(()),
        }
    }
}

fn truncate(path: &Path) -> Result<(), RpcError> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(unavailable(format!("cannot reset {}: {e}", path.display()))),
        _ => Ok(()),
    }
}

/// Drops a download that cannot succeed, so it does not linger as a partial file.
fn discard(entry: &Entry) {
    let _ = std::fs::remove_file(entry.part());
    let _ = std::fs::remove_file(entry.meta_path());
}

fn validator(headers: &HeaderMap) -> Option<String> {
    let etag = headers.get(ETAG).and_then(|v| v.to_str().ok()).filter(|v| !v.starts_with("W/"));
    etag.or_else(|| headers.get(LAST_MODIFIED).and_then(|v| v.to_str().ok())).map(str::to_owned)
}

/// `bytes <start>-<end>/<total or *>` as the start and the total.
fn parse_content_range(headers: &HeaderMap) -> Option<(u64, Option<u64>)> {
    let value = headers.get(CONTENT_RANGE)?.to_str().ok()?.trim().strip_prefix("bytes ")?;
    let (range, total) = value.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let (start, end): (u64, u64) = (start.parse().ok()?, end.parse().ok()?);
    let total = if total == "*" { None } else { Some(total.parse().ok()?) };
    (start <= end && total.is_none_or(|t| end < t)).then_some((start, total))
}

/// A file extension the decoders can use as a hint; anything else is left off.
fn extension(format: &str) -> Option<String> {
    let format = format.trim().to_ascii_lowercase();
    (!format.is_empty() && format.len() <= 8 && format.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())).then_some(format)
}

fn format_for_mime(mime: &str) -> Option<&'static str> {
    match mime.split(';').next()?.trim().to_ascii_lowercase().as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => Some("wav"),
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/ogg" => Some("ogg"),
        "audio/opus" => Some("opus"),
        "audio/mp4" | "audio/aac" | "audio/x-m4a" => Some("m4a"),
        "audio/aiff" | "audio/x-aiff" => Some("aiff"),
        _ => None,
    }
}

/// RFC 3339 date-time (`2026-12-16T18:00:00Z`, fractional seconds and offsets allowed) as a point in time.
fn parse_rfc3339(text: &str) -> Option<SystemTime> {
    let b = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        part.bytes().all(|c| c.is_ascii_digit()).then(|| part.parse().ok()).flatten()
    };
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (year, month, day, hour, minute, second) = (digits(0..4)?, digits(5..7)?, digits(8..10)?, digits(11..13)?, digits(14..16)?, digits(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut rest = &text[19..];
    let mut nanos = 0u32;
    if let Some(fraction) = rest.strip_prefix('.') {
        let count = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if count == 0 {
            return None;
        }
        let padded: String = fraction[..count].chars().chain(std::iter::repeat('0')).take(9).collect();
        nanos = padded.parse().ok()?;
        rest = &fraction[count..];
    }
    let offset = match rest {
        "Z" | "z" => 0,
        _ if rest.len() == 6 && matches!(rest.as_bytes()[0], b'+' | b'-') && rest.as_bytes()[3] == b':' => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let (h, m): (i64, i64) = (rest[1..3].parse().ok()?, rest[4..6].parse().ok()?);
            sign * (h * 3600 + m * 60)
        }
        _ => return None,
    };
    // Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
    let seconds = u64::try_from(seconds).ok()?;
    Some(UNIX_EPOCH + Duration::new(seconds, nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_times_parse_with_offsets_and_fractions() {
        let at = |s| parse_rfc3339(s).map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_secs_f64());
        assert_eq!(at("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(at("2026-12-16T18:00:00Z"), Some(1_797_444_000.0));
        assert_eq!(at("2026-12-16T19:30:00+01:30"), Some(1_797_444_000.0));
        assert_eq!(at("2000-02-29T00:00:00.5Z"), Some(951_782_400.5));
        assert_eq!(at("2026-12-16 18:00:00"), None);
        assert_eq!(at("2026-13-01T00:00:00Z"), None);
    }

    #[test]
    fn content_ranges_must_be_consistent() {
        let parse = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert(CONTENT_RANGE, HeaderValue::try_from(v).unwrap());
            parse_content_range(&h)
        };
        assert_eq!(parse("bytes 100-199/200"), Some((100, Some(200))));
        assert_eq!(parse("bytes 0-9/*"), Some((0, None)));
        assert_eq!(parse("bytes 0-200/200"), None);
        assert_eq!(parse("bytes */200"), None);
    }
}
