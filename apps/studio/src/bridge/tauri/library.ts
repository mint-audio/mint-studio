import type { ClipRef } from "../engine";
import { LibraryError, type LibraryBridge, type LibraryClip, type LibraryErrorCode, type LibraryEvent } from "../library";
import { call, subscribe } from "./ipc";

/**
 * The library rejects with the contract's `{code, message}`; a rejection without a code is the IPC layer's (arguments the command could
 * not read), a fault of this bridge, not of the library, so it stays a plain error and the executor reports it as `internal`.
 */
const asError = (code: string | null, message: string) => (code === null ? new Error(message) : new LibraryError(code as LibraryErrorCode, message));
const run = <T>(command: string, args?: Record<string, unknown>) => call<T>(command, args, asError);

/** An engine event as the library takes it: the body with its `event` tag, without the envelope (`v`, `frame`) the library refuses. */
function eventBody<Event extends { readonly v: 1; readonly frame: number }>(event: Event): Omit<Event, "v" | "frame"> {
  const { v: _v, frame: _frame, ...body } = event;
  return body;
}

/** The library crate in the app shell: each method is one `library_<function>` command (src/bridge/TAURI_COMMANDS.md). */
export class TauriLibrary implements LibraryBridge {
  tracksQuery: LibraryBridge["tracksQuery"] = (query) => run("library_tracks_query", { query });
  tracksGet: LibraryBridge["tracksGet"] = (uids) => run("library_tracks_get", { input: { uids } });
  tracksLookup: LibraryBridge["tracksLookup"] = (ref) => run("library_tracks_lookup", { input: ref });
  tracksEnsure: LibraryBridge["tracksEnsure"] = (input) => run("library_tracks_ensure", { input });
  tracksUpdate: LibraryBridge["tracksUpdate"] = (change) => run("library_tracks_update", { input: change });
  tracksTag: LibraryBridge["tracksTag"] = (change) => run("library_tracks_tag", { input: change });
  tracksSetContentHash: LibraryBridge["tracksSetContentHash"] = (change) => run("library_tracks_set_content_hash", { input: change });
  tracksRelocate: LibraryBridge["tracksRelocate"] = (change) => run("library_tracks_relocate", { input: change });
  tracksRemove: LibraryBridge["tracksRemove"] = (uids) => run("library_tracks_remove", { input: { uids } });

  cratesTree: LibraryBridge["cratesTree"] = () => run("library_crates_tree");
  cratesCreate: LibraryBridge["cratesCreate"] = (node) => run("library_crates_create", { input: node });
  cratesUpdate: LibraryBridge["cratesUpdate"] = (change) => run("library_crates_update", { input: change });
  cratesDelete: LibraryBridge["cratesDelete"] = (uid) => run("library_crates_delete", { input: { uid } });
  cratesAdd: LibraryBridge["cratesAdd"] = (change) => run("library_crates_add", { input: change });
  cratesRemove: LibraryBridge["cratesRemove"] = (change) => run("library_crates_remove", { input: change });
  cratesReorder: LibraryBridge["cratesReorder"] = (change) => run("library_crates_reorder", { input: change });

  tagsCatalog: LibraryBridge["tagsCatalog"] = () => run("library_tags_catalog");
  tagsCreateCategory: LibraryBridge["tagsCreateCategory"] = (category) => run("library_tags_create_category", { input: category });
  tagsCreate: LibraryBridge["tagsCreate"] = (tag) => run("library_tags_create", { input: tag });
  tagsUpdate: LibraryBridge["tagsUpdate"] = (change) => run("library_tags_update", { input: change });
  tagsDelete: LibraryBridge["tagsDelete"] = (uid) => run("library_tags_delete", { input: { uid } });

  cuesGet: LibraryBridge["cuesGet"] = (track) => run("library_cues_get", { input: { track } });
  cuesPut: LibraryBridge["cuesPut"] = (cues) => run("library_cues_put", { input: cues });
  cuesSaveDeck: LibraryBridge["cuesSaveDeck"] = (input) => run("library_cues_save_deck", { input: { ...input, cues_changed: eventBody(input.cues_changed) } });
  cuesForDeck: LibraryBridge["cuesForDeck"] = (track) => run("library_cues_for_deck", { input: { track } });

  gridGet: LibraryBridge["gridGet"] = (track) => run("library_grid_get", { input: { track } });
  gridPut: LibraryBridge["gridPut"] = (grid) => run("library_grid_put", { input: grid });
  gridLock: LibraryBridge["gridLock"] = (change) => run("library_grid_lock", { input: change });
  gridClear: LibraryBridge["gridClear"] = (track) => run("library_grid_clear", { input: { track } });
  gridSaveDeck: LibraryBridge["gridSaveDeck"] = (input) => run("library_grid_save_deck", { input });

  editsList: LibraryBridge["editsList"] = (track) => run("library_edits_list", { input: { track } });
  editsPut: LibraryBridge["editsPut"] = (edit) => run("library_edits_put", { input: edit });
  editsDelete: LibraryBridge["editsDelete"] = (uid) => run("library_edits_delete", { input: { uid } });

  clipsList: LibraryBridge["clipsList"] = () => run("library_clips_list");
  clipsImport: LibraryBridge["clipsImport"] = (input) => run("library_clips_import", { input });
  clipsIncomingPath: LibraryBridge["clipsIncomingPath"] = () => run("library_clips_incoming_path");
  clipsAddCaptured: LibraryBridge["clipsAddCaptured"] = (input) => run("library_clips_add_captured", { input: { ...input, clip_captured: eventBody(input.clip_captured) } });
  clipsUpdate: LibraryBridge["clipsUpdate"] = (change) => run("library_clips_update", { input: change });
  clipsDelete: LibraryBridge["clipsDelete"] = (uid) => run("library_clips_delete", { input: { uid } });
  clipRef = (clip: LibraryClip): Promise<ClipRef> => run("library_clip_ref", { input: { uid: clip.uid } });

  padsList: LibraryBridge["padsList"] = () => run("library_pads_list");
  padsPut: LibraryBridge["padsPut"] = (preset) => run("library_pads_put", { input: preset });
  padsDelete: LibraryBridge["padsDelete"] = (uid) => run("library_pads_delete", { input: { uid } });

  setsList: LibraryBridge["setsList"] = () => run("library_sets_list");
  setsGet: LibraryBridge["setsGet"] = (uid) => run("library_sets_get", { input: { uid } });
  setsPut: LibraryBridge["setsPut"] = (set) => run("library_sets_put", { input: set });
  setsDelete: LibraryBridge["setsDelete"] = (uid) => run("library_sets_delete", { input: { uid } });

  historySessions: LibraryBridge["historySessions"] = (page) => run("library_history_sessions", { input: page });
  historyGet: LibraryBridge["historyGet"] = (uid) => run("library_history_get", { input: { uid } });
  historyRecordPlay: LibraryBridge["historyRecordPlay"] = (play) => run("library_history_record_play", { input: play });
  historyEndSession: LibraryBridge["historyEndSession"] = () => run("library_history_end_session");
  historyRename: LibraryBridge["historyRename"] = (change) => run("library_history_rename", { input: change });
  historyDelete: LibraryBridge["historyDelete"] = (uid) => run("library_history_delete", { input: { uid } });

  scanStart: LibraryBridge["scanStart"] = (input) => run("library_scan_start", { input });
  jobCancel: LibraryBridge["jobCancel"] = (job) => run("library_job_cancel", { input: { job } });
  rekordboxImport: LibraryBridge["rekordboxImport"] = (input) => run("library_rekordbox_import", { input });
  rekordboxExport: LibraryBridge["rekordboxExport"] = (input) => run("library_rekordbox_export", { input });
  clubExport: LibraryBridge["clubExport"] = (input) => run("library_club_export", { input });
  reportRead: LibraryBridge["reportRead"] = (path) => run("library_report_read", { input: { path } });

  subscribe(listener: (event: LibraryEvent) => void): () => void {
    return subscribe<LibraryEvent>("library://event", listener);
  }
}
