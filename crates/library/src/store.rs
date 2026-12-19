//! Opening the database: connections, migrations, backups, corruption recovery and the
//! background watcher that announces other processes' writes (docs/library.md, Storage).

use crate::error::{err, ErrorCode, LibraryError, Result};
use crate::types::{LibraryEvent, RestoredFrom};
use crate::util::{is_uid, ms_to_rfc3339, new_uid, now_ms};
use chrono::{NaiveDateTime, Utc};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Numbered forward-only migrations; each runs in one transaction.
const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../migrations/0001_initial.sql")),
    (2, include_str!("../migrations/0002_artwork_embedded.sql")),
    (3, include_str!("../migrations/0003_key_confidence.sql")),
];

pub(crate) fn latest_version() -> u32 {
    MIGRATIONS.last().map(|m| m.0).unwrap_or(0)
}

const DAILY_KEEP: usize = 7;
const PRE_MIGRATION_KEEP: usize = 3;
pub(crate) const BACKUP_INTERVAL_MS: i64 = 24 * 3600 * 1000;
const DEFAULT_CATEGORIES: [&str; 3] = ["Genre", "Components", "Situation"];

/// The open connections of one database file.
pub(crate) struct Db {
    pub writer: Option<Mutex<Connection>>,
    pub readers: Mutex<Vec<Connection>>,
    pub watcher: Mutex<Watcher>,
}

/// The connection the background thread polls `PRAGMA data_version` on.
pub(crate) struct Watcher {
    pub conn: Connection,
    pub data_version: Option<i64>,
}

/// Files beside `library.db`.
#[derive(Debug, Clone)]
pub(crate) struct Paths {
    pub db: PathBuf,
    pub dir: PathBuf,
    pub clips: PathBuf,
    pub incoming: PathBuf,
    pub backups: PathBuf,
}

impl Paths {
    pub fn new(db: &Path) -> Paths {
        let dir = db.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        Paths { db: db.to_path_buf(), clips: dir.join("clips"), incoming: dir.join("clips").join(".incoming"), backups: dir.join("backups"), dir }
    }
}

fn timestamp_now() -> String {
    Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

fn parse_timestamp(s: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%SZ").ok().map(|t| t.and_utc().timestamp_millis())
}

pub(crate) fn configure(conn: &Connection, read_only: bool) -> Result<()> {
    conn.busy_timeout(Duration::from_millis(5000))?;
    if !read_only {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA cache_size = -32000; PRAGMA temp_store = MEMORY;")?;
    Ok(())
}

pub(crate) fn open_connection(path: &Path, read_only: bool) -> Result<Connection> {
    let flags = if read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI
    };
    let conn = Connection::open_with_flags(path, flags)?;
    configure(&conn, read_only)?;
    Ok(conn)
}

fn user_version(conn: &Connection) -> Result<u32> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))?)
}

/// `user_version` read through a read-only connection that sets no pragmas, so the file is not
/// changed; None when there is no readable database there (recovery decides what to do).
fn peek_user_version(db: &Path) -> Option<u32> {
    if !db.exists() {
        return None;
    }
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    user_version(&conn).ok()
}

/// A capture in `clips/.incoming/` untouched for this long was abandoned: the engine writes a
/// capture in one go and the app registers it with `clips_add_captured` straight after, so a
/// younger file may belong to another process that has the library open.
const STALE_CAPTURE: Duration = Duration::from_secs(3600);

/// Deletes the captures that never reached `clips_add_captured`.
fn remove_stale_captures(incoming: &Path) -> Result<()> {
    for entry in fs::read_dir(incoming)?.filter_map(|e| e.ok()) {
        let Ok(meta) = entry.metadata() else { continue };
        let age = meta.modified().ok().and_then(|m| m.elapsed().ok());
        if meta.is_file() && age.is_some_and(|a| a >= STALE_CAPTURE) {
            match fs::remove_file(entry.path()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
    }
    Ok(())
}

/// `PRAGMA quick_check` (or `integrity_check`) answers `ok`.
fn check(conn: &Connection, pragma: &str) -> bool {
    let mut stmt = match conn.prepare(&format!("PRAGMA {pragma}")) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let rows: std::result::Result<Vec<String>, _> = stmt.query_map([], |r| r.get::<_, String>(0)).and_then(|r| r.collect());
    matches!(rows.as_deref(), Ok([ok]) if ok == "ok")
}

/// One backup file in `backups/`.
#[derive(Debug, Clone)]
struct BackupFile {
    path: PathBuf,
    name: String,
    created_ms: i64,
    pre_migration: bool,
}

fn list_backups(dir: &Path) -> Vec<BackupFile> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<BackupFile> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_prefix("library-")?.strip_suffix(".db")?;
            let (pre_migration, ts) = match stem.strip_prefix("pre-migration-v") {
                Some(rest) => (true, rest.split_once('-')?.1),
                None => (false, stem),
            };
            Some(BackupFile { path: e.path(), created_ms: parse_timestamp(ts)?, name, pre_migration })
        })
        .collect();
    out.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then(b.name.cmp(&a.name)));
    out
}

/// Online backup of `conn` into `backups/`, then pruning to the retention counts.
pub(crate) fn backup(conn: &Connection, paths: &Paths, pre_migration_of: Option<u32>) -> Result<PathBuf> {
    fs::create_dir_all(&paths.backups)?;
    let ts = timestamp_now();
    let name = match pre_migration_of {
        Some(v) => format!("library-pre-migration-v{v}-{ts}.db"),
        None => format!("library-{ts}.db"),
    };
    let target = paths.backups.join(name);
    let partial = target.with_extension("partial");
    let _ = fs::remove_file(&partial);
    conn.backup(rusqlite::MAIN_DB, &partial, None)?;
    fs::rename(&partial, &target)?;
    let all = list_backups(&paths.backups);
    for (keep, pre) in [(DAILY_KEEP, false), (PRE_MIGRATION_KEEP, true)] {
        for old in all.iter().filter(|b| b.pre_migration == pre).skip(keep) {
            fs::remove_file(&old.path)?;
        }
    }
    Ok(target)
}

/// Milliseconds of the newest daily backup, if any.
pub(crate) fn newest_daily_backup_ms(paths: &Paths) -> Option<i64> {
    list_backups(&paths.backups).into_iter().find(|b| !b.pre_migration).map(|b| b.created_ms)
}

/// A write that adds this many tracks refreshes the query planner's statistics.
pub(crate) const ANALYZE_AFTER_ADDED: usize = 1000;

/// Approximate `ANALYZE` (bounded work) so the planner picks selective indexes, e.g. a tempo
/// range over a key set.
pub(crate) fn refresh_statistics(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA analysis_limit = 400; ANALYZE;")?;
    Ok(())
}

fn migrate(conn: &mut Connection, from: u32) -> Result<()> {
    for (version, sql) in MIGRATIONS.iter().filter(|m| m.0 > from) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}

fn seed(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("INSERT OR IGNORE INTO meta (key, value) VALUES ('revision', 0), ('created_at', ?1)", params![now_ms()])?;
    let categories: i64 = tx.query_row("SELECT count(*) FROM tag_categories", [], |r| r.get(0))?;
    if categories == 0 {
        for (i, name) in DEFAULT_CATEGORIES.iter().enumerate() {
            tx.execute("INSERT INTO tag_categories (uid, name, position) VALUES (?1, ?2, ?3)", params![new_uid(), name, i as i64])?;
        }
    }
    tx.execute("INSERT INTO meta (key, value) VALUES ('app_version_last_open', ?1) ON CONFLICT (key) DO UPDATE SET value = excluded.value", params![env!("CARGO_PKG_VERSION")])?;
    tx.commit()?;
    Ok(())
}

fn rename_with_sidecars(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to)?;
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", from.display()));
        if side.exists() {
            fs::rename(&side, PathBuf::from(format!("{}{suffix}", to.display())))?;
        }
    }
    Ok(())
}

/// Moves a damaged database aside and restores the newest backup that passes
/// `integrity_check`, or leaves no file (an empty library) when none does.
fn recover_file(paths: &Paths) -> Result<LibraryEvent> {
    let corrupt_name = format!("library.corrupt-{}.db", timestamp_now());
    let corrupt = paths.dir.join(&corrupt_name);
    rename_with_sidecars(&paths.db, &corrupt).map_err(|e| LibraryError::new(ErrorCode::Corrupt, format!("cannot move the damaged library aside: {}", e.message)))?;
    let mut restored_from = None;
    for b in list_backups(&paths.backups) {
        let ok = Connection::open_with_flags(&b.path, OpenFlags::SQLITE_OPEN_READ_ONLY).map(|c| check(&c, "integrity_check")).unwrap_or(false);
        if ok {
            fs::copy(&b.path, &paths.db).map_err(|e| LibraryError::new(ErrorCode::Corrupt, format!("cannot restore {}: {e}", b.name)))?;
            restored_from = Some(RestoredFrom { file: b.name.clone(), created_at: ms_to_rfc3339(b.created_ms) });
            break;
        }
    }
    Ok(LibraryEvent::Recovered { corrupt_copy: corrupt_name, restored_from })
}

/// The result of opening: connections and, when the file was replaced, the event to announce.
pub(crate) struct Opened {
    pub db: Db,
    pub recovered: Option<LibraryEvent>,
}

fn is_corruption(e: &LibraryError) -> bool {
    e.code == ErrorCode::Corrupt
}

/// Opens (creating, migrating, checking and recovering as needed) the database at `paths.db`.
pub(crate) fn open_db(paths: &Paths, read_only: bool, force_recovery: bool) -> Result<Opened> {
    if read_only {
        if !paths.db.exists() {
            return err(ErrorCode::NotFound, format!("no library at {}", paths.db.display()));
        }
        let conn = open_connection(&paths.db, true)?;
        let version = user_version(&conn)?;
        if version > latest_version() {
            return err(ErrorCode::SchemaTooNew, format!("library schema {version} is newer than this app ({})", latest_version()));
        }
        if version < latest_version() {
            return err(ErrorCode::ReadOnly, "the library needs an upgrade; open it writable once first");
        }
        let watcher = open_connection(&paths.db, true)?;
        return Ok(Opened { db: Db { writer: None, readers: Mutex::new(vec![conn]), watcher: Mutex::new(Watcher { conn: watcher, data_version: None }) }, recovered: None });
    }

    // A file from a newer app is refused before anything here can touch it or its folder.
    if let Some(version) = peek_user_version(&paths.db) {
        if version > latest_version() {
            return err(ErrorCode::SchemaTooNew, format!("library schema {version} is newer than this app ({})", latest_version()));
        }
    }
    for dir in [&paths.dir, &paths.clips, &paths.incoming, &paths.backups, &paths.dir.join("reports")] {
        fs::create_dir_all(dir)?;
    }
    remove_stale_captures(&paths.incoming)?;

    let mut recovered = None;
    if paths.db.exists() {
        let healthy = !force_recovery && open_connection(&paths.db, false).map(|c| check(&c, "quick_check")).unwrap_or_else(|e| !is_corruption(&e));
        if !healthy {
            recovered = Some(recover_file(paths)?);
        }
    }

    let mut conn = match open_connection(&paths.db, false) {
        Ok(c) => c,
        Err(e) if is_corruption(&e) && recovered.is_none() => {
            recovered = Some(recover_file(paths)?);
            open_connection(&paths.db, false)?
        }
        Err(e) => return Err(e),
    };
    let version = user_version(&conn)?;
    if version > latest_version() {
        return err(ErrorCode::SchemaTooNew, format!("library schema {version} is newer than this app ({})", latest_version()));
    }
    if version > 0 && version < latest_version() {
        backup(&conn, paths, Some(version))?;
    }
    migrate(&mut conn, version)?;
    seed(&mut conn)?;
    if version > 0 && newest_daily_backup_ms(paths).is_none_or(|t| now_ms() - t >= BACKUP_INTERVAL_MS) {
        backup(&conn, paths, None)?;
    }
    if recovered.is_some() {
        reregister_clips(&conn, paths)?;
    }
    conn.execute_batch("PRAGMA optimize = 0x10002;")?;
    let watcher = open_connection(&paths.db, false)?;
    Ok(Opened { db: Db { writer: Some(Mutex::new(conn)), readers: Mutex::new(Vec::new()), watcher: Mutex::new(Watcher { conn: watcher, data_version: None }) }, recovered })
}

/// After recovery: clip files the restored database does not know become imported clips named
/// by their file. Neither the engine's capture WAV nor the clip store's FLAC carries a tempo, so
/// `bpm` and `beats` are null until the DJ sets them (`clips_update`).
fn reregister_clips(conn: &Connection, paths: &Paths) -> Result<()> {
    let Ok(entries) = fs::read_dir(&paths.clips) else { return Ok(()) };
    for entry in entries.filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((uid, ext)) = name.rsplit_once('.') else { continue };
        if !is_uid(uid) || !(ext == "wav" || ext == "flac") {
            continue;
        }
        let known: Option<String> = conn.query_row("SELECT uid FROM clips WHERE uid = ?1 OR file = ?2", params![uid, name], |r| r.get(0)).optional()?;
        if known.is_some() {
            continue;
        }
        let Some(info) = crate::audio::probe(&entry.path()) else { continue };
        conn.execute(
            "INSERT INTO clips (uid, name, colour, file, format, sample_rate, channels, frames, bpm, beats, start_ms, beats_per_bar,
                                origin, imported_name, gain_db, created_at)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, NULL, NULL, 0, 4, 'imported', ?3, 0, ?8)",
            params![uid, crate::util::clip_chars(&name, 64), name, ext, info.sample_rate, info.channels, info.frames as i64, now_ms()],
        )?;
    }
    Ok(())
}
