# Tauri commands the UI invokes

Every `invoke` name and every event the webview listens to, by area. New areas pass one argument, `input` (the contract's request object) or a named one such as `query`, and expect rejections as the area contract's error object (`{ code, message, … }`); `src/bridge/tauri/ipc.ts` turns anything else into the area's generic failure.

Every command listed is registered in `src-tauri` (`generate_handler!` in `src/lib.rs`) and granted to the main window; in the browser the mocks in `src/bridge/mock/` serve them. The shell's parity test (`src-tauri/src/command_parity.rs`) holds this document, the bridges and the shell together: every listed command is registered and every registered one listed, every command a bridge names is registered and gets the arguments it takes, and the events below are exactly those the shell emits and the bridges listen to.

## Engine (docs/engine-protocol.md)

Implemented in `src/bridge/tauriEngine.ts`.

| Command | Status |
| --- | --- |
| `engine_reconnect` | registered |
| `engine_send` | registered |
| `engine_status` | registered |

Events: `engine://status`, `engine://batch`.

Recordings: every engine the shell opens (at start and on `engine_reconnect`) first gets the shell's own `record.configure` (`client: "ui"`, `seq: 0`, whose `ack` the webview's counter, starting at 1, never waits on) naming the recordings folder: `<Music>/Mint Studio/Recordings`, or `<app data>/recordings` without a music folder or with `MINT_STUDIO_DATA_DIR` set, until an `engine_send` `record.configure` names another folder the user chose (the default folder is accepted too), which a reconnected engine then keeps. `engine_send` makes that folder before a `record.start` without `path` and rejects the command, naming the folder, when it cannot. So `record.progress` `path` is absolute, and `system_reveal` shows files in the default folder.

## Plugins (docs/plugin-api.md)

Implemented in `src/bridge/tauriHost.ts`.

| Command | Status |
| --- | --- |
| `plugins_auth_state` | registered |
| `plugins_configure` | registered |
| `plugins_grant_folder` | registered |
| `plugins_list` | registered |
| `plugins_revoke_folder` | registered |
| `plugins_set_enabled` | registered |
| `plugins_sign_in` | registered |
| `plugins_sign_out` | registered |

Events: `plugins://changed`.

## Sources

Implemented in `src/bridge/tauriHost.ts`.

| Command | Status |
| --- | --- |
| `source_list` | registered |
| `source_search` | registered |

## Track preparation and stems

Implemented in `src/bridge/tauriHost.ts`.

| Command | Status |
| --- | --- |
| `track_prepare` | registered |

Events: `prep://event`: `prep.stage`, then `prep.analysed` (what a mix load needs: `mix {path, track_hash}` or null, `beat_grid` or null, `gain_db`, the effective `analysis`), then the split's stem events. The deck loads the full mix on `prep.analysed` (engine feature `mix_load`) and switches to the stems `track_prepare` answers. Waveforms come from analysis (`analysis_waveform_mix`, `analysis_waveform_stems`).

## Hardware (docs/controller-mapping.md)

Implemented in `src/bridge/tauriHost.ts`.

| Command | Status |
| --- | --- |
| `hardware_learn_assign` | registered |
| `hardware_learn_cancel` | registered |
| `hardware_learn_start` | registered |
| `hardware_pin` | registered |
| `hardware_snapshot` | registered |

Events: `hardware://notice`.

## Automix (docs/automix.md)

Implemented in `src/bridge/tauriHost.ts`.

| Command | Status |
| --- | --- |
| `automix_apply` | registered |
| `automix_plan` | registered |
| `automix_status` | registered |
| `automix_stop` | registered |

## Library (docs/library.md)

Implemented in `src/bridge/tauri/library.ts`.

| Command | Status |
| --- | --- |
| `library_clip_ref` | registered |
| `library_clips_add_captured` | registered |
| `library_clips_delete` | registered |
| `library_clips_import` | registered |
| `library_clips_incoming_path` | registered |
| `library_clips_list` | registered |
| `library_clips_update` | registered |
| `library_club_export` | registered |
| `library_crates_add` | registered |
| `library_crates_create` | registered |
| `library_crates_delete` | registered |
| `library_crates_remove` | registered |
| `library_crates_reorder` | registered |
| `library_crates_tree` | registered |
| `library_crates_update` | registered |
| `library_cues_for_deck` | registered |
| `library_cues_get` | registered |
| `library_cues_put` | registered |
| `library_cues_save_deck` | registered |
| `library_edits_delete` | registered |
| `library_edits_list` | registered |
| `library_edits_put` | registered |
| `library_grid_clear` | registered |
| `library_grid_get` | registered |
| `library_grid_lock` | registered |
| `library_grid_put` | registered |
| `library_grid_save_deck` | registered |
| `library_history_delete` | registered |
| `library_history_end_session` | registered |
| `library_history_get` | registered |
| `library_history_record_play` | registered |
| `library_history_rename` | registered |
| `library_history_sessions` | registered |
| `library_job_cancel` | registered |
| `library_pads_delete` | registered |
| `library_pads_list` | registered |
| `library_pads_put` | registered |
| `library_rekordbox_export` | registered |
| `library_rekordbox_import` | registered |
| `library_report_read` | registered |
| `library_scan_start` | registered |
| `library_sets_delete` | registered |
| `library_sets_get` | registered |
| `library_sets_list` | registered |
| `library_sets_put` | registered |
| `library_tags_catalog` | registered |
| `library_tags_create` | registered |
| `library_tags_create_category` | registered |
| `library_tags_delete` | registered |
| `library_tags_update` | registered |
| `library_tracks_ensure` | registered |
| `library_tracks_get` | registered |
| `library_tracks_lookup` | registered |
| `library_tracks_query` | registered |
| `library_tracks_relocate` | registered |
| `library_tracks_remove` | registered |
| `library_tracks_set_content_hash` | registered |
| `library_tracks_tag` | registered |
| `library_tracks_update` | registered |

Events: `library://event`.

## Analysis (docs/analysis.md)

Implemented in `src/bridge/tauri/analysis.ts`.

| Command | Status |
| --- | --- |
| `analysis_batch` | registered |
| `analysis_cancel` | registered |
| `analysis_result` | registered |
| `analysis_set_priority` | registered |
| `analysis_submit` | registered |
| `analysis_waveform_mix` | registered |
| `analysis_waveform_stems` | registered |

Events: `analysis://event`.

## Stem setup (docs/stems.md, Setup)

Implemented in `src/bridge/tauri/setup.ts`.

| Command | Status |
| --- | --- |
| `setup_benchmark` | registered |
| `setup_cancel` | registered |
| `setup_consent` | registered |
| `setup_discard` | registered |
| `setup_first_run` | registered |
| `setup_import_file` | registered |
| `setup_import_pack` | registered |
| `setup_inspect_pack` | registered |
| `setup_install` | registered |
| `setup_plan` | registered |
| `setup_record_consent` | registered |
| `setup_status` | registered |
| `setup_use_sources` | registered |

Events: `setup://event`.

## Suggestions (docs/automix.md, Suggestions)

Implemented in `src/bridge/tauri/suggest.ts`.

| Command | Status |
| --- | --- |
| `suggest_preview` | registered |
| `suggest_run` | registered |
| `suggest_stop_preview` | registered |

## Control (docs/control.md)

Implemented in `src/bridge/tauri/control.ts`.

| Command | Status |
| --- | --- |
| `control_answer` | registered |
| `control_clients` | registered |
| `control_run` | registered |
| `control_set_workspace` | registered |

Events: `control://request`, `control://clients`.

## System dialogs

Implemented in `src/bridge/tauri/system.ts`.

| Command | Status |
| --- | --- |
| `system_pick_file` | registered |
| `system_pick_folder` | registered |
| `system_pick_save_file` | registered |
| `system_reveal` | registered |
