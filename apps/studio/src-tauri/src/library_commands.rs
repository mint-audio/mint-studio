//! The `library_*` and `system_*` commands (src/bridge/TAURI_COMMANDS.md). Each library command takes the contract's
//! request (`input`, or `query`) and rejects with the contract's `{code, message}`; every call runs off the async workers.
use std::path::Path;
use std::sync::Arc;

use mint_studio_library::{
    CategoryCreate, Clip, ClipRef, ClipUpdate, ClipsAddCaptured, ClipsImport, ClipsOut, ClubExport, CrateCreate, CrateNode, CrateTree, CrateUpdate, CratesAdd, CratesAddResult, CratesRemove, Cues, CuesSaveDeck,
    DeckCues, Deleted, EditList, EditListsOut, Empty, EnsureTrack, ErrorCode, Grid, GridInput, GridLock, GridSaveDeck, HistoryRename, HistorySession, JobArg, Library, LibraryError, LibrarySet, LookupTrack,
    PadPreset, Page, PresetsOut, Query, RecordPlay, RecordPlayResult, RekordboxExport, RekordboxImport, Relocate, Removed, SessionsOut, SessionsQuery, SetContentHash, SetContentHashResult, SetsOut, Tag,
    TagCatalog, TagCategory, TagCreate, TagTracks, TagUpdate, Track, TrackArg, TrackUpdate, TracksOut, UidArg, Uids, Updated,
};
use serde::Deserialize;
use serde_json::Value;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::library_service::{blocking, LibraryService, Result};
use crate::picks::Pick;
use crate::AppState;

/// Runs `f` on the open library off the async workers.
async fn on_library<T: Send + 'static>(state: &AppState, f: impl FnOnce(&Library) -> Result<T> + Send + 'static) -> Result<T> {
    let library = state.library_service.library()?.clone();
    blocking(move || f(&library)).await
}

/// Runs `f` on the library service off the async workers.
async fn on_service<T: Send + 'static>(state: &AppState, f: impl FnOnce(&LibraryService) -> Result<T> + Send + 'static) -> Result<T> {
    let service = state.library_service.clone();
    blocking(move || f(&service)).await
}

// Tracks

#[tauri::command]
pub async fn library_tracks_query(state: State<'_, AppState>, query: Query) -> Result<Page> {
    on_service(&state, move |s| s.tracks_query(&query)).await
}

#[tauri::command]
pub async fn library_tracks_get(state: State<'_, AppState>, input: Uids) -> Result<TracksOut> {
    on_service(&state, move |s| s.tracks_get(&input)).await
}

#[tauri::command]
pub async fn library_tracks_lookup(state: State<'_, AppState>, input: LookupTrack) -> Result<Track> {
    on_service(&state, move |s| s.tracks_lookup(&input)).await
}

/// A Local files track comes with its file (docs/library.md, Locations), so its location carries the path; the
/// webview names only the source track.
#[tauri::command]
pub async fn library_tracks_ensure(state: State<'_, AppState>, input: EnsureTrack) -> Result<Track> {
    let input = match input.file {
        Some(_) => input,
        None => {
            let file = crate::library_service::folder_track_file(state.plugins.registry(), &input.plugin_id, &input.track.id).await;
            EnsureTrack { file, ..input }
        }
    };
    on_service(&state, move |s| s.tracks_ensure(&input)).await
}

#[tauri::command]
pub async fn library_tracks_update(state: State<'_, AppState>, input: TrackUpdate) -> Result<Track> {
    on_service(&state, move |s| s.tracks_update(&input)).await
}

#[tauri::command]
pub async fn library_tracks_tag(state: State<'_, AppState>, input: TagTracks) -> Result<Updated> {
    on_library(&state, move |l| l.tracks_tag(&input)).await
}

#[tauri::command]
pub async fn library_tracks_set_content_hash(state: State<'_, AppState>, input: SetContentHash) -> Result<SetContentHashResult> {
    on_library(&state, move |l| l.tracks_set_content_hash(&input)).await
}

#[tauri::command]
pub async fn library_tracks_relocate(state: State<'_, AppState>, input: Relocate) -> Result<Track> {
    state.library_service.tracks_relocate(input).await
}

#[tauri::command]
pub async fn library_tracks_remove(state: State<'_, AppState>, input: Uids) -> Result<Removed> {
    on_library(&state, move |l| l.tracks_remove(&input)).await
}

// Crates

#[tauri::command]
pub async fn library_crates_tree(state: State<'_, AppState>) -> Result<CrateTree> {
    on_library(&state, |l| l.crates_tree()).await
}

#[tauri::command]
pub async fn library_crates_create(state: State<'_, AppState>, input: CrateCreate) -> Result<CrateNode> {
    on_library(&state, move |l| l.crates_create(&input)).await
}

#[tauri::command]
pub async fn library_crates_update(state: State<'_, AppState>, input: CrateUpdate) -> Result<CrateNode> {
    on_library(&state, move |l| l.crates_update(&input)).await
}

#[tauri::command]
pub async fn library_crates_delete(state: State<'_, AppState>, input: UidArg) -> Result<Deleted> {
    on_library(&state, move |l| l.crates_delete(&input)).await
}

#[tauri::command]
pub async fn library_crates_add(state: State<'_, AppState>, input: CratesAdd) -> Result<CratesAddResult> {
    on_library(&state, move |l| l.crates_add(&input)).await
}

#[tauri::command]
pub async fn library_crates_remove(state: State<'_, AppState>, input: CratesRemove) -> Result<Removed> {
    on_library(&state, move |l| l.crates_remove(&input)).await
}

#[tauri::command]
pub async fn library_crates_reorder(state: State<'_, AppState>, input: CratesRemove) -> Result<Empty> {
    on_library(&state, move |l| l.crates_reorder(&input)).await
}

// Tags

#[tauri::command]
pub async fn library_tags_catalog(state: State<'_, AppState>) -> Result<TagCatalog> {
    on_library(&state, |l| l.tags_catalog()).await
}

#[tauri::command]
pub async fn library_tags_create_category(state: State<'_, AppState>, input: CategoryCreate) -> Result<TagCategory> {
    on_library(&state, move |l| l.tags_create_category(&input)).await
}

#[tauri::command]
pub async fn library_tags_create(state: State<'_, AppState>, input: TagCreate) -> Result<Tag> {
    on_library(&state, move |l| l.tags_create(&input)).await
}

#[tauri::command]
pub async fn library_tags_update(state: State<'_, AppState>, input: TagUpdate) -> Result<Tag> {
    on_library(&state, move |l| l.tags_update(&input)).await
}

#[tauri::command]
pub async fn library_tags_delete(state: State<'_, AppState>, input: UidArg) -> Result<Deleted> {
    on_library(&state, move |l| l.tags_delete(&input)).await
}

// Cues and grids

#[tauri::command]
pub async fn library_cues_get(state: State<'_, AppState>, input: TrackArg) -> Result<Cues> {
    on_library(&state, move |l| l.cues_get(&input)).await
}

#[tauri::command]
pub async fn library_cues_put(state: State<'_, AppState>, input: Cues) -> Result<Cues> {
    on_library(&state, move |l| l.cues_put(&input)).await
}

#[tauri::command]
pub async fn library_cues_save_deck(state: State<'_, AppState>, input: CuesSaveDeck) -> Result<Cues> {
    on_library(&state, move |l| l.cues_save_deck(&input)).await
}

#[tauri::command]
pub async fn library_cues_for_deck(state: State<'_, AppState>, input: TrackArg) -> Result<DeckCues> {
    on_library(&state, move |l| l.cues_for_deck(&input)).await
}

#[tauri::command]
pub async fn library_grid_get(state: State<'_, AppState>, input: TrackArg) -> Result<Option<Grid>> {
    on_library(&state, move |l| l.grid_get(&input)).await
}

#[tauri::command]
pub async fn library_grid_put(state: State<'_, AppState>, input: GridInput) -> Result<Grid> {
    on_library(&state, move |l| l.grid_put(&input)).await
}

#[tauri::command]
pub async fn library_grid_lock(state: State<'_, AppState>, input: GridLock) -> Result<Grid> {
    on_library(&state, move |l| l.grid_lock(&input)).await
}

/// `{track, beat_grid?}`: without `beat_grid` the shell supplies the analysis grid.
#[tauri::command]
pub async fn library_grid_clear(state: State<'_, AppState>, input: Value) -> Result<Empty> {
    on_service(&state, move |s| s.grid_clear(&input)).await
}

#[tauri::command]
pub async fn library_grid_save_deck(state: State<'_, AppState>, input: GridSaveDeck) -> Result<Option<Grid>> {
    on_service(&state, move |s| s.grid_save_deck(&input)).await
}

// Edit lists

#[tauri::command]
pub async fn library_edits_list(state: State<'_, AppState>, input: TrackArg) -> Result<EditListsOut> {
    on_library(&state, move |l| l.edits_list(&input)).await
}

#[tauri::command]
pub async fn library_edits_put(state: State<'_, AppState>, input: EditList) -> Result<EditList> {
    on_library(&state, move |l| l.edits_put(&input)).await
}

#[tauri::command]
pub async fn library_edits_delete(state: State<'_, AppState>, input: UidArg) -> Result<Deleted> {
    on_library(&state, move |l| l.edits_delete(&input)).await
}

// Clips and pad presets

#[tauri::command]
pub async fn library_clips_list(state: State<'_, AppState>) -> Result<ClipsOut> {
    on_library(&state, |l| l.clips_list()).await
}

#[tauri::command]
pub async fn library_clips_import(state: State<'_, AppState>, input: ClipsImport) -> Result<Clip> {
    on_service(&state, move |s| s.clips_import(&input)).await
}

#[tauri::command]
pub async fn library_clips_incoming_path(state: State<'_, AppState>) -> Result<String> {
    on_service(&state, |s| s.incoming_path()).await
}

#[tauri::command]
pub async fn library_clips_add_captured(state: State<'_, AppState>, input: ClipsAddCaptured) -> Result<Clip> {
    on_service(&state, move |s| s.clips_add_captured(&input)).await
}

#[tauri::command]
pub async fn library_clips_update(state: State<'_, AppState>, input: ClipUpdate) -> Result<Clip> {
    on_library(&state, move |l| l.clips_update(&input)).await
}

#[tauri::command]
pub async fn library_clips_delete(state: State<'_, AppState>, input: UidArg) -> Result<Deleted> {
    on_library(&state, move |l| l.clips_delete(&input)).await
}

#[tauri::command]
pub async fn library_clip_ref(state: State<'_, AppState>, input: UidArg) -> Result<ClipRef> {
    on_service(&state, move |s| s.clip_ref(&input.uid)).await
}

#[tauri::command]
pub async fn library_pads_list(state: State<'_, AppState>) -> Result<PresetsOut> {
    on_library(&state, |l| l.pads_list()).await
}

#[tauri::command]
pub async fn library_pads_put(state: State<'_, AppState>, input: PadPreset) -> Result<PadPreset> {
    on_library(&state, move |l| l.pads_put(&input)).await
}

#[tauri::command]
pub async fn library_pads_delete(state: State<'_, AppState>, input: UidArg) -> Result<Deleted> {
    on_library(&state, move |l| l.pads_delete(&input)).await
}

// Sets and history

#[tauri::command]
pub async fn library_sets_list(state: State<'_, AppState>) -> Result<SetsOut> {
    on_library(&state, |l| l.sets_list()).await
}

#[tauri::command]
pub async fn library_sets_get(state: State<'_, AppState>, input: UidArg) -> Result<LibrarySet> {
    on_library(&state, move |l| l.sets_get(&input)).await
}

#[tauri::command]
pub async fn library_sets_put(state: State<'_, AppState>, input: LibrarySet) -> Result<LibrarySet> {
    on_library(&state, move |l| l.sets_put(&input)).await
}

#[tauri::command]
pub async fn library_sets_delete(state: State<'_, AppState>, input: UidArg) -> Result<Deleted> {
    on_library(&state, move |l| l.sets_delete(&input)).await
}

#[tauri::command]
pub async fn library_history_sessions(state: State<'_, AppState>, input: SessionsQuery) -> Result<SessionsOut> {
    on_library(&state, move |l| l.history_sessions(&input)).await
}

#[tauri::command]
pub async fn library_history_get(state: State<'_, AppState>, input: UidArg) -> Result<HistorySession> {
    on_library(&state, move |l| l.history_get(&input)).await
}

#[tauri::command]
pub async fn library_history_record_play(state: State<'_, AppState>, input: RecordPlay) -> Result<RecordPlayResult> {
    on_library(&state, move |l| l.history_record_play(&input)).await
}

#[tauri::command]
pub async fn library_history_end_session(state: State<'_, AppState>) -> Result<Empty> {
    on_library(&state, |l| l.history_end_session()).await
}

#[tauri::command]
pub async fn library_history_rename(state: State<'_, AppState>, input: HistoryRename) -> Result<Empty> {
    on_library(&state, move |l| l.history_rename(&input)).await
}

#[tauri::command]
pub async fn library_history_delete(state: State<'_, AppState>, input: UidArg) -> Result<Empty> {
    on_library(&state, move |l| l.history_delete(&input)).await
}

// Jobs

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanInput {
    plugin_id: String,
    #[serde(default)]
    full: bool,
}

#[tauri::command]
pub async fn library_scan_start(state: State<'_, AppState>, input: ScanInput) -> Result<JobArg> {
    state.library_service.scan_start(&input.plugin_id, input.full).await
}

#[tauri::command]
pub async fn library_job_cancel(state: State<'_, AppState>, input: JobArg) -> Result<Empty> {
    on_library(&state, move |l| l.job_cancel(&input)).await
}

#[tauri::command]
pub async fn library_rekordbox_import(state: State<'_, AppState>, input: RekordboxImport) -> Result<JobArg> {
    on_service(&state, move |s| s.rekordbox_import(&input)).await
}

#[tauri::command]
pub async fn library_rekordbox_export(state: State<'_, AppState>, input: RekordboxExport) -> Result<JobArg> {
    on_service(&state, move |s| s.rekordbox_export(&input)).await
}

#[tauri::command]
pub async fn library_club_export(state: State<'_, AppState>, input: ClubExport) -> Result<JobArg> {
    on_service(&state, move |s| s.club_export(&input)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathInput {
    path: String,
}

#[tauri::command]
pub async fn library_report_read(state: State<'_, AppState>, input: PathInput) -> Result<Value> {
    on_service(&state, move |s| s.report_read(&input.path)).await
}

// System dialogs

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFilter {
    name: String,
    extensions: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PickInput {
    title: String,
    #[serde(default)]
    filters: Vec<FileFilter>,
    /// Save dialogs only.
    default_name: Option<String>,
}

/// Shows a system dialog off the async workers and remembers what the user chose; `None` when they cancel.
async fn pick(app: AppHandle, state: &AppState, kind: Pick, input: PickInput) -> Result<Option<String>> {
    let picked = tokio::task::spawn_blocking(move || {
        let mut dialog = app.dialog().file().set_title(input.title);
        for filter in &input.filters {
            let extensions: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
            dialog = dialog.add_filter(&filter.name, &extensions);
        }
        if let Some(name) = input.default_name {
            dialog = dialog.set_file_name(name);
        }
        match kind {
            Pick::File => dialog.blocking_pick_file(),
            Pick::Folder => dialog.blocking_pick_folder(),
            Pick::Save => dialog.blocking_save_file(),
        }
    })
    .await
    .map_err(|e| LibraryError::new(ErrorCode::IoFailed, format!("the dialog stopped: {e}")))?;
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let real = state.library_service.picks().remember(kind, &path).ok_or_else(|| LibraryError::new(ErrorCode::NotFound, format!("{} cannot be used", path.display())))?;
    Ok(Some(real.to_string_lossy().into_owned()))
}

#[tauri::command]
pub async fn system_pick_file(app: AppHandle, state: State<'_, AppState>, input: PickInput) -> Result<Option<String>> {
    pick(app, &state, Pick::File, input).await
}

#[tauri::command]
pub async fn system_pick_folder(app: AppHandle, state: State<'_, AppState>, input: PickInput) -> Result<Option<String>> {
    pick(app, &state, Pick::Folder, input).await
}

#[tauri::command]
pub async fn system_pick_save_file(app: AppHandle, state: State<'_, AppState>, input: PickInput) -> Result<Option<String>> {
    pick(app, &state, Pick::Save, input).await
}

/// Shows a file or folder of the library, a chosen path or a granted folder in the system file manager.
#[tauri::command]
pub async fn system_reveal(app: AppHandle, state: State<'_, AppState>, input: PathInput) -> Result<()> {
    let service: Arc<LibraryService> = state.library_service.clone();
    blocking(move || {
        let path = service.check_reveal(&input.path)?;
        app.opener().reveal_item_in_dir(Path::new(&path)).map_err(|e| LibraryError::new(ErrorCode::IoFailed, e.to_string()))
    })
    .await
}
