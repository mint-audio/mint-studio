# Tauri commands the UI invokes

Every `invoke` name and every event the webview listens to, by area. New areas pass one argument, `input` (the contract's request object) or a named one such as `query`, and expect rejections as the area contract's error object (`{ code, message, … }`); `src/bridge/tauri/ipc.ts` turns anything else into the area's generic failure.

**Registered** means `src-tauri` registers the command today. Rows marked **needed** are invoked by the UI against the contract and must be added by the area's owner before the Tauri build can use that bridge; in the browser the mocks in `src/bridge/mock/` serve them.

## Engine (docs/engine-protocol.md)

Implemented in `src/bridge/tauriEngine.ts`.

| Command | Status |
| --- | --- |
| `engine_reconnect` | registered |
| `engine_send` | registered |
| `engine_status` | registered |

Events: `engine://status`, `engine://batch`.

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
| `track_waveform` | registered |

Events: `prep://event`.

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
| `library_clip_ref` | needed |
| `library_clips_add_captured` | needed |
| `library_clips_delete` | needed |
| `library_clips_import` | needed |
| `library_clips_incoming_path` | needed |
| `library_clips_list` | needed |
| `library_clips_update` | needed |
| `library_club_export` | needed |
| `library_crates_add` | needed |
| `library_crates_create` | needed |
| `library_crates_delete` | needed |
| `library_crates_remove` | needed |
| `library_crates_reorder` | needed |
| `library_crates_tree` | needed |
| `library_crates_update` | needed |
| `library_cues_for_deck` | needed |
| `library_cues_get` | needed |
| `library_cues_put` | needed |
| `library_cues_save_deck` | needed |
| `library_edits_delete` | needed |
| `library_edits_list` | needed |
| `library_edits_put` | needed |
| `library_grid_clear` | needed |
| `library_grid_get` | needed |
| `library_grid_lock` | needed |
| `library_grid_put` | needed |
| `library_grid_save_deck` | needed |
| `library_history_delete` | needed |
| `library_history_end_session` | needed |
| `library_history_get` | needed |
| `library_history_record_play` | needed |
| `library_history_rename` | needed |
| `library_history_sessions` | needed |
| `library_job_cancel` | needed |
| `library_pads_delete` | needed |
| `library_pads_list` | needed |
| `library_pads_put` | needed |
| `library_rekordbox_export` | needed |
| `library_rekordbox_import` | needed |
| `library_report_read` | needed |
| `library_scan_start` | needed |
| `library_sets_delete` | needed |
| `library_sets_get` | needed |
| `library_sets_list` | needed |
| `library_sets_put` | needed |
| `library_tags_catalog` | needed |
| `library_tags_create` | needed |
| `library_tags_create_category` | needed |
| `library_tags_delete` | needed |
| `library_tags_update` | needed |
| `library_tracks_ensure` | needed |
| `library_tracks_get` | needed |
| `library_tracks_lookup` | needed |
| `library_tracks_query` | needed |
| `library_tracks_relocate` | needed |
| `library_tracks_remove` | needed |
| `library_tracks_set_content_hash` | needed |
| `library_tracks_tag` | needed |
| `library_tracks_update` | needed |

Events: `library://event`.

## Analysis (docs/analysis.md)

Implemented in `src/bridge/tauri/analysis.ts`.

| Command | Status |
| --- | --- |
| `analysis_batch` | needed |
| `analysis_cancel` | needed |
| `analysis_result` | needed |
| `analysis_set_priority` | needed |
| `analysis_submit` | needed |
| `analysis_waveform_mix` | needed |
| `analysis_waveform_stems` | needed |

Events: `analysis://event`.

## Stem setup (docs/stems.md, Setup)

Implemented in `src/bridge/tauri/setup.ts`.

| Command | Status |
| --- | --- |
| `setup_benchmark` | needed |
| `setup_cancel` | needed |
| `setup_consent` | needed |
| `setup_discard` | needed |
| `setup_first_run` | needed |
| `setup_import_file` | needed |
| `setup_import_pack` | needed |
| `setup_inspect_pack` | needed |
| `setup_install` | needed |
| `setup_plan` | needed |
| `setup_record_consent` | needed |
| `setup_status` | needed |
| `setup_use_sources` | needed |

Events: `setup://event`.

## Suggestions (docs/automix.md, Suggestions)

Implemented in `src/bridge/tauri/suggest.ts`.

| Command | Status |
| --- | --- |
| `suggest_preview` | needed |
| `suggest_run` | needed |
| `suggest_stop_preview` | needed |

## Control (docs/control.md)

Implemented in `src/bridge/tauri/control.ts`.

| Command | Status |
| --- | --- |
| `control_answer` | needed |
| `control_clients` | needed |
| `control_run` | needed |
| `control_set_workspace` | needed |

Events: `control://request`, `control://clients`.

## System dialogs

Implemented in `src/bridge/tauri/system.ts`.

| Command | Status |
| --- | --- |
| `system_pick_file` | needed |
| `system_pick_folder` | needed |
| `system_pick_save_file` | needed |
| `system_reveal` | needed |
