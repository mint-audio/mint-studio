//! Tracks: identity, locations, source snapshot, user fields, content-hash upgrade and merge
//! (docs/library.md, Track identity and Tracks).

use crate::error::{invalid, not_found, Result};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{check_key, clip_chars, file_name_of, is_content_hash, is_plugin_id, key_from_code, mode_parse, mode_str, ms_to_rfc3339, new_uid, now_ms, parse_rfc3339};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The reserved location of files outside every source.
pub const FILE_PLUGIN: &str = "app.mint.studio.file";

/// What exports write for an empty artist (sources send "" and never a placeholder, docs/plugin-api.md, Track metadata):
/// the club export's folder and file names and the rekordbox XML `Artist`. A rekordbox import reads it back as empty.
pub const UNKNOWN_ARTIST: &str = "Unknown Artist";

/// A plugin-api `Track` (source-plugin-rpc `$defs/track`), as a source reports it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_sec: Option<f64>,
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
    pub year: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remixer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_added: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork_embedded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_change_token: Option<String>,
}

/// `tracks_ensure` input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnsureTrack {
    pub plugin_id: String,
    pub track: SourceTrack,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileFacts>,
}

/// `tracks_lookup` input: a location or a content hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum LookupTrack {
    Location { plugin_id: String, track_id: String },
    Hash { content_hash: String },
}

/// `tracks_update` overrides: absent keeps, `null` clears, a value sets.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverridesUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub title: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub artist: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub album: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub genre: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub year: Option<Option<i32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub label: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub key: Option<Option<Key>>,
}

/// `tracks_update` input.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackUpdate {
    pub uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub colour: Option<Option<Colour>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<OverridesUpdate>,
}

/// `tracks_tag` input.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagTracks {
    pub uids: Vec<String>,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

/// `tracks_set_content_hash` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetContentHash {
    pub uid: String,
    pub content_hash: String,
}

/// `tracks_set_content_hash` output: `uid` is the survivor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetContentHashResult {
    pub uid: String,
    pub merged_from: Vec<String>,
}

/// `tracks_set_analysis` input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetAnalysis {
    pub content_hash: String,
    pub summary: AnalysisSummary,
}

/// `tracks_set_stems` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetStems {
    pub content_hash: String,
    pub has_stems: bool,
}

/// `tracks_relocate` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relocate {
    pub uid: String,
    pub plugin_id: String,
    pub track_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileFacts>,
}

/// The source snapshot stored per track.
#[derive(Debug, Clone, PartialEq)]
struct SourceFields {
    title: String,
    artist: String,
    album: Option<String>,
    genre: Option<String>,
    year: Option<i32>,
    label: Option<String>,
    source_comment: Option<String>,
    duration_ms: Option<i64>,
    artwork: Option<String>,
    artwork_embedded: bool,
    bpm_hint: Option<f64>,
    key_hint: Option<String>,
    extra: Option<String>,
}

fn nonempty(s: Option<&str>, max: usize) -> Option<String> {
    s.map(|s| clip_chars(s.trim(), max)).filter(|s| !s.is_empty())
}

impl SourceFields {
    fn from_source(t: &SourceTrack, file: Option<&FileFacts>) -> SourceFields {
        let fallback = file.map(|f| file_name_of(&f.path)).unwrap_or_else(|| file_name_of(&t.id));
        let title = nonempty(Some(&t.title), 512).or_else(|| nonempty(Some(fallback), 512)).unwrap_or_else(|| clip_chars(&t.id, 512));
        let extra = Extra { remixer: nonempty(t.remixer.as_deref(), 256), track_number: t.track_number, ..Extra::default() };
        SourceFields {
            title,
            artist: clip_chars(t.artist.trim(), 512),
            album: nonempty(t.album.as_deref(), 512),
            genre: nonempty(t.genre.as_deref(), 128),
            year: t.year.filter(|y| (1000..=4009).contains(y)),
            label: nonempty(t.label.as_deref(), 256),
            source_comment: nonempty(t.comment.as_deref(), 1024),
            duration_ms: t.duration_sec.filter(|d| d.is_finite() && *d > 0.0).map(|d| (d * 1000.0).round() as i64),
            artwork: t.artwork.clone().filter(|a| !a.is_empty()),
            artwork_embedded: t.artwork_embedded == Some(true),
            bpm_hint: t.bpm.filter(|b| b.is_finite() && *b > 0.0),
            key_hint: t.key.clone().filter(|k| !k.is_empty() && k.chars().count() <= 16),
            extra: (!extra.is_empty()).then(|| serde_json::to_string(&extra).unwrap_or_default()),
        }
    }

    fn load(tx: &Tx, uid: &str) -> Result<SourceFields> {
        Ok(tx.conn().query_row(
            "SELECT title, artist, album, genre, year, label, source_comment, duration_ms, artwork, bpm_hint, key_hint, extra, artwork_embedded FROM tracks WHERE uid = ?1",
            [uid],
            |r| {
                Ok(SourceFields {
                    title: r.get(0)?,
                    artist: r.get(1)?,
                    album: r.get(2)?,
                    genre: r.get(3)?,
                    year: r.get(4)?,
                    label: r.get(5)?,
                    source_comment: r.get(6)?,
                    duration_ms: r.get(7)?,
                    artwork: r.get(8)?,
                    bpm_hint: r.get(9)?,
                    key_hint: r.get(10)?,
                    extra: r.get(11)?,
                    artwork_embedded: r.get(12)?,
                })
            },
        )?)
    }

    fn store(&self, tx: &Tx, uid: &str) -> Result<()> {
        tx.conn().execute(
            "UPDATE tracks SET title = ?2, artist = ?3, album = ?4, genre = ?5, year = ?6, label = ?7, source_comment = ?8,
                    duration_ms = ?9, artwork = ?10, bpm_hint = ?11, key_hint = ?12, extra = ?13, artwork_embedded = ?14 WHERE uid = ?1",
            params![
                uid,
                self.title,
                self.artist,
                self.album,
                self.genre,
                self.year,
                self.label,
                self.source_comment,
                self.duration_ms,
                self.artwork,
                self.bpm_hint,
                self.key_hint,
                self.extra,
                self.artwork_embedded
            ],
        )?;
        Ok(())
    }
}

const TRACK_COLUMNS: &str = "uid, identity, content_hash, eff_title, eff_artist, eff_album, eff_genre, eff_year, eff_label, source_comment,
    duration_ms, eff_bpm, eff_key, artwork, bpm_hint, key_hint, extra, overrides, bpm, key_tonic, key_mode, energy, loudness_lufs,
    grid_trust, beats_per_bar, analyzed_at, analysis_version, rating, colour, comment, total_plays, last_played_at, has_stems,
    has_cues, has_edits, grid_locked, missing, added_at, updated_at, downbeat_index, artwork_embedded, key_confidence";

fn track_from_row(r: &Row) -> rusqlite::Result<Track> {
    let identity: String = r.get(1)?;
    let key_tonic: Option<u8> = r.get(19)?;
    let key_mode: Option<String> = r.get(20)?;
    let analyzed_at: Option<i64> = r.get(25)?;
    let extra: Option<String> = r.get(16)?;
    let overrides: String = r.get(17)?;
    Ok(Track {
        uid: r.get(0)?,
        identity: match identity.as_str() {
            "content" => Identity::Content,
            "stale" => Identity::Stale,
            _ => Identity::Provisional,
        },
        content_hash: r.get(2)?,
        locations: Vec::new(),
        meta: Meta {
            title: r.get(3)?,
            artist: r.get(4)?,
            album: r.get(5)?,
            genre: r.get(6)?,
            year: r.get(7)?,
            label: r.get(8)?,
            source_comment: r.get(9)?,
            duration_ms: r.get::<_, Option<i64>>(10)?.map(|d| d.max(0) as u64),
            bpm: r.get(11)?,
            key: r.get::<_, Option<i64>>(12)?.and_then(key_from_code),
            artwork: r.get(13)?,
            artwork_embedded: r.get(40)?,
            bpm_hint: r.get(14)?,
            key_hint: r.get(15)?,
            extra: extra.and_then(|e| serde_json::from_str(&e).ok()),
        },
        overrides: Tx::override_fields(&overrides),
        analysis: match analyzed_at {
            Some(at) => Some(AnalysisSummary {
                bpm: r.get(18)?,
                key: match (key_tonic, key_mode) {
                    (Some(tonic), Some(mode)) => Some(Key { tonic, mode: mode_parse(&mode) }),
                    _ => None,
                },
                key_confidence: r.get(41)?,
                energy: r.get(21)?,
                loudness_lufs: r.get(22)?,
                grid_trust: r.get(23)?,
                beats_per_bar: r.get(24)?,
                downbeat_index: r.get(39)?,
                analyzed_at: ms_to_rfc3339(at),
                analysis_version: r.get(26)?,
            }),
            None => None,
        },
        user: UserFields {
            rating: r.get(27)?,
            colour: r.get::<_, Option<i64>>(28)?.and_then(Colour::from_index),
            comment: r.get(29)?,
            tags: Vec::new(),
        },
        stats: Stats { play_count: r.get::<_, i64>(30)?.max(0) as u64, last_played_at: r.get::<_, Option<i64>>(31)?.map(ms_to_rfc3339) },
        flags: Flags { has_stems: r.get(32)?, has_cues: r.get(33)?, has_edits: r.get(34)?, grid_locked: r.get(35)?, missing: r.get(36)? },
        added_at: ms_to_rfc3339(r.get(37)?),
        updated_at: ms_to_rfc3339(r.get(38)?),
    })
}

/// Loads full tracks for uids that exist (no alias resolution), in the given order.
pub(crate) fn load_tracks(tx: &Tx, uids: &[String]) -> Result<Vec<Track>> {
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    let list = serde_json::to_string(uids)?;
    let conn = tx.conn();
    let mut by_uid: HashMap<String, Track> = HashMap::with_capacity(uids.len());
    let mut stmt = conn.prepare_cached(&format!("SELECT {TRACK_COLUMNS} FROM tracks WHERE uid IN (SELECT value FROM json_each(?1))"))?;
    for t in stmt.query_map([&list], track_from_row)? {
        let t = t?;
        by_uid.insert(t.uid.clone(), t);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT track, plugin_id, track_id, status, \"primary\", change_token, path, size_bytes, seen_at FROM track_locations
         WHERE track IN (SELECT value FROM json_each(?1)) ORDER BY track, \"primary\" DESC, plugin_id, track_id",
    )?;
    let rows = stmt.query_map([&list], |r| {
        let status: String = r.get(3)?;
        let path: Option<String> = r.get(6)?;
        let size: Option<i64> = r.get(7)?;
        Ok((
            r.get::<_, String>(0)?,
            Location {
                plugin_id: r.get(1)?,
                track_id: r.get(2)?,
                status: match status.as_str() {
                    "ok" => LocationStatus::Ok,
                    "missing" => LocationStatus::Missing,
                    _ => LocationStatus::Unavailable,
                },
                primary: r.get(4)?,
                change_token: r.get(5)?,
                file: path.map(|path| FileFacts { path, size_bytes: size.unwrap_or(0).max(0) as u64 }),
                seen_at: ms_to_rfc3339(r.get(8)?),
            },
        ))
    })?;
    for row in rows {
        let (track, loc) = row?;
        if let Some(t) = by_uid.get_mut(&track) {
            t.locations.push(loc);
        }
    }
    let mut stmt = conn.prepare_cached("SELECT track, tag FROM track_tags WHERE track IN (SELECT value FROM json_each(?1)) ORDER BY track, tag")?;
    let rows = stmt.query_map([&list], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (track, tag) = row?;
        if let Some(t) = by_uid.get_mut(&track) {
            t.user.tags.push(tag);
        }
    }
    Ok(uids.iter().filter_map(|u| by_uid.remove(u)).collect())
}

pub(crate) fn load_track(tx: &Tx, uid: &str) -> Result<Track> {
    match load_tracks(tx, &[uid.to_owned()])?.pop() {
        Some(t) => Ok(t),
        None => not_found(format!("no track {uid}")),
    }
}

pub(crate) fn check_location(plugin_id: &str, track_id: &str) -> Result<()> {
    if !is_plugin_id(plugin_id) {
        return invalid(format!("plugin id {plugin_id:?} is not valid"));
    }
    if track_id.is_empty() || track_id.chars().count() > 2048 {
        return invalid("track id must be 1-2048 characters");
    }
    Ok(())
}

fn check_hash(hash: &str) -> Result<()> {
    if is_content_hash(hash) {
        Ok(())
    } else {
        invalid(format!("content hash {hash:?} is not 64 lowercase hex digits"))
    }
}

pub(crate) fn location_owner(tx: &Tx, plugin_id: &str, track_id: &str) -> Result<Option<String>> {
    Ok(tx
        .conn()
        .prepare_cached("SELECT track FROM track_locations WHERE plugin_id = ?1 AND track_id = ?2")?
        .query_row([plugin_id, track_id], |r| r.get(0))
        .optional()?)
}

/// Re-points every user-owned row from `loser` to `survivor`, combines fields and deletes the
/// loser, leaving an alias (docs/library.md, Merge).
fn merge(tx: &Tx, survivor: &str, loser: &str) -> Result<()> {
    let c = tx.conn();
    // Locations: union, the survivor's primary stays.
    c.execute("UPDATE track_locations SET track = ?1, \"primary\" = 0 WHERE track = ?2", params![survivor, loser])?;
    // User fields: the survivor's unless empty.
    c.execute(
        "UPDATE tracks SET
            rating = CASE WHEN rating = 0 THEN (SELECT rating FROM tracks WHERE uid = ?2) ELSE rating END,
            colour = coalesce(colour, (SELECT colour FROM tracks WHERE uid = ?2)),
            comment = CASE WHEN comment = '' THEN (SELECT comment FROM tracks WHERE uid = ?2) ELSE comment END,
            overrides = (SELECT json_patch(l.overrides, s.overrides) FROM tracks s, tracks l WHERE s.uid = ?1 AND l.uid = ?2),
            play_count = play_count + (SELECT play_count FROM tracks WHERE uid = ?2),
            imported_play_count = imported_play_count + (SELECT imported_play_count FROM tracks WHERE uid = ?2),
            last_played_at = max(coalesce(last_played_at, 0), coalesce((SELECT last_played_at FROM tracks WHERE uid = ?2), 0)),
            has_stems = has_stems OR (SELECT has_stems FROM tracks WHERE uid = ?2)
         WHERE uid = ?1",
        params![survivor, loser],
    )?;
    c.execute("UPDATE tracks SET last_played_at = NULL WHERE uid = ?1 AND last_played_at = 0", [survivor])?;
    // Analysis summary: the survivor's, else the loser's (it describes the same audio).
    c.execute(
        "UPDATE tracks SET (bpm, key_tonic, key_mode, key_confidence, energy, loudness_lufs, grid_trust, beats_per_bar, downbeat_index, analyzed_at, analysis_version) =
            (SELECT bpm, key_tonic, key_mode, key_confidence, energy, loudness_lufs, grid_trust, beats_per_bar, downbeat_index, analyzed_at, analysis_version FROM tracks WHERE uid = ?2)
         WHERE uid = ?1 AND analyzed_at IS NULL",
        params![survivor, loser],
    )?;
    // Tags.
    c.execute("INSERT OR IGNORE INTO track_tags (track, tag) SELECT ?1, tag FROM track_tags WHERE track = ?2", params![survivor, loser])?;
    // Crate entries: keep the loser's position where the survivor is not already in the crate.
    let crates: Vec<String> = c.prepare("SELECT crate FROM crate_entries WHERE track = ?1")?.query_map([loser], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    c.execute(
        "UPDATE crate_entries SET track = ?1 WHERE track = ?2 AND crate NOT IN (SELECT crate FROM crate_entries WHERE track = ?1)",
        params![survivor, loser],
    )?;
    // History and clip source refs.
    c.execute("UPDATE history_plays SET track = ?1 WHERE track = ?2", params![survivor, loser])?;
    c.execute("UPDATE clips SET source_track = ?1 WHERE source_track = ?2", params![survivor, loser])?;
    // Cues: de-duplicated by kind, index and position within 1 ms; the survivor's wins, and so
    // does its active loop.
    c.execute(
        "UPDATE cues SET active_loop = 0 WHERE track = ?2 AND EXISTS (SELECT 1 FROM cues s WHERE s.track = ?1 AND s.active_loop = 1)",
        params![survivor, loser],
    )?;
    c.execute(
        "UPDATE cues SET track = ?1 WHERE track = ?2 AND NOT EXISTS (
            SELECT 1 FROM cues s WHERE s.track = ?1 AND s.kind = cues.kind AND (
                cues.kind = 'cue' OR
                (cues.kind IN ('hot', 'loop') AND s.\"index\" = cues.\"index\") OR
                (cues.kind = 'memory' AND abs(s.position_ms - cues.position_ms) <= 1)))",
        params![survivor, loser],
    )?;
    // Grid override: the survivor's, else the loser's.
    c.execute("UPDATE OR IGNORE grid_overrides SET track = ?1 WHERE track = ?2", params![survivor, loser])?;
    // Edit lists: appended after the survivor's.
    c.execute(
        "UPDATE edit_lists SET track = ?1, position = position + (SELECT count(*) FROM edit_lists WHERE track = ?1) WHERE track = ?2",
        params![survivor, loser],
    )?;
    // The loser goes; its uid and every alias to it now name the survivor.
    c.execute("UPDATE track_aliases SET uid = ?1 WHERE uid = ?2", params![survivor, loser])?;
    c.execute("INSERT OR REPLACE INTO track_aliases (old_uid, uid) VALUES (?2, ?1)", params![survivor, loser])?;
    c.execute("DELETE FROM tracks WHERE uid = ?1", [loser])?;
    for crate_uid in crates {
        crate::crates::densify_entries(tx, &crate_uid)?;
        tx.area(Area::Crates);
    }
    tx.area(Area::History);
    tx.merged(loser, survivor);
    tx.removed(loser);
    tx.touch_track(survivor)?;
    crate::cues::recompute_beats(tx, survivor)?;
    Ok(())
}

/// `tracks_set_content_hash`, also telling whether a moved file was re-linked: the merged track
/// brought an `ok` location of a source where the survivor's location was `missing`; the missing
/// one is removed and the found one takes its place (docs/library.md, Moved files).
pub(crate) fn set_content_hash(tx: &Tx, input: &SetContentHash) -> Result<(SetContentHashResult, bool)> {
    tx.require_write()?;
    check_hash(&input.content_hash)?;
    let uid = tx.resolve(&input.uid)?;
    let (current, added_at): (Option<String>, i64) =
        tx.conn().query_row("SELECT content_hash, added_at FROM tracks WHERE uid = ?1", [&uid], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if current.as_deref() == Some(input.content_hash.as_str()) {
        let n = tx.conn().execute("UPDATE tracks SET identity = 'content' WHERE uid = ?1 AND identity <> 'content'", [&uid])?;
        if n > 0 {
            tx.touch_track(&uid)?;
        }
        return Ok((SetContentHashResult { uid, merged_from: Vec::new() }, false));
    }
    if current.is_some() {
        // The audio was replaced: the old analysis describes other audio. Cues stay.
        tx.conn().execute(
            "UPDATE tracks SET content_hash = NULL, bpm = NULL, key_tonic = NULL, key_mode = NULL, key_confidence = NULL, energy = NULL, loudness_lufs = NULL,
                    grid_trust = NULL, beats_per_bar = NULL, downbeat_index = NULL, analyzed_at = NULL, analysis_version = NULL, has_stems = 0 WHERE uid = ?1",
            [&uid],
        )?;
    }
    let other: Option<(String, i64)> = tx
        .conn()
        .query_row("SELECT uid, added_at FROM tracks WHERE content_hash = ?1", [&input.content_hash], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    match other {
        None => {
            tx.conn().execute("UPDATE tracks SET content_hash = ?2, identity = 'content' WHERE uid = ?1", params![uid, input.content_hash])?;
            tx.touch_track(&uid)?;
            Ok((SetContentHashResult { uid, merged_from: Vec::new() }, false))
        }
        Some((other_uid, other_added)) => {
            let survivor_is_other = (other_added, other_uid.as_str()) < (added_at, uid.as_str());
            let (survivor, loser) = if survivor_is_other { (other_uid, uid) } else { (uid, other_uid) };
            tx.conn().execute("UPDATE tracks SET content_hash = NULL WHERE uid = ?1", [&loser])?;
            tx.conn().execute("UPDATE tracks SET content_hash = ?2, identity = 'content' WHERE uid = ?1", params![survivor, input.content_hash])?;
            let found: Vec<(String, String)> = tx
                .conn()
                .prepare("SELECT plugin_id, track_id FROM track_locations WHERE track = ?1 AND status = 'ok'")?
                .query_map([&loser], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            merge(tx, &survivor, &loser)?;
            let relinked = relink(tx, &survivor, &found)?;
            Ok((SetContentHashResult { uid: survivor, merged_from: vec![loser] }, relinked))
        }
    }
}

/// After a merge: the survivor's `missing` locations of a source in which the merged track was
/// found are the same file before it moved. They go, and the found location takes the primary.
fn relink(tx: &Tx, survivor: &str, found: &[(String, String)]) -> Result<bool> {
    let mut relinked = false;
    for (plugin_id, track_id) in found {
        let lost: Vec<(String, bool)> = tx
            .conn()
            .prepare("SELECT track_id, \"primary\" FROM track_locations WHERE track = ?1 AND plugin_id = ?2 AND status = 'missing'")?
            .query_map(params![survivor, plugin_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if lost.is_empty() {
            continue;
        }
        relinked = true;
        tx.conn().execute("DELETE FROM track_locations WHERE track = ?1 AND plugin_id = ?2 AND status = 'missing'", params![survivor, plugin_id])?;
        if lost.iter().any(|(_, primary)| *primary) {
            tx.conn().execute("UPDATE track_locations SET \"primary\" = 1 WHERE plugin_id = ?1 AND track_id = ?2", params![plugin_id, track_id])?;
        }
    }
    if relinked {
        tx.touch_track(survivor)?;
    }
    Ok(relinked)
}

impl Tx<'_> {
    pub fn tracks_get(&self, input: &Uids) -> Result<TracksOut> {
        if input.uids.len() > 500 {
            return invalid("tracks_get takes at most 500 uids");
        }
        let mut resolved = Vec::with_capacity(input.uids.len());
        for uid in &input.uids {
            if let Some(u) = self.try_resolve(uid)? {
                if !resolved.contains(&u) {
                    resolved.push(u);
                }
            }
        }
        Ok(TracksOut { tracks: load_tracks(self, &resolved)? })
    }

    pub fn tracks_lookup(&self, input: &LookupTrack) -> Result<Track> {
        let uid: Option<String> = match input {
            LookupTrack::Location { plugin_id, track_id } => location_owner(self, plugin_id, track_id)?,
            LookupTrack::Hash { content_hash } => {
                self.conn().query_row("SELECT uid FROM tracks WHERE content_hash = ?1", [content_hash], |r| r.get(0)).optional()?
            }
        };
        match uid {
            Some(uid) => load_track(self, &uid),
            None => not_found("no track for that location or hash"),
        }
    }

    pub fn tracks_ensure(&self, input: &EnsureTrack) -> Result<Track> {
        self.require_write()?;
        let EnsureTrack { plugin_id, track, file } = input;
        check_location(plugin_id, &track.id)?;
        if let Some(token) = &track.content_change_token {
            if token.is_empty() || token.chars().count() > 128 {
                return invalid("contentChangeToken must be 1-128 characters");
            }
        }
        if track.artwork.is_some() && track.artwork_embedded == Some(true) {
            return invalid("artwork and artworkEmbedded exclude each other");
        }
        let now = now_ms();
        let source = SourceFields::from_source(track, file.as_ref());
        let mut owner = location_owner(self, plugin_id, &track.id)?;
        if owner.is_none() {
            if let Some(f) = file {
                // A file the library knew outside every source is now listed by one.
                if let Some(uid) = location_owner(self, FILE_PLUGIN, &f.path)? {
                    self.conn().execute(
                        "UPDATE track_locations SET plugin_id = ?1, track_id = ?2 WHERE plugin_id = ?3 AND track_id = ?4",
                        params![plugin_id, track.id, FILE_PLUGIN, f.path],
                    )?;
                    owner = Some(uid);
                }
            }
        }
        let path = file.as_ref().map(|f| f.path.clone());
        // Without file facts, the source's fileSize still makes the location a re-link candidate.
        let size = file.as_ref().map(|f| f.size_bytes).or(track.file_size).map(|s| s as i64);
        match owner {
            Some(uid) => {
                let old_source = SourceFields::load(self, &uid)?;
                let (old_token, identity): (Option<String>, String) = self.conn().query_row(
                    "SELECT l.change_token, t.identity FROM track_locations l JOIN tracks t ON t.uid = l.track WHERE l.plugin_id = ?1 AND l.track_id = ?2",
                    params![plugin_id, track.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let token_changed = track.content_change_token.is_some() && old_token.is_some() && track.content_change_token != old_token;
                self.conn().execute(
                    "UPDATE track_locations SET status = 'ok', change_token = coalesce(?3, change_token), path = coalesce(?4, path),
                            size_bytes = coalesce(?5, size_bytes), seen_at = ?6 WHERE plugin_id = ?1 AND track_id = ?2",
                    params![plugin_id, track.id, track.content_change_token, path, size, now],
                )?;
                let mut changed = old_source != source || token_changed;
                if old_source != source {
                    source.store(self, &uid)?;
                }
                if token_changed && identity == "content" {
                    self.conn().execute("UPDATE tracks SET identity = 'stale' WHERE uid = ?1", [&uid])?;
                    changed = true;
                }
                if changed {
                    self.touch_track(&uid)?;
                } else {
                    self.refresh_track(&uid)?;
                }
                load_track(self, &uid)
            }
            None => {
                let uid = new_uid();
                self.conn().execute(
                    "INSERT INTO tracks (uid, identity, title, artist, eff_title, eff_artist, added_at, updated_at) VALUES (?1, 'provisional', ?2, ?3, ?2, ?3, ?4, ?4)",
                    params![uid, source.title, source.artist, now],
                )?;
                source.store(self, &uid)?;
                self.conn().execute(
                    "INSERT INTO track_locations (plugin_id, track_id, track, status, \"primary\", change_token, path, size_bytes, seen_at)
                     VALUES (?1, ?2, ?3, 'ok', 1, ?4, ?5, ?6, ?7)",
                    params![plugin_id, track.id, uid, track.content_change_token, path, size, now],
                )?;
                self.refresh_track(&uid)?;
                self.added(&uid);
                load_track(self, &uid)
            }
        }
    }

    pub fn tracks_update(&self, input: &TrackUpdate) -> Result<Track> {
        self.require_write()?;
        let uid = self.resolve(&input.uid)?;
        if let Some(rating) = input.rating {
            if rating > 5 {
                return invalid("rating must be 0-5");
            }
            self.conn().execute("UPDATE tracks SET rating = ?2 WHERE uid = ?1", params![uid, rating])?;
        }
        if let Some(colour) = input.colour {
            self.conn().execute("UPDATE tracks SET colour = ?2 WHERE uid = ?1", params![uid, colour.map(Colour::index)])?;
        }
        if let Some(comment) = &input.comment {
            if comment.chars().count() > 1024 {
                return invalid("comment is longer than 1024 characters");
            }
            self.conn().execute("UPDATE tracks SET comment = ?2 WHERE uid = ?1", params![uid, comment])?;
        }
        if let Some(o) = &input.overrides {
            let json: String = self.conn().query_row("SELECT overrides FROM tracks WHERE uid = ?1", [&uid], |r| r.get(0))?;
            let mut map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&json).unwrap_or_default();
            let mut text = |name: &str, v: &Option<Option<String>>, max: usize, may_be_empty: bool| -> Result<()> {
                match v {
                    None => {}
                    Some(None) => {
                        map.remove(name);
                    }
                    Some(Some(s)) => {
                        if (!may_be_empty && s.is_empty()) || s.chars().count() > max {
                            return invalid(format!("{name} override must be {}-{max} characters", if may_be_empty { 0 } else { 1 }));
                        }
                        map.insert(name.to_owned(), serde_json::Value::String(s.clone()));
                    }
                }
                Ok(())
            };
            text("title", &o.title, 512, false)?;
            text("artist", &o.artist, 512, true)?;
            text("album", &o.album, 512, true)?;
            text("genre", &o.genre, 128, true)?;
            text("label", &o.label, 256, true)?;
            match o.year {
                None => {}
                Some(None) => {
                    map.remove("year");
                }
                Some(Some(y)) => {
                    if !(1000..=4009).contains(&y) {
                        return invalid("year override must be 1000-4009");
                    }
                    map.insert("year".into(), y.into());
                }
            }
            match o.key {
                None => {}
                Some(None) => {
                    map.remove("key");
                }
                Some(Some(k)) => {
                    check_key(&k)?;
                    map.insert("key".into(), serde_json::to_value(k)?);
                }
            }
            self.conn().execute("UPDATE tracks SET overrides = ?2 WHERE uid = ?1", params![uid, serde_json::Value::Object(map).to_string()])?;
        }
        self.touch_track(&uid)?;
        load_track(self, &uid)
    }

    pub fn tracks_tag(&self, input: &TagTracks) -> Result<Updated> {
        self.require_write()?;
        for tag in input.add.iter().chain(&input.remove) {
            let known: Option<String> = self.conn().query_row("SELECT uid FROM tags WHERE uid = ?1", [tag], |r| r.get(0)).optional()?;
            if known.is_none() {
                return not_found(format!("no tag {tag}"));
            }
        }
        let mut updated = 0;
        for uid in &input.uids {
            let uid = self.resolve(uid)?;
            let mut changes = 0;
            for tag in &input.add {
                changes += self.conn().prepare_cached("INSERT OR IGNORE INTO track_tags (track, tag) VALUES (?1, ?2)")?.execute([&uid, tag])?;
            }
            for tag in &input.remove {
                changes += self.conn().prepare_cached("DELETE FROM track_tags WHERE track = ?1 AND tag = ?2")?.execute([&uid, tag])?;
            }
            if changes > 0 {
                updated += 1;
                self.touch_track(&uid)?;
                self.area(Area::Tags);
            }
        }
        Ok(Updated { updated })
    }

    pub fn tracks_set_content_hash(&self, input: &SetContentHash) -> Result<SetContentHashResult> {
        set_content_hash(self, input).map(|(result, _)| result)
    }

    pub fn tracks_set_analysis(&self, input: &SetAnalysis) -> Result<UidArg> {
        self.require_write()?;
        check_hash(&input.content_hash)?;
        let s = &input.summary;
        let in_range = |v: Option<f64>, lo: f64, hi: f64| v.is_none_or(|v| v.is_finite() && v >= lo && v <= hi);
        if !in_range(s.bpm, 20.0, 400.0)
            || !in_range(s.energy, 0.0, 1.0)
            || !in_range(s.loudness_lufs, -70.0, 6.0)
            || !in_range(s.grid_trust, 0.0, 1.0)
            || !in_range(s.key_confidence, 0.0, 1.0)
            || s.key.is_some() != s.key_confidence.is_some()
            || s.beats_per_bar.is_some_and(|b| !(2..=12).contains(&b))
            || s.beats_per_bar.is_some() != s.downbeat_index.is_some()
            || s.analysis_version < 1
        {
            return invalid("analysis summary value out of range");
        }
        if let Some(k) = &s.key {
            check_key(k)?;
        }
        let analyzed_at = parse_rfc3339(&s.analyzed_at, "analyzed_at")?;
        let uid: Option<String> = self.conn().query_row("SELECT uid FROM tracks WHERE content_hash = ?1", [&input.content_hash], |r| r.get(0)).optional()?;
        let Some(uid) = uid else { return not_found(format!("no track with hash {}", input.content_hash)) };
        self.conn().execute(
            "UPDATE tracks SET bpm = ?2, key_tonic = ?3, key_mode = ?4, energy = ?5, loudness_lufs = ?6, grid_trust = ?7, beats_per_bar = ?8,
                    downbeat_index = ?11, analyzed_at = ?9, analysis_version = ?10, key_confidence = ?12 WHERE uid = ?1",
            params![
                uid,
                s.bpm,
                s.key.map(|k| k.tonic),
                s.key.map(|k| mode_str(k.mode)),
                s.energy,
                s.loudness_lufs,
                s.grid_trust,
                s.beats_per_bar,
                analyzed_at,
                s.analysis_version,
                s.downbeat_index,
                s.key_confidence
            ],
        )?;
        self.touch_track(&uid)?;
        Ok(UidArg { uid })
    }

    pub fn tracks_set_stems(&self, input: &SetStems) -> Result<UidArg> {
        self.require_write()?;
        check_hash(&input.content_hash)?;
        let uid: Option<String> = self.conn().query_row("SELECT uid FROM tracks WHERE content_hash = ?1", [&input.content_hash], |r| r.get(0)).optional()?;
        let Some(uid) = uid else { return not_found(format!("no track with hash {}", input.content_hash)) };
        let n = self.conn().execute("UPDATE tracks SET has_stems = ?2 WHERE uid = ?1 AND has_stems <> ?2", params![uid, input.has_stems])?;
        if n > 0 {
            self.touch_track(&uid)?;
        }
        Ok(UidArg { uid })
    }

    pub fn tracks_relocate(&self, input: &Relocate) -> Result<Track> {
        self.require_write()?;
        check_location(&input.plugin_id, &input.track_id)?;
        let uid = self.resolve(&input.uid)?;
        if let Some(owner) = location_owner(self, &input.plugin_id, &input.track_id)? {
            if owner != uid {
                return invalid(format!("{} {} already belongs to track {owner}", input.plugin_id, input.track_id));
            }
        }
        let now = now_ms();
        let path = input.file.as_ref().map(|f| f.path.clone());
        let size = input.file.as_ref().map(|f| f.size_bytes as i64);
        let c = self.conn();
        c.execute("DELETE FROM track_locations WHERE track = ?1 AND \"primary\" = 1 AND NOT (plugin_id = ?2 AND track_id = ?3)", params![uid, input.plugin_id, input.track_id])?;
        c.execute("UPDATE track_locations SET \"primary\" = 0 WHERE track = ?1", [&uid])?;
        c.execute(
            "INSERT INTO track_locations (plugin_id, track_id, track, status, \"primary\", path, size_bytes, seen_at) VALUES (?1, ?2, ?3, 'ok', 1, ?4, ?5, ?6)
             ON CONFLICT (plugin_id, track_id) DO UPDATE SET \"primary\" = 1, status = 'ok', path = coalesce(excluded.path, path),
                size_bytes = coalesce(excluded.size_bytes, size_bytes), seen_at = excluded.seen_at",
            params![input.plugin_id, input.track_id, uid, path, size, now],
        )?;
        // The new file is unverified until it is hashed again.
        c.execute("UPDATE tracks SET identity = 'stale' WHERE uid = ?1 AND identity = 'content'", [&uid])?;
        self.touch_track(&uid)?;
        load_track(self, &uid)
    }

    pub fn tracks_remove(&self, input: &Uids) -> Result<Removed> {
        self.require_write()?;
        let mut removed = 0;
        for uid in &input.uids {
            let Some(uid) = self.try_resolve(uid)? else { continue };
            let crates: Vec<String> = self.conn().prepare("SELECT crate FROM crate_entries WHERE track = ?1")?.query_map([&uid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            let had_tags: bool = self.conn().query_row("SELECT EXISTS (SELECT 1 FROM track_tags WHERE track = ?1)", [&uid], |r| r.get(0))?;
            self.conn().execute("DELETE FROM track_aliases WHERE uid = ?1", [&uid])?;
            self.conn().execute("DELETE FROM tracks WHERE uid = ?1", [&uid])?;
            for c in &crates {
                crate::crates::densify_entries(self, c)?;
            }
            if !crates.is_empty() {
                self.area(Area::Crates);
            }
            if had_tags {
                self.area(Area::Tags);
            }
            self.removed(&uid);
            removed += 1;
        }
        Ok(Removed { removed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_fields_follow_the_schema_limits() {
        let t = SourceTrack {
            id: "music/a.flac".into(),
            title: "".into(),
            artist: "Nova Field".into(),
            year: Some(99),
            genre: Some("x".repeat(300)),
            key: Some("a very long key text".into()),
            duration_sec: Some(372.4996),
            ..SourceTrack::default()
        };
        let s = SourceFields::from_source(&t, None);
        assert_eq!(s.title, "a.flac");
        assert_eq!(s.year, None);
        assert_eq!(s.genre.unwrap().chars().count(), 128);
        assert_eq!(s.key_hint, None);
        assert_eq!(s.duration_ms, Some(372500));
    }
}
