# Library

Contract owner: `library`. Status: **Contract v1 (reviewed: no)**. Plan: [ADR 0007](adr/0007-studio-and-booth-hybrid.md). Schemas: [`library-track`](../schemas/library-track.schema.json) (also the shared `$defs`), [`library-rule`](../schemas/library-rule.schema.json), [`library-query`](../schemas/library-query.schema.json), [`library-page`](../schemas/library-page.schema.json), [`library-crates`](../schemas/library-crates.schema.json), [`library-tags`](../schemas/library-tags.schema.json), [`library-cues`](../schemas/library-cues.schema.json), [`library-grid`](../schemas/library-grid.schema.json), [`library-edit-list`](../schemas/library-edit-list.schema.json), [`library-clip`](../schemas/library-clip.schema.json), [`library-pad-preset`](../schemas/library-pad-preset.schema.json), [`library-history`](../schemas/library-history.schema.json), [`library-set`](../schemas/library-set.schema.json), [`library-event`](../schemas/library-event.schema.json), [`library-error-code`](../schemas/library-error-code.schema.json), [`library-export-report`](../schemas/library-export-report.schema.json), [`rekordbox-report`](../schemas/rekordbox-report.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`, plus the rekordbox XML fixture [`schemas/fixtures/rekordbox-xml/collection.xml`](../schemas/fixtures/rekordbox-xml/collection.xml). Validate with `node scripts/contracts/check.mjs library` and `... rekordbox`.

The library is the DJ's collection above the source plugins: every track the DJ has touched, with stable identity, analysis summary, user fields, crates, smart crates, tags, history, saved cues and loops, grid overrides, edit lists, clips, pad grid presets and sets, plus rekordbox XML exchange and "Export for club". Crate `crates/library` (`mint-studio-library`, rusqlite with bundled SQLite), used in-process by the app shell and the `mint` CLI. It never talks to the engine and never runs DSP: hashes and analysis results are handed to it.

## Storage

| Item | Rule |
| --- | --- |
| File | `<app data>/library/library.db` (Tauri `app_data_dir` of `app.mint.studio`: Windows `%APPDATA%\app.mint.studio`, macOS `~/Library/Application Support/app.mint.studio`, Linux `$XDG_DATA_HOME/app.mint.studio`). Beside it: `clips/` (clip store), `backups/`, `reports/`. The CLI finds the same path; [control](control.md)'s `--data-dir <dir>` (or `MINT_STUDIO_DATA_DIR`) replaces `<app data>` and the library opens `<dir>/library/library.db`. Tests pass `OpenOptions.path` directly. |
| Journal | WAL, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`. |
| Concurrency | Any number of readers; SQLite's one writer. The app and the CLI may both open the file. Writes are short transactions (a scan commits every 500 rows). A writer that cannot get the lock within 5 s fails with `busy`; nothing retries automatically. Long jobs take a row in `jobs` (`kind`, `scope`, `pid`, `heartbeat_at` every 2 s); a second job of the same kind and scope fails with `busy` while the heartbeat is under 10 s old, and a stale row is taken over. |
| Change detection | `meta.revision` increments in every write transaction. Each open connection polls `PRAGMA data_version` every 250 ms; a change made by another process emits `library.changed` with `external: true`. |
| Schema version | `PRAGMA user_version`. Migrations are forward-only numbered SQL files in `crates/library/migrations/NNNN_name.sql`, each run in one transaction. A file newer than the code is refused (`schema_too_new`) and never modified; there is no downgrade. |
| Backup | On open, before any migration, and at most once per 24 h otherwise: SQLite online backup to `backups/library-<YYYYMMDDTHHMMSSZ>.db`. Keep the 7 newest daily backups and the 3 newest `pre-migration-v<N>` backups. A read-only open never backs up. |
| Corruption | On open: `PRAGMA quick_check`. On failure, or `SQLITE_CORRUPT`/`SQLITE_NOTADB` at any time: close, rename the file to `library.corrupt-<ts>.db`, restore the newest backup that passes `PRAGMA integrity_check`, reopen, emit `library.recovered` once. No passing backup: start an empty library and emit `library.recovered` with `restored_from: null`. Clip files are never deleted by recovery; clips missing from the restored database are re-registered from `clips/` as imported clips named by file, `beats_per_bar` 4, gain 0 and **tempo unknown** (`bpm` and `beats` null: neither the engine's capture WAV nor the clip store's FLAC records a tempo) until the DJ sets it with `clips_update`. Never silent. |
| Read-only | `OpenOptions { read_only: true }` (CLI queries, a second app instance): every write fails with `read_only`. |

## Track identity

- **`uid`**: ULID assigned when the track enters the library; every other table refers to it. Never reused.
- **Content hash** (`content_hash`): the stems cache's `track-hash`, SHA-256 of the decoded PCM ([stems](stems.md#cache)). The library does not decode; whoever decodes the track (analysis, stems, deck load) calls `tracks_set_content_hash`.
- **Locations**: one or more `(plugin_id, track_id)` with `status` (`ok`, `missing`, `unavailable`), `change_token` (the source's `contentChangeToken`), local `file {path, size_bytes}` when known (Local files: `fileSize` and a file-kind `track.resolve`), and exactly one `primary` (the one loaded). `(plugin_id, track_id)` is unique across the library. The size is stored even without a path: `tracks_ensure` and `scan_page` take it from `file.size_bytes`, else from the source's `fileSize`, so a source that gives no paths still has its moved files re-linked (see Moved files); a location's `file` is reported only once its path is known. File times are not stored: the `contentChangeToken` (Local files `<mtime ns>-<size>-r<tag reader version>`) carries them.
- **Artwork**: the library stores what the source reports and never image bytes. `meta.artwork` is the source's `artwork` URI verbatim; `meta.artwork_embedded: true` records `artworkEmbedded` (the cover is in the file's tags). The two exclude each other (`tracks_ensure` refuses both with `invalid_argument`). To show an embedded cover the app shell asks the primary location's source through the plugin host (`track.artwork {id: track_id}`, cached by the host as [plugin API](plugin-api.md) says); for a `file:` or `https` `artwork` it fetches through the plugin host as well. Both follow the latest source report of the track.
- **Files outside every source**: rekordbox import and clip sources may name a file no source lists. It gets the reserved location `plugin_id: "app.mint.studio.file"`, `track_id` the absolute path; the app shell resolves it as a file. When a Local files scan later reports the same path, that location replaces it.

`identity` states and upgrades:

| State | Meaning | Becomes |
| --- | --- | --- |
| `provisional` | Seen, not decoded. Identified by `(plugin_id, track_id, change_token)`: for Local files the id is the root-relative path and the token `<mtime ns>-<size>-r<tag reader version>`, so this is the cheap path+size+mtime identity; remote tracks by `(plugin_id, track_id)`. | `content` on `tracks_set_content_hash`. |
| `content` | Hash known and the primary file unchanged since. | `stale` when a scan sees a different `change_token` (tags edited or file replaced). |
| `stale` | Hash known, file changed. Analysis and cues stay. A `hash` job re-hashes. | `content` with the same hash (tag edit: nothing else changes) or a new hash (audio replaced: analysis summary cleared, cues kept, `library.changed`). |

**Merge**: when a hash arrives that another track already has, the two are one track. The survivor is the older `added_at`. Locations are unioned (survivor's primary stays); each user field keeps the survivor's value unless empty, then takes the other's; tags, crate entries, history, cues (de-duplicated by kind, index and position within 1 ms; the survivor's `cue` point wins), edit lists and clips' source refs are re-pointed; play counts add. The loser's uid goes to `track_aliases(old_uid → uid)`: every API that takes a track uid resolves aliases, so stale references from the UI, sets or reports keep working. Emits `library.changed` with `merged`.

**Moved files** re-link by hash: a scan that finds a location missing and a new file queues the new file first for hashing when its size equals a missing location's size; when the hash matches, the new location joins the old track (no new track remains) and the old location is removed. Counted as `relinked`. `tracks_relocate` does the same by hand and refuses (`invalid_argument`) a file whose hash differs when the track has a hash.

## Tables

| Table | Key | Columns (beyond the key) |
| --- | --- | --- |
| `meta` | `key` | `revision`, `created_at`, `app_version_last_open` |
| `tracks` | `uid` | `content_hash` (unique, nullable), `identity`, source fields (`title`, `artist`, `album`, `genre`, `year`, `label`, `source_comment`, `duration_ms`, `artwork`, `artwork_embedded` (0/1, schema 2), `bpm_hint`, `key_hint`, `extra` JSON), `overrides` JSON (title, artist, album, genre, year, label, key), analysis summary (`bpm`, `key_tonic`, `key_mode`, `key_confidence` (schema 3), `energy`, `loudness_lufs`, `grid_trust`, `beats_per_bar`, `downbeat_index`, `analyzed_at`, `analysis_version`), effective `eff_bpm`, `eff_key` (maintained on write), `rating`, `colour`, `comment`, `play_count`, `imported_play_count`, `last_played_at`, `has_stems`, `added_at`, `updated_at` |
| `track_locations` | `(plugin_id, track_id)` | `track`, `status`, `primary`, `change_token`, `path`, `size_bytes`, `seen_at` |
| `source_watermarks` | `plugin_id` | `watermark` (last completed `library.scan`), `scanned_at` |
| `track_aliases` | `old_uid` | `uid` |
| `tracks_fts` | FTS5 (`unicode61 remove_diacritics 2`) | title, artist, album, genre, label, comments, tag names, file name; kept in step by triggers |
| `tag_categories` / `tags` / `track_tags` | `uid` / `uid` / `(track, tag)` | `name`, `position` / `category`, `name`, `position` |
| `crate_nodes` | `uid` | `parent`, `kind` (`folder`, `crate`, `smart`), `name`, `position`, `rules` JSON, `limit` JSON |
| `crate_entries` | `(crate, track)` | `position` |
| `history_sessions` / `history_plays` | `uid` | `name`, `started_at`, `ended_at` / `session`, `track`, `deck`, `started_at`, `played_ms`, `counted`, `edit_list` |
| `cues` | `uid` | `track`, `kind`, `index`, `name`, `colour`, `position_ms`, `position_beats`, `loop_length_ms`, `loop_length_beats`, `active_loop`; unique `(track, kind, index)` |
| `grid_overrides` | `track` | `beats_per_bar`, `markers` JSON (markers form) or `beats` JSON + `bpm` + `downbeat_index` (beats form), `locked`, `origin`, `updated_at` |
| `edit_lists` | `uid` | `track`, `name`, `position`, `beats_per_bar`, `regions` JSON, `created_at`, `updated_at` |
| `clips` | `uid` | the `library-clip` fields |
| `pad_presets` | `uid` | `name`, `quantize`, `pads` JSON, timestamps |
| `sets` | `uid` | `name`, `arrangement` JSON, timestamps |
| `jobs` | `uid` | `kind`, `scope`, `pid`, `state`, `heartbeat_at` |

Indexes: every sortable and filterable column of `tracks`, `track_locations(track)`, `crate_entries(crate, position)`, `history_plays(session, started_at)`, `cues(track)`, `track_locations(change_token)`.

## Rust API

`Library::open(&OpenOptions { path, read_only }) -> Result<Library, LibraryError>`; `LibraryError { code /* library-error-code */, message }`. Every function is synchronous, takes `&self`, and is safe to call from any thread (an internal connection pool; one write connection). Shapes below are the schemas'. Function names are what the [control](control.md) registry's `calls` name (`library:<function>`); the registry, not this document, assigns command ids (`library.search`, `track.tag`, `crate.add`, …).

**Transactions**: `Library::transaction(|tx: &Tx| -> Result<T, LibraryError>) -> Result<T, LibraryError>` runs the closure in one write transaction (`BEGIN IMMEDIATE`; `busy` if the write lock is not had within 5 s). `Tx` offers every non-job function below with the same inputs and outputs. Calls inside see the earlier calls' writes; `Ok` commits once (one `meta.revision` bump, one `library.changed` with the union of areas and tracks), `Err` or a panic rolls everything back and emits nothing. Nesting: `tx.transaction(…)` is a savepoint (an inner `Err` rolls back only the inner calls). Not available inside (they exist on `Library` only): jobs and the calls that drive them (`scan_start`, `scan_page`, `scan_fail`, `hash_*`, `job_cancel`, `rekordbox_import`/`_export`, `club_export`, `clips_import`), `source_availability`, `clip_ref`, `subscribe`, and the clip-store file moves of `clips_add_captured`/`clips_delete` (they answer `invalid_argument` inside a transaction). Calling the `Library` itself from inside the closure on the same thread fails `busy` (it would wait for its own lock). Control's atomic scripts use this.

| Function | Input | Output |
| --- | --- | --- |
| `tracks_query` | `library-query` | `library-page` |
| `tracks_get` | `{uids}` (≤ 500, aliases resolved) | `{tracks: library-track[]}`; unknown uids omitted |
| `tracks_lookup` | `{plugin_id, track_id}` or `{content_hash}` | `library-track` or `not_found` |
| `tracks_ensure` | `{plugin_id, track: plugin-api Track, file?}` | `library-track` (adds a provisional track if new; used on deck load, crate add, analysis) |
| `tracks_update` | `{uid, rating?, colour?, comment?, overrides?: {field: value \| null}}` (`null` clears an override) | `library-track` |
| `tracks_tag` | `{uids, add: tag uid[], remove: tag uid[]}` | `{updated}` |
| `tracks_set_content_hash` | `{uid, content_hash}` | `{uid, merged_from: uid[]}` (`uid` is the survivor) |
| `tracks_set_analysis` | `{content_hash, summary: analysisSummary}` (applies to the track with that hash; the decoder calls `tracks_set_content_hash` first). From an `analysis-result`: `bpm` = `grid.bpm`, `key`, `key_confidence` = `key.confidence` (null exactly when `key` is; `invalid_argument` otherwise), `energy`, `loudness_lufs`, `grid_trust` = `grid.trust`, `beats_per_bar` = `grid.beats_per_bar`, `downbeat_index` = `grid.downbeat_index`, `analysis_version` verbatim, `analyzed_at` the result's time; with `grid: null`, `bpm`, `grid_trust`, `beats_per_bar` and `downbeat_index` are null (the UI's "no grid" badge). `downbeat_index` is null exactly when `beats_per_bar` is (`invalid_argument` otherwise) | `{uid}` or `not_found` |
| `tracks_set_stems` | `{content_hash, has_stems}` | `{uid}` |
| `tracks_relocate` | `{uid, plugin_id, track_id, file?}` | `library-track` |
| `tracks_remove` | `{uids}` | `{removed}`; also deletes their cues, grids, edit lists, crate entries and tags; history plays and clips keep the uid as a dangling reference shown as "removed track" |
| `crates_tree` | – | `library-crates` |
| `crates_create` | `{parent, kind, name, position?, smart?}` | node |
| `crates_update` | `{uid, name?, parent?, position?, smart?}` | node (`cycle` if moved under itself, `not_a_folder` for a non-folder parent) |
| `crates_delete` | `{uid}` (a folder deletes its subtree) | `{deleted}` |
| `crates_add` / `crates_remove` / `crates_reorder` | `{crate, tracks, position?}` / `{crate, tracks}` / `{crate, tracks (the full new order)}` | `{added, already_present}` / `{removed}` / `{}` (`invalid_argument` unless the set equals the crate's) |
| `tags_catalog` | – | `library-tags` |
| `tags_create_category` / `tags_create` / `tags_update` / `tags_delete` | `{name, position?}` / `{category, name, position?}` / `{uid, name?, category?, position?}` / `{uid}` | category / tag / tag / `{deleted}` |
| `cues_get` / `cues_put` | `{track}` / `library-cues` (replaces the whole list) | `library-cues` |
| `cues_save_deck` | `{track, cues_changed: engine deck.cues.changed (the event's body, or the whole event with its envelope `v`, `frame`, `event`), beat_grid: the deck's grid (deck.load shape)}` | `library-cues` (merged, see [Saved cues](#saved-cues-and-loops)) |
| `cues_for_deck` | `{track}` | `{cue_point?, hot_cues, saved_loops}` in `deck.load`'s shapes (the caller leaves `saved_loops` out when it loads the deck without a grid: the engine refuses them there) |
| `tracks_analysis_override` | `{uid}` | `analysis-override` or null (see [Beat grid overrides](#beat-grid-overrides)) |
| `grid_get` / `grid_put` / `grid_lock` / `grid_clear` | `{track}` / `library-grid` minus `updated_at` (either form) / `{track, locked, beat_grid?}` / `{track, beat_grid: the analysis grid in deck.load shape, or null without one}` | `library-grid` or null / `library-grid` / `library-grid` / `{}` (`grid_locked` when locked; cue beats recomputed on `beat_grid`) |
| `grid_save_deck` | `{track, beat_grid: engine deck.beatgrid.changed beat_grid, or null}` | `library-grid` (beats form, `origin: "user"`), or null when `beat_grid` is null (the override is removed); `grid_locked` when locked |
| `edits_list` / `edits_put` / `edits_delete` | `{track}` / `library-edit-list` (new uid = create) / `{uid}` | `{edit_lists}` / `library-edit-list` / `{deleted}` |
| `clips_list` / `clips_import` / `clips_add_captured` / `clips_update` / `clips_delete` | `{}` / `{path, name?, bpm?, beats?}` / `{clip_captured: engine clip.captured event (its body, or the whole event with its envelope), track, name?, colour?}` / `{uid, name?, colour?, gain_db?, bpm?, beats?}` / `{uid}` | `{clips}` / `library-clip` / `library-clip` / `library-clip` / `{deleted}` |
| `clip_ref` (on `Library`, not a registry call) | `library-clip` | `engine-clip-ref`; `invalid_argument` while the clip's tempo is unknown |
| `pads_list` / `pads_put` / `pads_delete` | – / `library-pad-preset` / `{uid}` | `{presets}` / preset / `{deleted}` |
| `sets_list` / `sets_get` / `sets_put` / `sets_delete` | – / `{uid}` / `library-set` / `{uid}` | `{sets: [{uid, name, updated_at}]}` / `library-set` / `library-set` / `{deleted}` |
| `history_sessions` / `history_get` | `{limit, before?}` (`before` is a session uid, not a date-time: the page holds the sessions that started before that session's `started_at`) / `{uid}` | `{sessions: [{uid, name, started_at, ended_at, plays: count}]}` / `library-history` |
| `history_record_play` | `{track, deck, started_at, played_ms, ended: bool, reached_end?: bool (default false), edit_list?}` | `{play, counted}` (`invalid_argument` once that play has `ended`) |
| `history_end_session` / `history_rename` / `history_delete` | `{}` / `{uid, name}` / `{uid}` | `{}` |
| `scan_start` | `{plugin_id, full?}` | `{job, since?}`: page `library.scan` with this `since` (absent for `full` or with no stored watermark) |
| `scan_page` | `{job, tracks: [{track: plugin-api IndexedTrack, file?: {path, size_bytes}}] (≤ 500), removed?: id[] (≤ 1000), reset?, next \| watermark (exactly one), total?}`: one `library.scan` result | `{state: running \| done \| cancelled, counts}` |
| `scan_fail` | `{job, error: {code, message}}` | `{}` |
| `source_availability` | `{plugin_id, available}` | `{updated}` (tracks touched) |
| `hash_start` / `hash_next` / `hash_result` | `{plugin_id?}` / `{job, limit 1–500}` / `{job, track, content_hash \| error}` (exactly one) | `{job}` / `{items: [{track, plugin_id, track_id, path?, relink}], done}` / `{uid, merged_from, relinked}` |
| `job_cancel` | `{job}` | `{}` |
| `rekordbox_import` / `rekordbox_export` | see [rekordbox XML](#rekordbox-xml) | `{job}`; report on `library.job` done |
| `club_export` | see [Export for club](#export-for-club) | `{job}` |
| `subscribe` | callback | `library-event`s |

`clips_import` accepts WAV, AIFF, FLAC, MP3 and copies the audio into the clip store as FLAC (`<uid>.flac`); without `bpm`/`beats` the clip is stored with the analysis crate's tempo if the caller supplied it, else refused with `invalid_argument`. Capture: the app shell sends `clip.capture` with `path` = `<library>/clips/.incoming/<new uid>.wav` and passes the resulting `clip.captured` to `clips_add_captured`, which moves the file to `clips/<uid>.wav` (same volume, a rename), takes `bpm`, `beats` and `source_regions` from the event and the content hash from the track. Files left in `.incoming/` are deleted on a writable open once they are an hour old (younger ones may be another process's capture in flight); a library refused with `schema_too_new` is left alone, its folders included. If the transaction fails, the capture is moved back to `.incoming/`, so the call can be retried.

### The app shell's side (`Host`)

The library never talks to source plugins, the analysis cache, the stems cache or the engine. What rekordbox exchange and "Export for club" need from them comes through one trait the app shell implements and installs with `Library::set_host(Arc<dyn Host>)` (`Send + Sync`; called from job threads):

| Method | Returns | Used by | Without a host |
| --- | --- | --- | --- |
| `locate(path: &str)` | `Option<Located {plugin_id, track: plugin-api Track, file?}>`: the source track listing that file (plugin-api `track.locate` then `track.get`), or none | rekordbox import, for every file found on disk | the file keeps an `app.mint.studio.file` location |
| `analysis_grid(content_hash)` | `Option<BeatGrid>` (`deck.load` shape): `analysis::beat_grid` of the cached result | rekordbox and club export `TEMPO` for tracks without an override | no `TEMPO` for those tracks (`no_grid` in club reports) |
| `resolve_file(plugin_id, track_id)` | `Result<PathBuf, LibraryError>`: a local file with the track's audio from the plugin host's resolve cache; errors `not_resolvable` (no `resolve`) or `source_unavailable` (offline, disabled) | club export of remote tracks | remote tracks skipped `source_unavailable` |
| `stems(content_hash)` | `Option<StemsInfo {model_id, sample_rate}>`: the track's stems cache entry when `ready`; only chooses what an edit renders from | club export `render_edits` | every edit renders from the full mix |
| `render_edit(&RenderEdit {track, content_hash, edit_list, beat_grid, stems: Option<StemsInfo>, source, output})` | `Result<(), LibraryError>`: the edit list rendered by the engine's offline export to a 16-bit WAV at `output`, from `stems` when given, else from the full mix of `source` (the file the export copies) at its decoded rate (see Export for club) | club export `render_edits` | not called: with no host every edit is skipped `render_failed` |

## Tracks

- **Effective values**: `meta.title`… = override if set, else source value. `meta.bpm` = grid override's first marker's `bpm` (markers form) or its `bpm` (beats form), else `analysis.bpm`. `meta.key` = key override, else `analysis.key`. Source `bpm_hint`/`key_hint` are shown but never used for sort, filter or suggestions. Overrides are never written back to files.
- `rating` 0–5 (0 = unrated). `colour` one of the 8 track colours (`library-track` `$defs/colour`, the rekordbox palette, exact RGB in the schema) or null. `comment` ≤ 1024 chars.
- **Tags**: rekordbox "My Tag" style. New libraries start with empty categories Genre, Components and Situation. A tag belongs to one category; names unique per category, case-insensitive (`duplicate_name`). Deleting a category deletes its tags and their assignments.
- **Key notation**: stored as `{tonic, mode}`. Camelot number: major `((7·tonic) mod 12 + 7) mod 12 + 1` with `B`; minor uses the relative major (`tonic + 3`) with `A` (C = 8B, Am = 8A). Display notation is a UI setting.

## Queries and rules

- **Search** (`text`): FTS5 match over the columns in Tables, terms AND-ed, last term a prefix, `"…"` a phrase; diacritics folded. Ranking `bm25` with weights title 4, artist 3, others 1.
- **Filter** (`filter`) and **smart crates** share `library-rule`. Fields and operators:

| Field | Operators | Value |
| --- | --- | --- |
| `title`, `artist`, `album`, `genre`, `label`, `comment`, `file_name`, `any_text` | `contains`, `not_contains`, `is`, `is_not`, `starts_with` | string, case- and diacritic-insensitive |
| text fields, `year`, `bpm`, `key`, `energy`, `colour` | `is_empty`, `is_not_empty` | – |
| `bpm`, `energy`, `loudness_lufs`, `duration_s`, `year`, `rating`, `play_count` | `eq`, `ne`, `lt`, `lte`, `gt`, `gte` / `between` | number / `[low, high]` inclusive |
| `bpm` | `near` | `{bpm, pct, half_double}`: within ±pct %, optionally also of bpm/2 and bpm·2 |
| `key` | `is`, `is_not`, `compatible_with` | key. Compatible: same key, Camelot ±1 in the same letter, or same number other letter |
| `tag` | `has_any`, `has_all`, `has_none` | tag uids |
| `colour` | `in`, `not_in` | colours |
| `date_added`, `last_played` | `in_last_days`, `not_in_last_days` / `before`, `after` | days / local date |
| `has_stems`, `has_cues`, `has_edits`, `analyzed`, `missing`, `grid_locked` | `is` | bool |
| `source` | `is`, `is_not` | plugin id (any location) |
| `crate` | `in`, `not_in` | crate or folder uid; a smart crate is refused (`invalid_rule`), so rules never recurse |

  Numeric rules on fields that are null do not match (except `is_empty`). Groups nest at most 4 deep; a deeper tree, an inverted `between`, or an unknown tag or crate uid is `invalid_rule`. Smart crates are evaluated on read (compiled to SQL), never materialised; `limit` keeps the first `count` in its sort order.
- **Paging**: keyset. `next` is an opaque cursor encoding the query hash and the last row's sort key plus uid; it is valid while the query is identical, and results reflect the current revision (rows written since may shift). `total` is exact.
- **Facets**: first page only; per field, value counts over the whole result, most frequent first, at most 200. `bpm` buckets are `floor(eff_bpm)`, `key` values Camelot strings, `tag` values tag uids, `source` plugin ids.
- **Budget**: on a generated 100 000-track library, a first page of 100 with text, a three-rule filter, sort and three facets returns in ≤ 100 ms, a following page in ≤ 30 ms. The crate's benchmark (`cargo bench -p mint-studio-library`) reports the measured numbers; a regression past the budget fails it.

## Crates and folders

Folders hold folders, crates and smart crates; crates hold tracks in a hand-set order; a track is at most once per crate (`crates_add` reports `already_present`). Positions are dense `0..n-1` among siblings and entries; inserts shift. Sibling names are unique, case-insensitive (`duplicate_name`). Querying a folder scope returns the distinct tracks of every crate and smart crate below it, sorted by the query's sort (default `date_added desc`).

## Saved cues and loops

- One list per track, four kinds matching the engine's `deck.load` lists: the `cue` point (no index, no loop, at most one per track; engine `cue_point`), `hot` cues (`index` 1–16, no loop; engine `hot_cues`), saved `loop`s (`index` 1–8, `loop` required, `length_beats` ≤ 64; engine `saved_loops`), and `memory` cues (no index, optional loop; shown as markers, not sent to the engine). `(kind, index)` unique. Each has `name` ≤ 64 and `colour` any `#rrggbb` or null. `position_ms` from the start of the decoded audio is the truth; `position_beats` and `length_beats` are recomputed from the effective grid whenever the grid changes. Without a grid `position_beats` and a memory loop's `length_beats` are null; a saved loop always has `length_beats` (it is how the engine plays the loop) and keeps its last value until a grid returns.
- At most one cue has `active_loop` (the loop is engaged when the track loads); `cues_put` refuses a second (`invalid_argument`), and an `active_loop` without `loop`.
- Positions beyond the track's `duration_ms` are refused (`invalid_argument`); unknown duration accepts any.
- **Saving from a deck** (`cues_save_deck`; the registry's `deck.cue.set`, `deck.hotcue.*` and `deck.loop.saved.set` persist through it, never through `cues_put`): `deck.cues.changed` carries positions only, so it is merged into the stored list by `(kind, index)`:

| Event part | Stored |
| --- | --- |
| `cue_point {beat, ms}` | The `cue` entry: `position_ms` = `ms`, `position_beats` = `beat`. A cue point at 0 ms with no stored `cue` creates none (0 is the engine default). |
| `hot_cues[] {index, beat, ms}` | Same index stored: position updated, `uid`, `name`, `colour` kept. New index: new uid, `name` "", `colour` null. Stored hot cue absent from the event: deleted. |
| `saved_loops[] {index, start_beat, start_ms, beats}` | As hot cues; `position_ms` = `start_ms`, `length_beats` = `beats`, `length_ms` = time at `start_beat + beats` − time at `start_beat` on `beat_grid` (linear between beats, the last interval extended). `active_loop` kept while the index survives. |
| – | `memory` cues untouched. |

- **Loading a deck** (`cues_for_deck`): `cue_point` = `{ms: position_ms}` of the `cue` entry (absent without one), `hot_cues` = `[{index, position: {ms}}]`, `saved_loops` = `[{index, start: {ms}, beats: length_beats}]`; the caller drops `saved_loops` when it loads the deck without a grid (the engine refuses them on a gridless deck). `memory` cues and `active_loop` stay in the UI (it engages the active loop with `deck.loop.recall` after `deck.loaded`).

## Beat grid overrides

The analysis grid is the default. An override (`library-grid`) has `beats_per_bar` 2–12 (the range of `analysis-override` and automix; 1 is refused, `invalid_argument`) and exactly one of two forms:

| Form | Fields | Written by |
| --- | --- | --- |
| markers | `markers[] {position_ms, bpm 20–400, beat_in_bar}`, each starting a constant-tempo segment | `grid_put`, rekordbox import |
| beats | `beats[]` (seconds, strictly ascending, ≥ 0), `bpm`, `downbeat_index` (< `beats_per_bar` and < the beat count): the engine's `beat_grid` verbatim | `grid_save_deck`, `grid_lock` without an override, `grid_put` |

User edits from a deck (engine `deck.beatgrid.*`) are saved by `grid_save_deck` with the whole grid from `deck.beatgrid.changed` (the registry's `deck.beatgrid.save` calls it): stored in beats form exactly as sent (`beats_per_bar` absent → 4), so no conversion happens and a reload plays the grid that was edited. Cue `position_beats`, edit-list `source_beat` and analysis sections are beat indices on that same `beats[]`, so they do not drift. `locked: true` freezes it: analysis re-runs and imports never replace it, and `grid_put`/`grid_clear`/`grid_save_deck` answer `grid_locked` until `grid_lock {locked: false}`. The library never reads the analysis cache, so whoever removes an override hands in the grid the track falls back to: `grid_clear {track, beat_grid}` takes the analysis grid (`analysis::beat_grid` of the result, `deck.load` shape; null when analysis has none, `invalid_argument` if it is not a valid beats-form grid) and recomputes cue beats on it. `deck.beatgrid.reset` on a deck loaded without a grid sends `beat_grid: null`: `grid_save_deck` with null removes the override (the deck is back to the gridless state it was loaded in; the track had no analysis grid) and answers null, so cue beats go null as above. Locking a track without an override (`grid_lock {track, locked: true, beat_grid}`, `beat_grid` the effective grid in `deck.load` shape; missing → `invalid_argument`) stores it in beats form with `origin: "analysis"`.

`tracks_analysis_override {uid}` returns the `analysis-override` for `analysis::effective`: beats form → `grid.kind: beats` `{beats, downbeat_index, beats_per_bar}` verbatim (the same numbers the engine sent); one marker → `grid.kind: steady` `{bpm, anchor_seconds: position_ms/1000 of the first downbeat at or after 0, beats_per_bar}`; several markers → `grid.kind: beats`, the beats of every segment from the first non-negative beat to `duration_ms` (`downbeat_index` the first beat whose `beat_in_bar` is 1); no grid override → no `grid`; a key override → `key`. The library stores overrides; analysis applies them.

## Edit lists

Named versions per track (`library-edit-list`): `regions` is the engine's `deck.edit.set` list verbatim (`[{source_beat, beats}]`, integer beats from the first grid beat, `source_beat` a downbeat, `beats` whole bars, 1–512, repeats and overlaps allowed); `edits_put` refuses regions off the effective grid's bars (`invalid_argument`): with an override its beats decide; without one, the analysis summary's `beats_per_bar` and `downbeat_index` (bars start at beats `downbeat_index + k·beats_per_bar`, so pickup beats before `downbeat_index` start none); a track with neither has no bars and refuses every edit list. When the grid changes, regions keep their beats (they are musical positions); if `beats_per_bar` changes, the edit list is kept and flagged in the UI by comparing `beats_per_bar`.

## Clips and pad grid presets

- **Clips** (`library-clip`): audio in the clip store `clips/<uid>.<flac|wav>`, owned by the library (deleting a clip deletes the file). `captured` clips record their `source` (track, content hash, `stems` as `"mix"` or a stem list, `source_regions` from `clip.captured`). The engine gets an `engine-clip-ref` `{path: <clip store>/<file>, bpm, beats, start_ms, gain_db}` from `Library::clip_ref`; `bpm`, `beats` and `gain_db` share its ranges. `bpm` and `beats` are both null while the tempo is unknown (only clips re-registered by recovery); such a clip can be placed in presets but `clip_ref` refuses it (`invalid_argument`) until `clips_update` gives `bpm` or `beats` (the other follows from the audio's length after `start_ms`, quarter beats, as in `clips_import`).
- **Pad grid presets** (`library-pad-preset`): assignments of clips to pads, `row` and `column` 1–8, with `launch_mode` (`loop`, `retrigger`, `oneshot`, `gate`: the engine's `clip.load` `mode`), a grid `quantize` and optional per-pad `quantize` (`off`, `beat`, `bar`, `2bars`, `4bars`: the engine's `grid.quantize` values; per-pad values are sent as `clip.launch` `quantize`), `gain_db` (replaces the clip's) and `colour`. `(row, column)` unique; unknown clip uids refused (`not_found`). Deleting a clip removes it from every preset.

## Sets

A set is an automix arrangement (`automix-arrangement`, stored verbatim) with a name. Its `(plugin_id, track_id)` refs resolve through `track_locations`; a ref no location matches shows as missing.

## History

- A **session** opens at the first counted play after app start, or after 2 h without plays, and ends on `history_end_session`, app exit, or that 2 h gap.
- `history_record_play` is called by the app shell when a deck stops playing a track (`ended: false`) and when it ejects it or loads another (`ended: true`, which closes the play; later reports for it are `invalid_argument`), with audible `played_ms` (playing and not silenced by fader or crossfader) and `reached_end: true` once the deck played to the track's end. Reports with the same `track`, `deck` and `started_at` update one play. A play is **counted** when `played_ms ≥ 30 000` or `reached_end`; counted plays raise `play_count` and set `last_played_at` (once per play). Uncounted plays are stored but hidden by default.

## Sync with sources

- **What enters the library**: a track is added (provisional) when a scan enumerates it, or when it is loaded on a deck, added to a crate, analysed, split, tagged or rated (`tracks_ensure`). Browsing or searching a source adds nothing.
- **Scan** (`scan_start {plugin_id, full?}`): only for sources with the `index` capability (plugin API revision 1). Pages `library.scan {since: stored watermark, limit: 500}` (no `since` when `full` or none stored); the final page's `watermark` is stored only when the scan completes. Local files is scanned on start, on its `library.changed` notifications (id lists go straight to `track.get`), and on demand. A remote source is scanned only when the user enables "index this source" in its settings. One scan per source at a time (`busy`). A source without `index` is never scanned; its tracks enter only through `tracks_ensure`.
- **Incremental**: a track whose `contentChangeToken` equals the stored `change_token` is skipped (`unchanged`). Changed: source fields refreshed; a track with a hash goes `stale`. `full: true` re-indexes everything.
- **Missing**: ids in `removed`, and after a full or `reset` scan that completed every indexed location it did not return, become `missing`; an interrupted or failed scan marks nothing. A disabled, signed-out or offline source marks its locations `unavailable`. Scans never delete tracks.
- **Remote sources**: the library stores the location, the source metadata snapshot, `change_token`, and everything the user adds. No audio is stored; audio comes from the plugin host's resolve cache. A remote track gets a content hash the first time it is decoded.
- Progress is `library.job` with `kind: "scan"`, `counts`, and `total: null` until the source reports a total.
- **Who drives it**: the library never talks to plugins. The app shell calls `scan_start`, pages `library.scan {since, limit: 500}` against the source, and hands each result to `scan_page` (applied in one transaction). `scan_page` answers `running` (fetch the next page), `done` (the final page, the one with `watermark`, marked what is gone `missing`, stored the watermark and ended the job) or `cancelled` (after `job_cancel`; nothing of that page is applied: stop paging). `reset: true` is allowed on the first page only and makes the scan full. A source error mid-scan goes to `scan_fail`: the job ends `failed`, nothing is marked missing and the stored watermark stays. A wrong page shape is `invalid_argument` and leaves the job running; a storage error fails the job.
- **Availability**: `source_availability {plugin_id, available: false}` (offline, disabled, signed out) marks the source's `ok` locations `unavailable`; `available: true` turns them back to `ok`. `missing` stays `missing`.
- **Hash job**: `hash_start {plugin_id?}` (one per scope, `busy` otherwise) hands out, through `hash_next {job, limit}`, the primary `ok` location of tracks to hash: re-link candidates first (a provisional track whose file size equals a missing location's, `relink: true`), then `stale` tracks; `path` is set for local files. The app shell decodes each (resolving remote ones) and answers `hash_result` with `content_hash` (stored as `tracks_set_content_hash`, merging and re-linking as in Track identity) or `error` (counted `failed`). A track not handed out by the job is `invalid_argument`. An empty `hash_next` answer ends the job `done`; after `job_cancel` it ends `cancelled` and answers empty.

## Events (`library-event`)

| Event | Fields |
| --- | --- |
| `library.changed` | `revision`, `external`; when local: `tracks {added, updated, removed}`, `merged[] {from, into}`, `areas[]` (`crates`, `tags`, `cues`, `grids`, `edits`, `clips`, `pad_presets`, `sets`, `history`) |
| `library.job` | `job`, `kind` (`scan`, `hash`, `rekordbox_import`, `rekordbox_export`, `club_export`, `clip_import`), `state` (`running`, `done`, `failed`, `cancelled`), `source?`, `done`, `total`, `counts?`, `report?` (path of the report JSON), `error?` (failed only). At most 4 per second per job, plus every state change. |
| `library.recovered` | `corrupt_copy`, `restored_from` (`{file, created_at}` or null) |

## rekordbox XML

rekordbox's `DJ_PLAYLISTS` XML (UTF-8; a BOM is accepted on read). Import and export each write a `rekordbox-report` to `reports/rekordbox-<import|export>-<ts>.json` and return its path in `library.job`.

**Import** `rekordbox_import {path, on_conflict: "merge" | "prefer_xml" | "keep_library" (default merge), path_map?: [{from, to}], offset_ms?: number (default 0), grids: "import" | "keep_analysis" (default import), into_folder?: uid}`. **Export** `rekordbox_export {path, scope: "all" | {nodes: uid[]} | {tracks: uid[]} | {set: uid}, tags_to_comment?: bool (default false)}`.

### TRACK attributes

| XML | Library | Import | Export |
| --- | --- | --- | --- |
| `TrackID` | – | Key for `PLAYLISTS` entries with `KeyType="0"` | Sequential 1… in export order |
| `Location` | primary location file path | See [Location](#location); matches an existing location first | The primary location's local file, else another location's (an `app.mint.studio.file` location or a known `file.path`, `ok` first); tracks with no local file on any location are left out (`lost: remote_tracks`) |
| `Name`, `Artist`, `Album`, `Genre`, `Year`, `Label` | `meta` | Created track: applied as overrides where they differ from the file's tags. Matched: per `on_conflict` (merge fills empty fields). `Artist="Unknown Artist"` reads as no artist | Effective values; `Year` omitted if null; an empty artist is written `Unknown Artist`, as the club export names its files |
| `Composer`, `Remixer`, `Grouping`, `Mix`, `TrackNumber`, `DiscNumber` | `meta.extra` | Stored | Written back |
| `Comments` | `user.comment` | merge: only if empty | `user.comment`, else `source_comment`; with `tags_to_comment` appends ` /* Tag1 / Tag2 */` |
| `Rating` | `user.rating` | `round(v / 51)` clamped 0–5; values other than 0, 51, 102, 153, 204, 255 warn `rating_nonstandard` | `rating × 51` |
| `Colour` | `user.colour` | `0xRRGGBB`: exact palette match, else nearest by RGB distance with `colour_nonstandard`; empty → null | The palette RGB, e.g. `0x25FDE9` |
| `Tonality` | key override | Musical (`A`–`G`, `#`/`b`/`♯`/`♭`, minor as `m`/`min`/`minor`), Camelot (`1A`–`12B`), Open Key (`1m`–`12d`, `1d` = C = 8B); empty ignored; else `key_unparsable` | Musical, sharps/flats fixed: C Db D Eb E F F# G Ab A Bb B, minor with `m` (C#m, G#m, Ebm, Bbm …) |
| `AverageBpm` | `bpm_hint` | Stored as hint only (`0.00` ignored) | `meta.bpm`, 2 decimals; omitted if null |
| `DateAdded` | `added_at` | Created tracks: `yyyy-mm-dd` at local midnight | Local date of `added_at` |
| `PlayCount` | `imported_play_count` | Replaces the previous imported value (re-import never double counts) | `play_count` |
| `TotalTime`, `Size`, `Kind`, `BitRate`, `SampleRate` | – | Ignored (recomputed from the file) | `TotalTime` = round(`duration_ms`/1000); `Size` from the file; `Kind` from the extension (`MP3 File`, `M4A File`, `WAV File`, `AIFF File`, `FLAC File`); `BitRate`, `SampleRate` when known |

### TEMPO

Each `TEMPO {Inizio (s), Bpm, Metro "n/d", Battito}` is one grid marker `{position_ms: Inizio·1000 + offset_ms, bpm, beat_in_bar: Battito}`; `beats_per_bar` is the first `Metro` numerator (later different numerators: `lost: non_4_4_meter`); a numerator outside 2–12 (e.g. `1/4`) stores 4 and warns `meter_unsupported`, and a `Battito` above `beats_per_bar` is taken as `(Battito − 1) mod beats_per_bar + 1`. Markers out of order are sorted (`tempo_unordered`). Stored as a grid override with `origin: "rekordbox"` unless the track's grid is locked (`grid_locked`, skipped), or `grids: "keep_analysis"`, or (merge/keep_library) the track already has a user override. Export: a markers-form override's markers, else markers derived from the beats (a beats-form override's, else the analysis beats: a new marker where a beat deviates more than 2 ms from the running constant tempo), `Metro` `<beats_per_bar>/4`, 3 decimals for `Inizio`, 2 for `Bpm`. No grid: no `TEMPO`. Lock state is not exchanged (`lost: grid_lock`).

### POSITION_MARK

| XML | Library |
| --- | --- |
| `Type="0"` cue, `Type="4"` loop (`Start`, `End` in s) | cue at `Start·1000 + offset_ms`; loop `length_ms = (End − Start)·1000` |
| `Type="0"` with `Num="0"`…`"7"` | hot cue `index` 1–8 |
| `Type="4"` with `Num="0"`…`"7"` (hot loop) | saved loop `index` Num+1 |
| `Num="-1"` | memory cue |
| `Red`, `Green`, `Blue` | `colour` `#rrggbb`; absent → null |
| `Name` | `name` (cut to 64 chars) |
| `Type="3"` (load) | the `cue` point at `Start·1000 + offset_ms`. Only the first load mark is taken; more are dropped (`lost: load_marks`). An existing `cue` is replaced per `on_conflict` like a hot cue (`merge`/`keep_library` keep it: `cue_point_conflict`) |
| `Type="1"`, `"2"` (fade in/out) | dropped: `lost: fade_marks` |

- **De-duplication on import**: rekordbox writes memory cues that repeat a hot cue, and export writes a memory cue beside the load mark. Marks are taken load mark and hot cues first, then memory cues in file order; a memory mark with the same `Type`, `Start` within 1 ms and the same `End` (both absent or within 1 ms) as a mark already taken, or as an existing library cue of that track, is dropped and counted in `memory_cues_deduplicated`. A memory cue (`Type="0"`, no `End`) with `Start` within 1 ms of the load mark (or of the library's `cue` point) is its companion and is dropped the same way, so export then import round-trips.
- **Saved loops without a grid**: a hot loop's `length_beats` is measured on the track's grid override. With none, or when it is outside 0.0625–64 beats, the loop cannot be a saved loop (those always carry `length_beats`) and is stored as a memory loop at the same place (`length_beats` from the override if it lies in 0.0625–512, else null), counted in `loops`, unless a memory loop with that start and end already exists.
- **Conflicts**: an imported hot cue or saved loop whose index is taken by a different existing cue: `merge`/`keep_library` keep the library's (`hot_cue_index_conflict`), `prefer_xml` replaces. A cue beyond the file's duration is dropped (`cue_out_of_range`).
- **Export**: hot cues 1–8 → `Type="0"` `Num` 0–7; saved loop i → `Type="4"` `Num` i−1 when no hot cue 1–8 holds that slot, else a memory loop; hot cues 9–16 → memory cues (`hot_cue_demoted`, `lost: hot_cues_over_8`); loops carry `End`; memory cues `Num="-1"`; the `cue` point → `Type="3"` load mark (`Num="-1"`, `Name` as stored) plus a `Type="0"` `Num="-1"` memory cue at the same `Start` unless a memory cue lies within 1 ms (CDJs load to the first memory cue); `Start`/`End` 3 decimals; RGB written when `colour` is set. `active_loop` is not exchanged (`lost: active_loop`).
- **Offsets**: positions are exchanged verbatim from the start of the decoded audio. Decoders that disagree on MP3 encoder delay shift cues by a few tens of ms; `offset_ms` on import corrects a whole file. No per-file guess is made.

### PLAYLISTS

- `NODE Type="0"` is a folder, `Type="1"` a playlist with `TRACK Key` children: `KeyType="0"` keys are `TrackID`s, `KeyType="1"` keys are `Location` URLs. The `ROOT` node is not imported.
- Import places the tree under a new top-level folder `rekordbox <YYYY-MM-DD HH:MM>` (or under `into_folder`, merging by name path: a playlist with the same name path is replaced in order). Sibling name clashes get ` (2)`, ` (3)` (`duplicate_name_renamed`). Entries naming no imported track are dropped (`playlist_entry_unknown`, `lost: unresolved_playlist_entries`); duplicate entries keep the first.
- Export: folders → `Type="0"`, crates and smart crates → `Type="1"` `KeyType="0"` in their order (smart crates evaluated at export time: `lost: smart_crate_rules`), `Count`/`Entries` filled. `scope: {nodes}` exports those nodes with their ancestors as folders, and `COLLECTION` holds only their tracks; `scope: {tracks}` (1–10 000) exports those tracks with no playlists; `scope: {set}` exports a saved set as one playlist named after it, its songs in set order (a song played twice is listed twice), each song's track found by its source location, else its content hash, and refuses with `not_found` when a song's track is not in the library; `scope: "all"` exports everything.

### Location

- **Export**: `file://localhost/` + the absolute path with `/` separators, percent-encoded as UTF-8 bytes except unreserved (`A–Z a–z 0–9 - . _ ~`), `/`, and the `:` after a Windows drive letter. Windows `C:\Music\A & B.mp3` → `file://localhost/C:/Music/A%20%26%20B.mp3`; UNC `\\nas\music\a.mp3` → `file://nas/music/a.mp3`; macOS/Linux `/Users/dj/Café.mp3` → `file://localhost/Users/dj/Caf%C3%A9.mp3` (bytes as the filesystem stores them, no normalisation).
- **Import**: accepts `file://localhost/…`, `file:///…`, and `file://<host>/…` (UNC, Windows only). Percent-decoded as UTF-8 (invalid UTF-8: `location_unparsable`, track skipped); `+` is a literal plus; raw non-ASCII is accepted. `/C:/…` becomes `C:\…` on Windows. `path_map` prefixes are applied after decoding (first match wins; separators normalised), so a Windows XML can be imported on macOS. Matching against existing locations is case-insensitive on Windows and macOS, exact on Linux; on macOS a missing path is retried in NFC and NFD.
- Two `TRACK`s with the same decoded path are one track: the first wins, the later one's cues are merged as on re-import and its `TrackID` maps to the same track (`duplicate_location`).
- A path not found on disk still creates the track with an `app.mint.studio.file` location `missing` (`file_missing`), so cues and playlists survive and a later scan or relocate can re-link it. A path found on disk is offered to the sources through `Host::locate` (plugin-api `track.locate`, see [The app shell's side](#the-app-shells-side-host)) and otherwise kept as `app.mint.studio.file`.

### What is lost

- **Import** (XML → library): fade marks, load marks after the first, multiple meters, `TotalTime`/`Kind`/`BitRate`/`SampleRate`/`Size` (recomputed), `AverageBpm` as truth (hint only), anything rekordbox does not put in XML (My Tag, hot cue banks, phrase analysis, artwork).
- **Export** (library → XML): tags (unless `tags_to_comment`), smart crate rules, edit lists, clips, pad grid presets, sets, history, `active_loop`, hot cues 9–16 as hot cues, cue beat positions, grid lock, energy, loudness, sections, stems, tracks without a local file on any location (`remote_tracks`).

## Export for club

`club_export {target, scope: "all" | {nodes: uid[]} | {tracks: uid[]} | {set: uid}, profile: "cdj-safe" | "any" (default cdj-safe), render_edits: bool (default false), skip_unsupported: bool (default false)}` writes:

```
<target>/MintStudio/Music/<Artist>/<Artist> - <Title>.<ext>
<target>/MintStudio/Edits/<Artist> - <Title> (<edit name>).wav
<target>/MintStudio/rekordbox.xml
<target>/MintStudio/export-report.json      (library-export-report)
```

- The user imports `rekordbox.xml` into rekordbox and exports the stick from there (ADR 0007: no direct CDJ database). XML `Location`s point at the copied files as mounted now.
- **Checks before copying** (refused with nothing written): `target` exists and is a writable directory (`target_invalid`); free space ≥ the bytes to copy + 1 % (`no_space`). A FAT32 target adds `filesystem_fat32` and skips files over 4 GiB − 1 (`file_too_large_fat32`).
- **Copy**: a file already at the target path with the same size and mtime is `up_to_date`. Names are sanitised for FAT32/exFAT/NTFS (`<>:"/\|?*` and control characters → `_`, trailing dots and spaces trimmed, `name_sanitized`); each name ≤ 255 UTF-16 units and the whole relative path ≤ 240 (`path_truncated`). Name clashes add ` (2)`. Remote tracks are resolved through the plugin host's resolve cache; a source without `resolve` is skipped `not_resolvable`, an offline one `source_unavailable`; a local file not found `source_missing`. Audio is copied byte for byte, never transcoded.
- **cdj-safe profile**: MP3, AAC/M4A, WAV and AIFF at 44.1 or 48 kHz pass; FLAC and ALAC warn `format_limited_cdj` (only newer players read them); OGG, Opus, WMA, APE, WavPack, DSD warn `format_unsupported_cdj` (skipped with that reason when `skip_unsupported`); other sample rates warn `sample_rate_unsupported_cdj`. `any` checks nothing.
- **Rendered edits** (`render_edits`): each edit list of an exported track is rendered by the engine's offline export ([engine](engine-protocol.md), Edit list: `deck.load` with `edit` on a neutral export engine) to 16-bit WAV and added as an extra `TRACK` (title `<Title> (<edit name>)`). When the track has a finished stem split (`has_stems`, cache entry `ready`) the render is the sum of its four stems at the **stems' sample rate** (the cache entry's `meta.json` `sample_rate`); otherwise it is the track's full mix (a mix-only load of the copied file) at its **decoded sample rate**. Nobody resamples, and the `cdj-safe` sample-rate check applies to the written WAV. A stem sum, not the original file, is accepted (it is what the deck played in the booth). Each item records `rendered_from {model_id?, sample_rate}`: `model_id` when it was rendered from stems, absent for the full mix. Club export never starts a split, and the original track is always copied. Cues are mapped through the regions (a cue inside a repeated region appears once, at its first occurrence); cues in cut regions are dropped (`cue_dropped_by_edit`); the grid is regenerated from the regions. A failed render skips that item (`render_failed`) and the export continues.
- The XML is the rekordbox export of the exported scope with `Location`s rewritten; tags warn `tags_not_exported` once. An existing `rekordbox.xml` is replaced (`existing_xml_replaced`). A track with no saved cues or no grid warns `no_cues` / `no_grid` (the player will analyse it). Cancelling stops after the current file, writes the XML and report for what was copied, and ends the job `cancelled`.

## Errors (`library-error-code`)

| Code | When |
| --- | --- |
| `not_found` | Unknown uid (after alias resolution), location, hash or file |
| `invalid_argument` | Input violates the schema or a rule above |
| `invalid_rule` / `invalid_query` / `invalid_cursor` | Rule tree, query combination or cursor refused |
| `duplicate_name` | Sibling crate, tag or category name clash |
| `cycle` / `not_a_folder` | Crate tree move into its own subtree / under a non-folder |
| `grid_locked` | Grid change on a locked grid |
| `busy` | Write lock not acquired in 5 s, or the same job already running |
| `read_only` | Write on a read-only handle |
| `not_open` | Reported by the host (app shell, `mint` CLI), never by the crate: a call arrived while no library is open because `Library::open` failed (its own error, e.g. `schema_too_new`, `corrupt` or `io_failed`, is reported once when opening and named in the message) or has not finished |
| `schema_too_new` | The file was written by a newer version |
| `corrupt` | Corruption found and recovery itself failed (e.g. the directory is not writable) |
| `io_failed` | File system error (clip store, backup, export) |
| `source_unavailable` / `not_resolvable` | The source is offline or disabled / has no `resolve` |
| `xml_invalid` | Not a well-formed `DJ_PLAYLISTS` document; nothing is imported |
| `no_space` / `target_invalid` | Club export pre-checks |
| `cancelled` | Job cancelled |
