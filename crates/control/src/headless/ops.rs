//! The library functions the registry calls, on a [`Library`] or inside one write transaction ([`Tx`]), and the
//! backend a script's lines run on while that transaction is open.

use std::thread::{self, ThreadId};

use mint_studio_library::{
    CategoryCreate, ClipUpdate, CrateCreate, CrateUpdate, CratesAdd, CratesRemove, Cues, EditList, EnsureTrack, ErrorCode, GridClear, GridInput, GridLock, HistoryRename, Library, LibraryError,
    LibrarySet, LookupTrack, Query, Relocate, SessionsQuery, TagCreate, TagTracks, TagUpdate, TrackArg, TrackUpdate, Tx, UidArg, Uids,
};
use serde_json::Value;

use super::{input, library, library_error, output, HeadlessBackend};
use crate::backend::{Backend, BackendError, BackendResult, Call};
use crate::jobs::JobHandle;
use crate::protocol::{Domain, Workspace};

/// A library function by its contract name (`tracks_get`, `crates_add`…), JSON in and out.
pub(super) trait Ops {
    fn call(&self, name: &str, input: Value) -> BackendResult<Value>;

    /// The library itself, outside any transaction; `None` inside a script's transaction (clip-store file moves are
    /// not available there).
    fn outside(&self) -> Option<&Library>;
}

macro_rules! ops {
    ($target:ty, $outside:ident; $($name:ident($in:ty)),* ; $($bare:ident),*) => {
        impl Ops for $target {
            fn call(&self, name: &str, value: Value) -> BackendResult<Value> {
                match name {
                    $(stringify!($name) => {
                        let arg: $in = input(Domain::Library, value)?;
                        output(self.$name(&arg).map_err(|e| library_error(&e))?)
                    })*
                    $(stringify!($bare) => output(self.$bare().map_err(|e| library_error(&e))?),)*
                    other => Err(BackendError::Internal(format!("library function {other} is not mapped"))),
                }
            }

            fn outside(&self) -> Option<&Library> {
                $outside(self)
            }
        }
    };
}

fn itself(library: &Library) -> Option<&Library> {
    Some(library)
}

fn inside<'a>(_: &'a Tx<'_>) -> Option<&'a Library> {
    None
}

macro_rules! both {
    ($($name:ident($in:ty)),* ; $($bare:ident),*) => {
        ops!(Library, itself; $($name($in)),* ; $($bare),*);
        ops!(Tx<'_>, inside; $($name($in)),* ; $($bare),*);
    };
}

both! {
    tracks_query(Query), tracks_get(Uids), tracks_lookup(LookupTrack), tracks_ensure(EnsureTrack), tracks_update(TrackUpdate),
    tracks_tag(TagTracks), tracks_relocate(Relocate), tracks_remove(Uids), tracks_analysis_override(UidArg),
    crates_create(CrateCreate), crates_update(CrateUpdate), crates_delete(UidArg), crates_add(CratesAdd), crates_remove(CratesRemove),
    crates_reorder(CratesRemove), tags_create_category(CategoryCreate), tags_create(TagCreate), tags_update(TagUpdate), tags_delete(UidArg),
    cues_get(TrackArg), cues_put(Cues), grid_get(TrackArg), grid_put(GridInput), grid_lock(GridLock), grid_clear(GridClear),
    edits_list(TrackArg), edits_put(EditList), edits_delete(UidArg), clips_update(ClipUpdate), sets_get(UidArg), sets_put(LibrarySet),
    sets_delete(UidArg), history_sessions(SessionsQuery), history_get(UidArg), history_rename(HistoryRename), history_delete(UidArg);
    crates_tree, tags_catalog, clips_list, sets_list, history_end_session
}

/// The backend of a script's lines: library calls go to the open transaction, everything else to the headless backend.
///
/// The transaction handle is not thread-safe, so every method first checks that it runs on the thread that opened the
/// transaction (the one running the script) and refuses otherwise; the handle is never touched from another thread.
struct InTransaction<'a, 'b> {
    parent: &'a HeadlessBackend,
    tx: &'a Tx<'b>,
    thread: ThreadId,
}

// SAFETY: `tx` is only dereferenced after `on_owner_thread` confirmed the caller is the thread that created this value
// inside `Library::transaction`, so the non-thread-safe handle is never used from two threads; the value itself does not
// outlive the transaction closure that borrows `tx`.
unsafe impl Send for InTransaction<'_, '_> {}
unsafe impl Sync for InTransaction<'_, '_> {}

impl InTransaction<'_, '_> {
    fn on_owner_thread(&self) -> BackendResult<()> {
        if thread::current().id() == self.thread {
            Ok(())
        } else {
            Err(BackendError::Internal("a script's transaction was used from another thread".into()))
        }
    }
}

impl Backend for InTransaction<'_, '_> {
    fn engine(&self, call: &Call) -> BackendResult<Value> {
        self.parent.engine(call)
    }

    fn library(&self, call: &Call) -> BackendResult<Value> {
        self.on_owner_thread()?;
        library::run(self.parent, self.tx, call)
    }

    fn app(&self, call: &Call) -> BackendResult<Value> {
        self.on_owner_thread()?;
        match call.spec.id.as_str() {
            "app.inspect" => Ok(serde_json::json!({"library": library::summary(self.tx)?})),
            _ => self.parent.app(call),
        }
    }

    fn job(&self, call: &Call, _job: &JobHandle) -> BackendResult<Value> {
        Err(BackendError::Internal(format!("{} is a job; jobs never run in a script", call.spec.id)))
    }

    fn snapshot(&self, call: &Call) -> BackendResult<Value> {
        self.parent.snapshot(call)
    }

    fn revert(&self, call: &Call, snapshot: &Value, result: &Value) -> BackendResult<()> {
        self.parent.revert(call, snapshot, result)
    }

    fn transaction(&self, _body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool> {
        Err(BackendError::Internal("a script cannot open a transaction inside its own".into()))
    }

    fn workspace(&self) -> Option<Workspace> {
        self.parent.workspace()
    }
}

/// Runs `body` in one library write transaction: committed when it answers true, rolled back otherwise.
pub(super) fn transaction(parent: &HeadlessBackend, body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool> {
    let mut declined = false;
    let outcome = parent.library_handle().transaction(|tx| {
        declined = false;
        let backend = InTransaction { parent, tx, thread: thread::current().id() };
        if body(&backend) {
            Ok(())
        } else {
            declined = true;
            Err(LibraryError::new(ErrorCode::InvalidArgument, "the script failed; its writes are rolled back"))
        }
    });
    match outcome {
        Ok(()) => Ok(true),
        Err(_) if declined => Ok(false),
        Err(e) => Err(library_error(&e)),
    }
}
