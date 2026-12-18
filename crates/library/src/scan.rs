//! Source scans and the hash job (docs/library.md, Sync with sources and Moved files).
//!
//! The library never talks to plugins: the app shell runs `library.scan` against the source and
//! hands each page to [`Library::scan_page`]; the library applies it in one transaction, skips
//! tracks whose `contentChangeToken` is unchanged, and on the final page marks what the source no
//! longer lists `missing` and stores the watermark. The hash job hands the app shell the files to
//! hash (re-link candidates first) and takes the hashes back, re-linking moved files.

use crate::error::{invalid, not_found, ErrorCode, LibraryError, Result};
use crate::jobs::{self, JobArg, JobCtl};
use crate::tracks::{check_location, set_content_hash, EnsureTrack, SourceTrack, FILE_PLUGIN};
use crate::tx::Tx;
use crate::types::*;
use crate::util::now_ms;
use crate::Library;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

const MAX_PAGE: usize = 500;
const MAX_REMOVED: usize = 1000;
const CHUNK: usize = 500;

/// `scan_start` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanStart {
    pub plugin_id: String,
    #[serde(default)]
    pub full: bool,
}

/// `scan_start` output: the job and the `since` to page `library.scan` with (absent for a full
/// scan or when no watermark is stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanStarted {
    pub job: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
}

/// One plugin-api `IndexedTrack` with the file facts of a local source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanItem {
    pub track: SourceTrack,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileFacts>,
}

/// One `library.scan` result page: exactly one of `next` and `watermark` (the last page).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanPage {
    pub job: String,
    pub tracks: Vec<ScanItem>,
    #[serde(default)]
    pub removed: Vec<String>,
    #[serde(default)]
    pub reset: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watermark: Option<String>,
    /// The source's total when it reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

/// `scan_page` output: `running` (ask for the next page), `done`, or `cancelled` (stop paging).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanProgress {
    pub state: JobState,
    pub counts: JobCounts,
}

/// `scan_fail` input: the source failed mid-scan; nothing is marked missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanFail {
    pub job: String,
    pub error: EventError,
}

/// `source_availability` input: a source went offline, was disabled or signed out
/// (`available: false`), or came back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceAvailability {
    pub plugin_id: String,
    pub available: bool,
}

/// `hash_start` input: hash the files of one source, or of every source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HashStart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
}

/// `hash_next` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HashNext {
    pub job: String,
    pub limit: u32,
}

/// One file to hash: the track's primary `ok` location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HashItem {
    pub track: String,
    pub plugin_id: String,
    pub track_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its size equals a missing location's: it may be a moved file.
    pub relink: bool,
}

/// `hash_next` output; `done` once nothing is left (the job has then ended).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HashItems {
    pub items: Vec<HashItem>,
    pub done: bool,
}

/// `hash_result` input: the hash of one item, or why it could not be hashed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HashResult {
    pub job: String,
    pub track: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<EventError>,
}

/// `hash_result` output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HashResultOut {
    pub uid: String,
    pub merged_from: Vec<String>,
    pub relinked: bool,
}

/// What a caller-driven job remembers between calls.
pub(crate) enum Driven {
    Scan(ScanState),
    Hash(HashState),
}

pub(crate) struct ScanState {
    plugin_id: String,
    full: bool,
    /// `seen_at` given to every location a page lists; anything older was not listed.
    mark: i64,
    pages: u64,
    removed: Vec<String>,
    counts: Counts,
}

pub(crate) struct HashState {
    plugin_id: Option<String>,
    handed: HashSet<String>,
    counts: Counts,
}

#[derive(Default, Clone, Copy)]
struct Counts {
    seen: u64,
    added: u64,
    updated: u64,
    unchanged: u64,
    missing: u64,
    relinked: u64,
    failed: u64,
}

impl Counts {
    fn scan(&self) -> JobCounts {
        JobCounts { seen: Some(self.seen), added: Some(self.added), updated: Some(self.updated), unchanged: Some(self.unchanged), missing: Some(self.missing), relinked: None, failed: None }
    }

    fn hash(&self) -> JobCounts {
        JobCounts { seen: None, added: None, updated: Some(self.updated), unchanged: None, missing: None, relinked: Some(self.relinked), failed: Some(self.failed) }
    }
}

fn job_ctl(lib: &Library, job: &str, kind: JobKind) -> Result<Arc<JobCtl>> {
    jobs::get(lib, job, kind)
}

/// Ends a caller-driven job and forgets its state.
fn end(lib: &Library, ctl: &JobCtl, state: JobState, error: Option<LibraryError>) {
    lib.driven().lock().remove(&ctl.uid);
    jobs::finish(lib, ctl, state, None, error);
}

/// Marks locations `missing` and touches their tracks; returns how many changed.
fn mark_missing(tx: &Tx, plugin_id: &str, ids: &[String]) -> Result<u64> {
    let mut n = 0;
    for id in ids {
        let owner: Option<String> = tx
            .conn()
            .query_row("SELECT track FROM track_locations WHERE plugin_id = ?1 AND track_id = ?2 AND status <> 'missing'", params![plugin_id, id], |r| r.get(0))
            .optional()?;
        if let Some(track) = owner {
            tx.conn().execute("UPDATE track_locations SET status = 'missing' WHERE plugin_id = ?1 AND track_id = ?2", params![plugin_id, id])?;
            tx.touch_track(&track)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Applies one page: unchanged tokens are only marked seen; the rest go through `tracks_ensure`.
fn apply_page(tx: &Tx, plugin_id: &str, mark: i64, items: &[ScanItem]) -> Result<Counts> {
    let mut c = Counts::default();
    for item in items {
        c.seen += 1;
        let known: Option<(Option<String>, String)> = tx
            .conn()
            .prepare_cached("SELECT change_token, status FROM track_locations WHERE plugin_id = ?1 AND track_id = ?2")?
            .query_row(params![plugin_id, item.track.id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match known {
            Some((Some(token), status)) if status == "ok" && Some(&token) == item.track.content_change_token.as_ref() => c.unchanged += 1,
            Some(_) => {
                tx.tracks_ensure(&EnsureTrack { plugin_id: plugin_id.to_owned(), track: item.track.clone(), file: item.file.clone() })?;
                c.updated += 1;
            }
            None => {
                tx.tracks_ensure(&EnsureTrack { plugin_id: plugin_id.to_owned(), track: item.track.clone(), file: item.file.clone() })?;
                c.added += 1;
            }
        }
        tx.conn().prepare_cached("UPDATE track_locations SET seen_at = ?3 WHERE plugin_id = ?1 AND track_id = ?2")?.execute(params![plugin_id, item.track.id, mark])?;
    }
    Ok(c)
}

impl Library {
    /// `scan_start`: begins a scan of an `index` source (`busy` while one runs for it). Page
    /// `library.scan` with the returned `since` and hand every page to [`Library::scan_page`].
    pub fn scan_start(&self, input: &ScanStart) -> Result<ScanStarted> {
        check_location(&input.plugin_id, "scan")?;
        if input.plugin_id == FILE_PLUGIN {
            return invalid("files outside every source are not scanned");
        }
        let (since, last_seen) = self.read(|tx| {
            let since: Option<String> = tx.conn().query_row("SELECT watermark FROM source_watermarks WHERE plugin_id = ?1", [&input.plugin_id], |r| r.get(0)).optional()?;
            let last: Option<i64> = tx.conn().query_row("SELECT max(seen_at) FROM track_locations WHERE plugin_id = ?1", [&input.plugin_id], |r| r.get(0))?;
            Ok((since, last))
        })?;
        let since = if input.full { None } else { since };
        let ctl = jobs::begin(self, JobKind::Scan, &input.plugin_id, Some(input.plugin_id.clone()))?;
        let state = ScanState {
            plugin_id: input.plugin_id.clone(),
            full: since.is_none(),
            mark: now_ms().max(last_seen.map_or(0, |s| s + 1)),
            pages: 0,
            removed: Vec::new(),
            counts: Counts::default(),
        };
        self.driven().lock().insert(ctl.uid.clone(), Driven::Scan(state));
        jobs::progress(self, &ctl, |p| p.counts = Some(Counts::default().scan()));
        Ok(ScanStarted { job: ctl.uid.clone(), since })
    }

    /// `scan_page`: applies one `library.scan` page in one transaction. After a cancel it applies
    /// nothing and answers `cancelled`; the final page (`watermark`) marks what is gone `missing`,
    /// stores the watermark and ends the job `done`.
    pub fn scan_page(&self, input: &ScanPage) -> Result<ScanProgress> {
        let ctl = job_ctl(self, &input.job, JobKind::Scan)?;
        if input.tracks.len() > MAX_PAGE || input.removed.len() > MAX_REMOVED {
            return invalid(format!("a page holds at most {MAX_PAGE} tracks and {MAX_REMOVED} removed ids"));
        }
        if input.next.is_some() == input.watermark.is_some() {
            return invalid("a page carries exactly one of next and watermark");
        }
        if input.watermark.as_ref().is_some_and(|w| w.is_empty() || w.chars().count() > 512) {
            return invalid("watermark is 1-512 characters");
        }
        let (plugin_id, mark, first) = {
            let driven = self.driven().lock();
            let Some(Driven::Scan(s)) = driven.get(&input.job) else { return not_found(format!("no running scan {}", input.job)) };
            (s.plugin_id.clone(), s.mark, s.pages == 0)
        };
        if input.reset && !first {
            return invalid("reset is only allowed on the first page");
        }
        if ctl.cancelled() {
            let counts = self.scan_counts(&input.job);
            end(self, &ctl, JobState::Cancelled, None);
            return Ok(ScanProgress { state: JobState::Cancelled, counts });
        }
        let page = self.write(|tx| apply_page(tx, &plugin_id, mark, &input.tracks));
        let page = match page {
            Ok(c) => c,
            Err(e) if e.code == ErrorCode::InvalidArgument => return Err(e),
            Err(e) => {
                end(self, &ctl, JobState::Failed, Some(e.clone()));
                return Err(e);
            }
        };
        let (counts, finish) = {
            let mut driven = self.driven().lock();
            let Some(Driven::Scan(s)) = driven.get_mut(&input.job) else { return not_found(format!("no running scan {}", input.job)) };
            s.pages += 1;
            s.full |= input.reset;
            s.removed.extend(input.removed.iter().cloned());
            let c = &mut s.counts;
            c.seen += page.seen;
            c.added += page.added;
            c.updated += page.updated;
            c.unchanged += page.unchanged;
            let finish = input.watermark.as_ref().map(|w| (w.clone(), s.full, std::mem::take(&mut s.removed)));
            (s.counts, finish)
        };
        jobs::progress(self, &ctl, |p| {
            p.done = counts.seen;
            p.total = input.total.or(p.total);
            p.counts = Some(counts.scan());
        });
        let Some((watermark, full, removed)) = finish else {
            return Ok(ScanProgress { state: JobState::Running, counts: counts.scan() });
        };
        let completed = self.write(|tx| {
            let mut missing = 0;
            for chunk in removed.chunks(CHUNK) {
                missing += mark_missing(tx, &plugin_id, chunk)?;
            }
            if full {
                let unlisted: Vec<String> = tx
                    .conn()
                    .prepare("SELECT track_id FROM track_locations WHERE plugin_id = ?1 AND seen_at < ?2 AND status <> 'missing'")?
                    .query_map(params![plugin_id, mark], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                missing += mark_missing(tx, &plugin_id, &unlisted)?;
            }
            tx.conn().execute(
                "INSERT INTO source_watermarks (plugin_id, watermark, scanned_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (plugin_id) DO UPDATE SET watermark = excluded.watermark, scanned_at = excluded.scanned_at",
                params![plugin_id, watermark, now_ms()],
            )?;
            Ok(missing)
        });
        match completed {
            Ok(missing) => {
                let mut counts = counts;
                counts.missing = missing;
                jobs::progress(self, &ctl, |p| p.counts = Some(counts.scan()));
                end(self, &ctl, JobState::Done, None);
                Ok(ScanProgress { state: JobState::Done, counts: counts.scan() })
            }
            Err(e) => {
                end(self, &ctl, JobState::Failed, Some(e.clone()));
                Err(e)
            }
        }
    }

    /// `scan_fail`: the source failed mid-scan. The job ends `failed` and nothing is marked
    /// missing; the stored watermark stays.
    pub fn scan_fail(&self, input: &ScanFail) -> Result<Empty> {
        let ctl = job_ctl(self, &input.job, JobKind::Scan)?;
        end(self, &ctl, JobState::Failed, Some(LibraryError::new(input.error.code, input.error.message.clone())));
        Ok(Empty {})
    }

    /// `source_availability`: an offline, disabled or signed-out source marks its `ok` locations
    /// `unavailable`; back again, they are `ok`. `missing` stays `missing`.
    pub fn source_availability(&self, input: &SourceAvailability) -> Result<Updated> {
        check_location(&input.plugin_id, "availability")?;
        let (from, to) = if input.available { ("unavailable", "ok") } else { ("ok", "unavailable") };
        self.write(|tx| {
            let tracks: Vec<String> = tx
                .conn()
                .prepare("SELECT DISTINCT track FROM track_locations WHERE plugin_id = ?1 AND status = ?2")?
                .query_map(params![input.plugin_id, from], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            tx.conn().execute("UPDATE track_locations SET status = ?3 WHERE plugin_id = ?1 AND status = ?2", params![input.plugin_id, from, to])?;
            for t in &tracks {
                tx.touch_track(t)?;
            }
            Ok(Updated { updated: tracks.len() as u64 })
        })
    }

    fn scan_counts(&self, job: &str) -> JobCounts {
        match self.driven().lock().get(job) {
            Some(Driven::Scan(s)) => s.counts.scan(),
            _ => Counts::default().scan(),
        }
    }

    /// `hash_start`: begins handing out files to hash: re-link candidates (a provisional track
    /// whose file size equals a missing location's), then tracks gone `stale`.
    pub fn hash_start(&self, input: &HashStart) -> Result<JobArg> {
        if let Some(p) = &input.plugin_id {
            check_location(p, "hash")?;
        }
        let scope = input.plugin_id.clone().unwrap_or_else(|| "*".into());
        let ctl = jobs::begin(self, JobKind::Hash, &scope, input.plugin_id.clone())?;
        self.driven().lock().insert(ctl.uid.clone(), Driven::Hash(HashState { plugin_id: input.plugin_id.clone(), handed: HashSet::new(), counts: Counts::default() }));
        jobs::progress(self, &ctl, |p| p.counts = Some(Counts::default().hash()));
        Ok(JobArg { job: ctl.uid.clone() })
    }

    /// `hash_next`: up to `limit` (1-500) files not handed out yet. An empty answer ends the job
    /// `done`; after a cancel the job ends `cancelled` and the answer is empty.
    pub fn hash_next(&self, input: &HashNext) -> Result<HashItems> {
        let ctl = job_ctl(self, &input.job, JobKind::Hash)?;
        if !(1..=500).contains(&input.limit) {
            return invalid("limit is 1-500");
        }
        if ctl.cancelled() {
            end(self, &ctl, JobState::Cancelled, None);
            return Ok(HashItems { items: Vec::new(), done: true });
        }
        let (plugin_id, handed) = {
            let driven = self.driven().lock();
            let Some(Driven::Hash(h)) = driven.get(&input.job) else { return not_found(format!("no running hash job {}", input.job)) };
            (h.plugin_id.clone(), h.handed.clone())
        };
        let items = self.read(|tx| {
            let mut items: Vec<HashItem> = Vec::new();
            let take = |sql: &str, relink: bool, items: &mut Vec<HashItem>| -> Result<()> {
                let mut stmt = tx.conn().prepare(sql)?;
                let rows = stmt.query_map(params![plugin_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)))?;
                for row in rows {
                    let (track, plugin_id, track_id, path) = row?;
                    if items.len() >= input.limit as usize {
                        break;
                    }
                    if handed.contains(&track) || items.iter().any(|i| i.track == track) {
                        continue;
                    }
                    items.push(HashItem { track, plugin_id, track_id, path, relink });
                }
                Ok(())
            };
            take(
                "SELECT l.track, l.plugin_id, l.track_id, l.path FROM track_locations l JOIN tracks t ON t.uid = l.track
                 WHERE l.status = 'ok' AND l.\"primary\" = 1 AND t.identity = 'provisional' AND l.size_bytes IS NOT NULL
                   AND (?1 IS NULL OR l.plugin_id = ?1)
                   AND EXISTS (SELECT 1 FROM track_locations m WHERE m.status = 'missing' AND m.size_bytes = l.size_bytes AND m.track <> l.track)
                 ORDER BY l.track",
                true,
                &mut items,
            )?;
            take(
                "SELECT l.track, l.plugin_id, l.track_id, l.path FROM track_locations l JOIN tracks t ON t.uid = l.track
                 WHERE l.status = 'ok' AND l.\"primary\" = 1 AND t.identity = 'stale' AND (?1 IS NULL OR l.plugin_id = ?1)
                 ORDER BY l.track",
                false,
                &mut items,
            )?;
            Ok(items)
        })?;
        if items.is_empty() {
            end(self, &ctl, JobState::Done, None);
            return Ok(HashItems { items, done: true });
        }
        let total = {
            let mut driven = self.driven().lock();
            let Some(Driven::Hash(h)) = driven.get_mut(&input.job) else { return not_found(format!("no running hash job {}", input.job)) };
            h.handed.extend(items.iter().map(|i| i.track.clone()));
            h.handed.len() as u64
        };
        jobs::progress(self, &ctl, |p| p.total = Some(total));
        Ok(HashItems { items, done: false })
    }

    /// `hash_result`: stores a hash (`tracks_set_content_hash`, re-linking a moved file) or
    /// counts a failure.
    pub fn hash_result(&self, input: &HashResult) -> Result<HashResultOut> {
        let ctl = job_ctl(self, &input.job, JobKind::Hash)?;
        {
            let driven = self.driven().lock();
            let Some(Driven::Hash(h)) = driven.get(&input.job) else { return not_found(format!("no running hash job {}", input.job)) };
            if !h.handed.contains(&input.track) {
                return invalid(format!("track {} was not handed out by this job", input.track));
            }
        }
        let outcome = match (&input.content_hash, &input.error) {
            (Some(hash), None) => {
                let (r, relinked) = self.write(|tx| set_content_hash(tx, &crate::tracks::SetContentHash { uid: input.track.clone(), content_hash: hash.clone() }))?;
                HashResultOut { uid: r.uid, merged_from: r.merged_from, relinked }
            }
            (None, Some(_)) => HashResultOut { uid: input.track.clone(), merged_from: Vec::new(), relinked: false },
            _ => return invalid("give exactly one of content_hash and error"),
        };
        let counts = {
            let mut driven = self.driven().lock();
            let Some(Driven::Hash(h)) = driven.get_mut(&input.job) else { return not_found(format!("no running hash job {}", input.job)) };
            match (&input.error, outcome.relinked) {
                (Some(_), _) => h.counts.failed += 1,
                (None, true) => h.counts.relinked += 1,
                (None, false) => h.counts.updated += 1,
            }
            h.counts
        };
        jobs::progress(self, &ctl, |p| {
            p.done = counts.updated + counts.relinked + counts.failed;
            p.counts = Some(counts.hash());
        });
        Ok(outcome)
    }
}
