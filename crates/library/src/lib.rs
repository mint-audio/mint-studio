//! Mint Studio's library: the DJ's collection in SQLite (docs/library.md).
//!
//! [`Library::open`] opens `library.db` (WAL, migrations, backups, corruption recovery). Every
//! function takes and returns the serde types of the `library-*` schemas, is synchronous and is
//! safe to call from any thread. [`Library::transaction`] runs several calls atomically through
//! a [`Tx`], which offers the same functions.

mod audio;
mod clip_import;
mod clips;
mod club;
mod crates;
mod cues;
mod edits;
mod error;
mod grid;
mod grids;
mod history;
mod host;
mod jobs;
mod pads;
mod query;
mod rekordbox;
mod rules;
mod scan;
mod sets;
mod store;
mod tags;
mod tracks;
mod tx;
mod types;
mod util;
mod volume;

pub use clip_import::ClipsImport;
pub use clips::{ClipUpdate, ClipsAddCaptured, ClipsOut};
pub use club::{ClubExport, ClubProfile, ClubScope, ExportItem, ExportItemAction, ExportReport, ExportTotals, ExportWarning, ExportWarningCode, RenderedFrom, SkipReason};
pub use crates::{CrateCreate, CrateUpdate, CratesAdd, CratesAddResult, CratesRemove};
pub use cues::CuesSaveDeck;
pub use edits::EditListsOut;
pub use error::{ErrorCode, LibraryError, Result};
pub use grids::{GridClear, GridLock, GridSaveDeck};
pub use host::{Host, Located, RenderEdit, StemsInfo};
pub use jobs::JobArg;
pub use scan::{HashItem, HashItems, HashNext, HashResult, HashResultOut, HashStart, ScanFail, ScanItem, ScanPage, ScanProgress, ScanStart, ScanStarted, SourceAvailability};
pub use rekordbox::{ExportScope, Lost, LostWhat, OnConflict, PathMap, RekordboxCounts, RekordboxExport, RekordboxImport, RekordboxReport, ReportDirection, ReportWarning, WarningCode, GridsMode};
pub use history::{HistorySessionSummary, RecordPlay, RecordPlayResult, Rename as HistoryRename, SessionsOut, SessionsQuery};
pub use pads::PresetsOut;
pub use sets::{SetSummary, SetsOut};
pub use tags::{CategoryCreate, TagCreate, TagUpdate};
pub use tracks::{EnsureTrack, LookupTrack, OverridesUpdate, Relocate, SetAnalysis, SetContentHash, SetContentHashResult, SetStems, SourceTrack, TagTracks, TrackUpdate, FILE_PLUGIN, UNKNOWN_ARTIST};
pub use tx::Tx;
pub use types::*;
pub use util::{camelot, camelot_string};

use parking_lot::{Mutex, RwLock};
use rusqlite::TransactionBehavior;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::thread::ThreadId;
use std::time::{Duration, Instant};
use store::{Db, Paths};
use tx::ChangeSet;

/// Where the library lives and how to open it.
#[derive(Debug, Clone)]
pub struct OpenOptions {
    /// The `library.db` file; `clips/`, `backups/` and `reports/` sit beside it.
    pub path: PathBuf,
    /// Every write fails with `read_only`; never migrates or backs up.
    pub read_only: bool,
}

type Callback = Arc<dyn Fn(&LibraryEvent) + Send + Sync>;

pub(crate) struct Inner {
    paths: Paths,
    read_only: bool,
    db: RwLock<Option<Db>>,
    generation: AtomicU64,
    /// The thread inside `transaction`, so a nested call on it fails `busy` instead of waiting.
    owner: Mutex<Option<ThreadId>>,
    subscribers: Mutex<Vec<(u64, Callback)>>,
    next_subscriber: AtomicU64,
    /// Highest revision announced, local or external.
    announced: Mutex<u64>,
    recovered: Mutex<Option<LibraryEvent>>,
    /// A history session was opened by this handle (sessions open at the first counted play after app start).
    pub(crate) session_opened: AtomicBool,
    next_backup_check: Mutex<Instant>,
    jobs: Mutex<HashMap<String, Arc<jobs::JobCtl>>>,
    host: RwLock<Option<Arc<dyn Host>>>,
    /// State of the scans and hash jobs the app shell drives call by call.
    driven: Mutex<HashMap<String, scan::Driven>>,
}

/// The library handle. Cheap to share between threads (`Arc` inside).
#[derive(Clone)]
pub struct Library {
    inner: Arc<Inner>,
}

/// Dropping it ends the subscription.
pub struct Subscription {
    inner: Weak<Inner>,
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.subscribers.lock().retain(|(id, _)| *id != self.id);
        }
    }
}

const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const BACKUP_CHECK_INTERVAL: Duration = Duration::from_secs(600);

impl Library {
    /// Opens or creates the library at `options.path`.
    pub fn open(options: &OpenOptions) -> Result<Library> {
        let paths = Paths::new(&options.path);
        let opened = store::open_db(&paths, options.read_only, false)?;
        let revision = {
            let watcher = opened.db.watcher.lock();
            tx::read_revision(&watcher.conn)?
        };
        let inner = Arc::new(Inner {
            paths,
            read_only: options.read_only,
            db: RwLock::new(Some(opened.db)),
            generation: AtomicU64::new(0),
            owner: Mutex::new(None),
            subscribers: Mutex::new(Vec::new()),
            next_subscriber: AtomicU64::new(1),
            announced: Mutex::new(revision),
            recovered: Mutex::new(opened.recovered),
            session_opened: AtomicBool::new(false),
            next_backup_check: Mutex::new(Instant::now() + BACKUP_CHECK_INTERVAL),
            jobs: Mutex::new(HashMap::new()),
            host: RwLock::new(None),
            driven: Mutex::new(HashMap::new()),
        });
        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("library-watch".into())
            .spawn(move || watch(weak))
            .map_err(|e| LibraryError::new(ErrorCode::IoFailed, format!("cannot start the library watcher: {e}")))?;
        Ok(Library { inner })
    }

    /// The directory holding clip files (`<library>/clips`).
    pub fn clip_store(&self) -> PathBuf {
        self.inner.paths.clips.clone()
    }

    /// Where the app shell asks the engine to write a capture (`clips/.incoming/<new uid>.wav`).
    pub fn incoming_capture_path(&self) -> PathBuf {
        self.inner.paths.incoming.join(format!("{}.wav", util::new_uid()))
    }

    /// Receives `library-event`s: `library.changed` after every committed write (local, or another
    /// process's within 250 ms) and, if this open recovered a damaged file, `library.recovered`
    /// first.
    pub fn subscribe(&self, callback: impl Fn(&LibraryEvent) + Send + Sync + 'static) -> Subscription {
        let callback: Callback = Arc::new(callback);
        if let Some(event) = self.inner.recovered.lock().clone() {
            callback(&event);
        }
        let id = self.inner.next_subscriber.fetch_add(1, Ordering::Relaxed);
        self.inner.subscribers.lock().push((id, callback));
        Subscription { inner: Arc::downgrade(&self.inner), id }
    }

    /// Runs `f` in one write transaction: one revision bump and one `library.changed` on `Ok`,
    /// nothing on `Err` or panic. If the database is found corrupt, it is recovered and `f` runs
    /// once more on the restored file.
    pub fn transaction<T>(&self, mut f: impl FnMut(&Tx) -> Result<T>) -> Result<T> {
        self.with_recovery(|lib| lib.write_once(&mut f))
    }

    pub(crate) fn read<T>(&self, mut f: impl FnMut(&Tx) -> Result<T>) -> Result<T> {
        self.with_recovery(|lib| lib.read_once(&mut f))
    }

    pub(crate) fn write<T>(&self, f: impl Fn(&Tx) -> Result<T>) -> Result<T> {
        self.with_recovery(|lib| lib.write_once(&mut |tx| f(tx)))
    }

    pub(crate) fn paths(&self) -> &Paths {
        &self.inner.paths
    }

    /// Connects the app shell's side of rekordbox exchange and "Export for club" (see [`Host`]).
    pub fn set_host(&self, host: Arc<dyn Host>) {
        *self.inner.host.write() = Some(host);
    }

    pub(crate) fn host(&self) -> Option<Arc<dyn Host>> {
        self.inner.host.read().clone()
    }

    pub(crate) fn jobs(&self) -> &Mutex<HashMap<String, Arc<jobs::JobCtl>>> {
        &self.inner.jobs
    }

    pub(crate) fn driven(&self) -> &Mutex<HashMap<String, scan::Driven>> {
        &self.inner.driven
    }

    pub(crate) fn downgrade(&self) -> Weak<Inner> {
        Arc::downgrade(&self.inner)
    }

    pub(crate) fn upgrade(weak: &Weak<Inner>) -> Option<Library> {
        weak.upgrade().map(|inner| Library { inner })
    }

    pub(crate) fn emit(&self, event: &LibraryEvent) {
        self.inner.emit(event);
    }

    pub(crate) fn inner_session_opened(&self) -> &AtomicBool {
        &self.inner.session_opened
    }

    fn check_thread(&self) -> Result<()> {
        if *self.inner.owner.lock() == Some(std::thread::current().id()) {
            return error::err(ErrorCode::Busy, "the library was called from inside its own transaction; use the Tx");
        }
        Ok(())
    }

    fn with_recovery<T>(&self, mut op: impl FnMut(&Library) -> Result<T>) -> Result<T> {
        self.check_thread()?;
        let generation = self.inner.generation.load(Ordering::Acquire);
        match op(self) {
            Err(e) if e.code == ErrorCode::Corrupt => {
                self.recover(generation)?;
                op(self)
            }
            other => other,
        }
    }

    /// Replaces a database found corrupt while open (docs/library.md, Corruption).
    fn recover(&self, generation: u64) -> Result<()> {
        if self.inner.read_only {
            return error::err(ErrorCode::Corrupt, "the library is damaged and this handle is read-only");
        }
        let mut db = self.inner.db.write();
        if self.inner.generation.load(Ordering::Acquire) != generation {
            return if db.is_some() { Ok(()) } else { error::err(ErrorCode::Corrupt, "the library could not be recovered") };
        }
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        *db = None;
        let opened = store::open_db(&self.inner.paths, false, true).map_err(|e| LibraryError::new(ErrorCode::Corrupt, format!("recovery failed: {}", e.message)))?;
        let revision = tx::read_revision(&opened.db.watcher.lock().conn)?;
        *db = Some(opened.db);
        drop(db);
        *self.inner.announced.lock() = revision;
        if let Some(event) = opened.recovered {
            *self.inner.recovered.lock() = Some(event.clone());
            self.inner.emit(&event);
        }
        Ok(())
    }

    fn read_once<T>(&self, f: &mut impl FnMut(&Tx) -> Result<T>) -> Result<T> {
        let guard = self.inner.db.read();
        let db = guard.as_ref().ok_or_else(|| LibraryError::new(ErrorCode::Corrupt, "the library could not be recovered"))?;
        let conn = match db.readers.lock().pop() {
            Some(c) => c,
            None => store::open_connection(&self.inner.paths.db, self.inner.read_only)?,
        };
        let result = (|| {
            let txn = rusqlite::Transaction::new_unchecked(&conn, TransactionBehavior::Deferred)?;
            let tx = Tx::new(&txn, self, false);
            let out = f(&tx);
            drop(tx);
            txn.finish()?;
            out
        })();
        db.readers.lock().push(conn);
        result
    }

    fn write_once<T>(&self, f: &mut impl FnMut(&Tx) -> Result<T>) -> Result<T> {
        if self.inner.read_only {
            return error::err(ErrorCode::ReadOnly, "the library was opened read-only");
        }
        let guard = self.inner.db.read();
        let db = guard.as_ref().ok_or_else(|| LibraryError::new(ErrorCode::Corrupt, "the library could not be recovered"))?;
        let writer = db.writer.as_ref().ok_or_else(|| LibraryError::new(ErrorCode::ReadOnly, "the library was opened read-only"))?;
        let conn = writer.try_lock_for(LOCK_TIMEOUT).ok_or_else(|| LibraryError::new(ErrorCode::Busy, "the library write lock was not acquired within 5 s"))?;
        *self.inner.owner.lock() = Some(std::thread::current().id());
        struct Owner<'a>(&'a Mutex<Option<ThreadId>>);
        impl Drop for Owner<'_> {
            fn drop(&mut self) {
                *self.0.lock() = None;
            }
        }
        let owner = Owner(&self.inner.owner);
        let txn = rusqlite::Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
        let tx = Tx::new(&txn, self, true);
        let out = f(&tx)?;
        let changes: ChangeSet = tx.take_changes();
        drop(tx);
        let event = if changes.is_empty() {
            txn.commit()?;
            None
        } else {
            let revision = tx::bump_revision(&txn)?;
            if changes.added_count() >= store::ANALYZE_AFTER_ADDED {
                store::refresh_statistics(&txn)?;
            }
            txn.commit()?;
            *self.inner.announced.lock() = revision;
            Some(changes.into_event(revision))
        };
        drop(owner);
        drop(conn);
        drop(guard);
        if let Some(event) = event {
            self.inner.emit(&event);
        }
        Ok(out)
    }
}

impl Inner {
    fn emit(&self, event: &LibraryEvent) {
        let callbacks: Vec<Callback> = self.subscribers.lock().iter().map(|(_, c)| c.clone()).collect();
        for c in callbacks {
            c(event);
        }
    }

    /// One watcher tick: announce other processes' writes and take the daily backup when due.
    fn tick(&self) {
        let guard = self.db.read();
        let Some(db) = guard.as_ref() else { return };
        if !self.subscribers.lock().is_empty() {
            let external = {
                let mut watcher = db.watcher.lock();
                let watcher = &mut *watcher;
                let changed = tx::data_version_changed(&watcher.conn, &mut watcher.data_version);
                // Hold the writer while reading the revision so a local commit is never mistaken
                // for an external one.
                let writer = db.writer.as_ref().map(|w| w.try_lock_for(POLL_INTERVAL));
                match (changed, writer) {
                    (true, Some(None)) => None,
                    (true, _) => tx::read_revision(&watcher.conn).ok().and_then(|r| {
                        let mut announced = self.announced.lock();
                        (r > *announced).then(|| {
                            *announced = r;
                            r
                        })
                    }),
                    (false, _) => None,
                }
            };
            if let Some(revision) = external {
                drop(guard);
                self.emit(&LibraryEvent::Changed { revision, external: true, tracks: None, merged: None, areas: None });
                return;
            }
        }
        if !self.read_only {
            let mut next = self.next_backup_check.lock();
            if Instant::now() >= *next {
                *next = Instant::now() + BACKUP_CHECK_INTERVAL;
                drop(next);
                if store::newest_daily_backup_ms(&self.paths).is_none_or(|t| util::now_ms() - t >= store::BACKUP_INTERVAL_MS) {
                    let watcher = db.watcher.lock();
                    let _ = store::backup(&watcher.conn, &self.paths, None);
                }
            }
        }
    }
}

fn watch(inner: Weak<Inner>) {
    loop {
        std::thread::sleep(POLL_INTERVAL);
        match inner.upgrade() {
            Some(inner) => inner.tick(),
            None => return,
        }
    }
}

macro_rules! api {
    ($( $kind:ident $(#[$m:meta])* fn $name:ident($($arg:ident: $in:ty)?) -> $out:ty; )*) => {
        impl Library {
            $(
                $(#[$m])*
                pub fn $name(&self $(, $arg: $in)?) -> Result<$out> {
                    self.$kind(|tx| tx.$name($($arg)?))
                }
            )*
        }
    };
}

api! {
    read /// `tracks_query`: search, filter, scope, sort, keyset paging and facets.
    fn tracks_query(query: &Query) -> Page;
    read /// `tracks_get`: up to 500 tracks by uid (aliases resolved; unknown uids omitted).
    fn tracks_get(input: &Uids) -> TracksOut;
    read /// `tracks_lookup`: by location or content hash.
    fn tracks_lookup(input: &LookupTrack) -> Track;
    write /// `tracks_ensure`: the track for a source track, added provisional if new.
    fn tracks_ensure(input: &EnsureTrack) -> Track;
    write /// `tracks_update`: rating, colour, comment and overrides.
    fn tracks_update(input: &TrackUpdate) -> Track;
    write /// `tracks_tag`: add and remove tags.
    fn tracks_tag(input: &TagTracks) -> Updated;
    write /// `tracks_set_content_hash`: upgrade identity, merging with a track of the same hash.
    fn tracks_set_content_hash(input: &SetContentHash) -> SetContentHashResult;
    write /// `tracks_set_analysis`: store the analysis summary of the track with this hash.
    fn tracks_set_analysis(input: &SetAnalysis) -> UidArg;
    write /// `tracks_set_stems`: record whether a finished stem split exists.
    fn tracks_set_stems(input: &SetStems) -> UidArg;
    write /// `tracks_relocate`: point a track at a new primary location.
    fn tracks_relocate(input: &Relocate) -> Track;
    write /// `tracks_remove`.
    fn tracks_remove(input: &Uids) -> Removed;
    read /// `tracks_analysis_override`: the user's grid and key for `analysis::effective`.
    fn tracks_analysis_override(input: &UidArg) -> Option<AnalysisOverride>;
    read /// `crates_tree`.
    fn crates_tree() -> CrateTree;
    write /// `crates_create`.
    fn crates_create(input: &CrateCreate) -> CrateNode;
    write /// `crates_update`.
    fn crates_update(input: &CrateUpdate) -> CrateNode;
    write /// `crates_delete`: a folder deletes its subtree.
    fn crates_delete(input: &UidArg) -> Deleted;
    write /// `crates_add`.
    fn crates_add(input: &CratesAdd) -> CratesAddResult;
    write /// `crates_remove`.
    fn crates_remove(input: &CratesRemove) -> Removed;
    write /// `crates_reorder`: `tracks` is the crate's full new order.
    fn crates_reorder(input: &CratesRemove) -> Empty;
    read /// `tags_catalog`.
    fn tags_catalog() -> TagCatalog;
    write /// `tags_create_category`.
    fn tags_create_category(input: &CategoryCreate) -> TagCategory;
    write /// `tags_create`.
    fn tags_create(input: &TagCreate) -> Tag;
    write /// `tags_update`.
    fn tags_update(input: &TagUpdate) -> Tag;
    write /// `tags_delete`: a tag, or a category with its tags.
    fn tags_delete(input: &UidArg) -> Deleted;
    read /// `cues_get`.
    fn cues_get(input: &TrackArg) -> Cues;
    write /// `cues_put`: replaces the whole list.
    fn cues_put(input: &Cues) -> Cues;
    write /// `cues_save_deck`: merge an engine `deck.cues.changed` into the stored list.
    fn cues_save_deck(input: &CuesSaveDeck) -> Cues;
    read /// `cues_for_deck`: `deck.load`'s `cue_point`, `hot_cues` and `saved_loops`.
    fn cues_for_deck(input: &TrackArg) -> DeckCues;
    read /// `grid_get`.
    fn grid_get(input: &TrackArg) -> Option<Grid>;
    write /// `grid_put`.
    fn grid_put(input: &GridInput) -> Grid;
    write /// `grid_lock`.
    fn grid_lock(input: &GridLock) -> Grid;
    write /// `grid_clear`: removes the override; cue beats follow the effective grid handed in.
    fn grid_clear(input: &GridClear) -> Empty;
    write /// `grid_save_deck`: the deck's whole grid from `deck.beatgrid.changed`; null removes the override.
    fn grid_save_deck(input: &GridSaveDeck) -> Option<Grid>;
    read /// `edits_list`.
    fn edits_list(input: &TrackArg) -> EditListsOut;
    write /// `edits_put`: a new uid creates.
    fn edits_put(input: &EditList) -> EditList;
    write /// `edits_delete`.
    fn edits_delete(input: &UidArg) -> Deleted;
    read /// `clips_list`.
    fn clips_list() -> ClipsOut;
    write /// `clips_update`.
    fn clips_update(input: &ClipUpdate) -> Clip;
    read /// `pads_list`.
    fn pads_list() -> PresetsOut;
    write /// `pads_put`: a new uid creates.
    fn pads_put(input: &PadPreset) -> PadPreset;
    write /// `pads_delete`.
    fn pads_delete(input: &UidArg) -> Deleted;
    read /// `sets_list`.
    fn sets_list() -> SetsOut;
    read /// `sets_get`.
    fn sets_get(input: &UidArg) -> LibrarySet;
    write /// `sets_put`: a new uid creates.
    fn sets_put(input: &LibrarySet) -> LibrarySet;
    write /// `sets_delete`.
    fn sets_delete(input: &UidArg) -> Deleted;
    read /// `history_sessions`: newest first.
    fn history_sessions(input: &SessionsQuery) -> SessionsOut;
    read /// `history_get`.
    fn history_get(input: &UidArg) -> HistorySession;
    write /// `history_record_play`.
    fn history_record_play(input: &RecordPlay) -> RecordPlayResult;
    write /// `history_end_session`.
    fn history_end_session() -> Empty;
    write /// `history_rename`.
    fn history_rename(input: &HistoryRename) -> Empty;
    write /// `history_delete`.
    fn history_delete(input: &UidArg) -> Empty;
}

impl Library {
    /// `clips_add_captured`: moves the engine's capture into the clip store and records it.
    /// Not available inside a transaction (it moves a file).
    pub fn clips_add_captured(&self, input: &ClipsAddCaptured) -> Result<Clip> {
        clips::add_captured(self, input)
    }

    /// `clips_delete`: deletes the clip, its file and its pads. Not available inside a transaction.
    pub fn clips_delete(&self, input: &UidArg) -> Result<Deleted> {
        clips::delete(self, &input.uid)
    }
}

