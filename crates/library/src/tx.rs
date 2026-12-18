//! The transaction handle every library function runs on, and change tracking for
//! `library.changed`.

use crate::error::{err, not_found, ErrorCode, Result};
use crate::types::{Area, Key, LibraryEvent, Merged, OverrideField, TrackChanges};
use crate::util::{camelot_code, file_name_of, fold_opt, mode_parse};
use crate::Library;
use rusqlite::{params, Connection, OptionalExtension};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default)]
pub(crate) struct ChangeSet {
    added: BTreeSet<String>,
    updated: BTreeSet<String>,
    removed: BTreeSet<String>,
    merged: Vec<Merged>,
    areas: BTreeSet<Area>,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && self.removed.is_empty() && self.merged.is_empty() && self.areas.is_empty()
    }

    /// Tracks added by the transaction.
    pub fn added_count(&self) -> usize {
        self.added.len()
    }

    pub fn into_event(self, revision: u64) -> LibraryEvent {
        let removed = self.removed;
        let added: Vec<String> = self.added.into_iter().filter(|u| !removed.contains(u)).collect();
        let updated: Vec<String> = self.updated.into_iter().filter(|u| !removed.contains(u) && !added.contains(u)).collect();
        LibraryEvent::Changed {
            revision,
            external: false,
            tracks: Some(TrackChanges { added, updated, removed: removed.into_iter().collect() }),
            merged: Some(self.merged),
            areas: Some(self.areas.into_iter().collect()),
        }
    }
}

/// A transaction on the library. Every function of [`Library`] except the clip-store file moves
/// is available here with the same input and output; calls see the earlier calls' writes.
pub struct Tx<'a> {
    conn: &'a Connection,
    library: &'a Library,
    writable: bool,
    changes: RefCell<ChangeSet>,
    depth: Cell<u32>,
}

impl<'a> Tx<'a> {
    pub(crate) fn new(conn: &'a Connection, library: &'a Library, writable: bool) -> Tx<'a> {
        Tx { conn, library, writable, changes: RefCell::new(ChangeSet::default()), depth: Cell::new(0) }
    }

    pub(crate) fn conn(&self) -> &Connection {
        self.conn
    }

    pub(crate) fn library(&self) -> &Library {
        self.library
    }

    pub(crate) fn take_changes(&self) -> ChangeSet {
        std::mem::take(&mut self.changes.borrow_mut())
    }

    /// A nested transaction (a savepoint): an `Err` rolls back only the calls inside it.
    pub fn transaction<T>(&self, f: impl FnOnce(&Tx) -> Result<T>) -> Result<T> {
        self.require_write()?;
        let depth = self.depth.get() + 1;
        let name = format!("sp{depth}");
        self.conn.execute_batch(&format!("SAVEPOINT {name}"))?;
        let before = self.changes.borrow().clone();
        self.depth.set(depth);
        let out = f(self);
        self.depth.set(depth - 1);
        match out {
            Ok(v) => {
                self.conn.execute_batch(&format!("RELEASE {name}"))?;
                Ok(v)
            }
            Err(e) => {
                self.conn.execute_batch(&format!("ROLLBACK TO {name}; RELEASE {name}"))?;
                *self.changes.borrow_mut() = before;
                Err(e)
            }
        }
    }

    pub(crate) fn require_write(&self) -> Result<()> {
        if self.writable {
            Ok(())
        } else {
            err(ErrorCode::ReadOnly, "this call needs a write transaction")
        }
    }

    pub(crate) fn added(&self, uid: &str) {
        self.changes.borrow_mut().added.insert(uid.to_owned());
    }

    pub(crate) fn updated(&self, uid: &str) {
        self.changes.borrow_mut().updated.insert(uid.to_owned());
    }

    pub(crate) fn removed(&self, uid: &str) {
        self.changes.borrow_mut().removed.insert(uid.to_owned());
    }

    pub(crate) fn merged(&self, from: &str, into: &str) {
        self.changes.borrow_mut().merged.push(Merged { from: from.to_owned(), into: into.to_owned() });
    }

    pub(crate) fn area(&self, area: Area) {
        self.changes.borrow_mut().areas.insert(area);
    }

    pub(crate) fn revision(&self) -> Result<u64> {
        read_revision(self.conn)
    }

    /// A track uid after alias resolution, or `not_found`.
    pub(crate) fn resolve(&self, uid: &str) -> Result<String> {
        match self.try_resolve(uid)? {
            Some(u) => Ok(u),
            None => not_found(format!("no track {uid}")),
        }
    }

    pub(crate) fn try_resolve(&self, uid: &str) -> Result<Option<String>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT uid FROM tracks WHERE uid = ?1
             UNION ALL SELECT a.uid FROM track_aliases a JOIN tracks t ON t.uid = a.uid WHERE a.old_uid = ?1 LIMIT 1",
        )?;
        Ok(stmt.query_row([uid], |r| r.get(0)).optional()?)
    }

    /// Recomputes a track's effective values, flags and search helpers from its stored data.
    pub(crate) fn refresh_track(&self, uid: &str) -> Result<()> {
        let conn = self.conn;
        let row = conn
            .prepare_cached(
                "SELECT title, artist, album, genre, year, label, overrides, bpm, key_tonic, key_mode, comment,
                        (SELECT CASE WHEN g.markers IS NOT NULL THEN json_extract(g.markers, '$[0].bpm') ELSE g.bpm END FROM grid_overrides g WHERE g.track = t.uid),
                        (SELECT locked FROM grid_overrides g WHERE g.track = t.uid),
                        EXISTS (SELECT 1 FROM cues c WHERE c.track = t.uid),
                        EXISTS (SELECT 1 FROM edit_lists e WHERE e.track = t.uid),
                        NOT EXISTS (SELECT 1 FROM track_locations l WHERE l.track = t.uid AND l.status = 'ok'),
                        (SELECT CASE WHEN path IS NOT NULL THEN path WHEN plugin_id = 'app.mint.studio.file' THEN track_id END
                         FROM track_locations l WHERE l.track = t.uid AND l.\"primary\" = 1),
                        (SELECT coalesce(group_concat(name, ' '), '') FROM (SELECT g.name FROM track_tags tt JOIN tags g ON g.uid = tt.tag WHERE tt.track = t.uid ORDER BY g.name))
                 FROM tracks t WHERE uid = ?1",
            )?
            .query_row([uid], |r| {
                Ok(Derived {
                    title: r.get(0)?,
                    artist: r.get(1)?,
                    album: r.get(2)?,
                    genre: r.get(3)?,
                    year: r.get(4)?,
                    label: r.get(5)?,
                    overrides: r.get(6)?,
                    analysis_bpm: r.get(7)?,
                    key_tonic: r.get(8)?,
                    key_mode: r.get(9)?,
                    comment: r.get(10)?,
                    grid_bpm: r.get(11)?,
                    grid_locked: r.get::<_, Option<bool>>(12)?.unwrap_or(false),
                    has_cues: r.get(13)?,
                    has_edits: r.get(14)?,
                    missing: r.get(15)?,
                    primary: r.get(16)?,
                    tag_names: r.get(17)?,
                })
            })
            .optional()?;
        let Some(d) = row else { return not_found(format!("no track {uid}")) };
        let overrides: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&d.overrides).unwrap_or_default();
        let text = |field: &str, source: Option<String>| -> Option<String> {
            match overrides.get(field) {
                Some(v) => v.as_str().map(str::to_owned),
                None => source,
            }
            .filter(|s| !s.is_empty())
        };
        let eff_title = text("title", Some(d.title)).unwrap_or_default();
        let eff_artist = text("artist", Some(d.artist)).unwrap_or_default();
        let eff_album = text("album", d.album);
        let eff_genre = text("genre", d.genre);
        let eff_label = text("label", d.label);
        let eff_year = match overrides.get("year") {
            Some(v) => v.as_i64(),
            None => d.year,
        };
        let analysis_key = match (d.key_tonic, d.key_mode) {
            (Some(tonic), Some(mode)) => Some(Key { tonic, mode: mode_parse(&mode) }),
            _ => None,
        };
        let eff_key = match overrides.get("key") {
            Some(v) => serde_json::from_value::<Key>(v.clone()).ok(),
            None => analysis_key,
        };
        let eff_bpm = d.grid_bpm.or(d.analysis_bpm);
        let file_name = d.primary.as_deref().map(file_name_of).filter(|s| !s.is_empty()).map(str::to_owned);
        conn.prepare_cached(
            "UPDATE tracks SET eff_title = ?2, eff_artist = ?3, eff_album = ?4, eff_genre = ?5, eff_year = ?6, eff_label = ?7,
                    eff_bpm = ?8, eff_key = ?9, has_cues = ?10, has_edits = ?11, grid_locked = ?12, missing = ?13,
                    tag_names = ?14, file_name = ?15, f_title = ?16, f_artist = ?17, f_album = ?18, f_genre = ?19,
                    f_label = ?20, f_comment = ?21, f_file = ?22
             WHERE uid = ?1",
        )?
        .execute(params![
            uid,
            eff_title,
            eff_artist,
            eff_album,
            eff_genre,
            eff_year,
            eff_label,
            eff_bpm,
            eff_key.map(camelot_code),
            d.has_cues,
            d.has_edits,
            d.grid_locked,
            d.missing,
            d.tag_names,
            file_name,
            fold_opt(Some(&eff_title)),
            fold_opt(Some(&eff_artist)),
            fold_opt(eff_album.as_deref()),
            fold_opt(eff_genre.as_deref()),
            fold_opt(eff_label.as_deref()),
            fold_opt(Some(&d.comment)),
            fold_opt(file_name.as_deref()),
        ])?;
        Ok(())
    }

    /// Marks the track updated now and refreshes its derived columns.
    pub(crate) fn touch_track(&self, uid: &str) -> Result<()> {
        self.conn.prepare_cached("UPDATE tracks SET updated_at = ?2 WHERE uid = ?1")?.execute(params![uid, crate::util::now_ms()])?;
        self.refresh_track(uid)?;
        self.updated(uid);
        Ok(())
    }

    pub(crate) fn override_fields(json: &str) -> Vec<OverrideField> {
        let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
        let mut fields: Vec<OverrideField> = map.keys().filter_map(|k| serde_json::from_value(serde_json::Value::String(k.clone())).ok()).collect();
        fields.sort();
        fields
    }
}

struct Derived {
    title: String,
    artist: String,
    album: Option<String>,
    genre: Option<String>,
    year: Option<i64>,
    label: Option<String>,
    overrides: String,
    analysis_bpm: Option<f64>,
    key_tonic: Option<u8>,
    key_mode: Option<String>,
    comment: String,
    grid_bpm: Option<f64>,
    grid_locked: bool,
    has_cues: bool,
    has_edits: bool,
    missing: bool,
    primary: Option<String>,
    tag_names: String,
}

pub(crate) fn read_revision(conn: &Connection) -> Result<u64> {
    let r: Option<i64> = conn.query_row("SELECT value FROM meta WHERE key = 'revision'", [], |r| r.get(0)).optional()?;
    Ok(r.unwrap_or(0).max(0) as u64)
}

pub(crate) fn bump_revision(conn: &Connection) -> Result<u64> {
    conn.execute("UPDATE meta SET value = value + 1 WHERE key = 'revision'", [])?;
    read_revision(conn)
}

/// True when another connection committed since the last call with this `last` value.
pub(crate) fn data_version_changed(conn: &Connection, last: &mut Option<i64>) -> bool {
    let Ok(v) = conn.pragma_query_value(None, "data_version", |r| r.get::<_, i64>(0)) else { return false };
    let changed = last.is_some_and(|old| old != v);
    *last = Some(v);
    changed
}
