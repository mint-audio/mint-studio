# Commands, CLI and MCP

Contract owner: `control`. Status: **Contract v1 (reviewed: no)**. Plan: [ADR 0007](adr/0007-studio-and-booth-hybrid.md) item 12. Schemas: [`control-command`](../schemas/control-command.schema.json) (one registry entry, plus the shared `$defs` params refer to), [`control-registry`](../schemas/control-registry.schema.json), [`control-request`](../schemas/control-request.schema.json), [`control-response`](../schemas/control-response.schema.json), [`control-error-code`](../schemas/control-error-code.schema.json), [`control-channel`](../schemas/control-channel.schema.json), [`control-port-file`](../schemas/control-port-file.schema.json), [`control-inspect`](../schemas/control-inspect.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`. The shipped registry is the valid fixture [`registry.json`](../schemas/fixtures/control-registry/valid/registry.json) and is the source for the table below. Validate with `npm run contracts`.

Every user-visible action has a stable command id. The UI's menus, palette, keymap and help sheet, the `mint` CLI and the MCP server read one registry and run commands through one executor; nothing else invents actions. Commands are thin: each calls the owner's API (engine commands, library functions, analysis and stems queues, automix functions) and passes the owner's errors through.

```
UI (menus, keys, palette) ─┐
mint CLI ──────────────────┼─▶ control-request ─▶ Executor ─▶ engine / library / analysis / stems / automix / app shell
mint mcp (stdio) ──────────┘        ▲                 │
        └── control channel (127.0.0.1, token) ───────┘  when an app is running
```

## Crates

| Path | Package | Holds |
| --- | --- | --- |
| `crates/control` | `mint-studio-control` | `Registry` (loads the embedded `registry.json`, compiles each `params` with every contract schema registered), `Executor` (validation, permissions, undo, scripts, jobs), headless backends (library, analysis, stems, automix, offline render), the channel server the app shell starts and the channel client, the MCP server |
| `apps/cli` | `mint-studio-cli`, binary `mint` | Argument parsing, output formatting, attach-or-headless choice; no logic of its own |

The app shell (ui) builds an `Executor` with live backends (engine, the app's library handle, queues, UI state) and serves the channel; the CLI and MCP build a headless `Executor` or attach.

```rust
pub struct Registry;            // Registry::shipped(), get(id), list(&Filter), validate_params(id, &params)
pub trait Backend: Send + Sync {  // one method per scope, plus what undo and scripts need
    fn engine(&self, call: &Call) -> BackendResult<Value>;
    fn library(&self, call: &Call) -> BackendResult<Value>;   // library, analysis, stems and automix calls
    fn app(&self, call: &Call) -> BackendResult<Value>;       // also the live parts of app.inspect
    fn job(&self, call: &Call, job: &JobHandle) -> BackendResult<Value>;   // blocks to the terminal state
    fn snapshot(&self, call: &Call) -> BackendResult<Value>;  // before an undoable command applies
    fn revert(&self, call: &Call, snapshot: &Value, result: &Value) -> BackendResult<()>;
    fn transaction(&self, body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool>;
    fn workspace(&self) -> Option<Workspace>;
}
pub struct Executor;            // Executor::new(Arc<dyn Backend>, Mode::Attached | Mode::Headless { refusal, long_lived }, version)
impl Executor {
    pub fn run(&self, req: Request, who: &Client) -> Response;        // control-request -> control-response
    pub fn subscribe(&self, events: &[EventKind]) -> Subscription;
    pub fn publish(&self, event: ChannelEvent);                       // the app shell forwards engine, library, workspace events
}
pub struct Client { kind: ClientKind /* Ui | Cli | Mcp */, name: String, remote: bool, allow_write: bool, allow_live: bool, paths: PathAccess }
pub fn serve_channel(exec: Arc<Executor>, data_dir: &Path, options: ServeOptions) -> Result<ChannelHandle, ChannelError>; // writes port.json, removes it on drop
pub fn attach(data_dir: &Path, hello: &Hello) -> Result<Attached, AttachError>;
pub struct McpServer<T: Target>;  // Target: a Local executor or an Attached app
```

## Registry (`control-command`, `control-registry`)

| Field | Meaning |
| --- | --- |
| `id` | `<namespace>.<name>[.<name>…]`, namespaces `deck`, `mixer`, `clock`, `grid` (pad grid), `clip`, `fx`, `library`, `crate`, `track`, `analysis`, `stems`, `set`, `export`, `view`, `app`. Lower snake case segments, ≤ 64 characters. Unique. **Never renamed, reused or given a different meaning**; a change of meaning is a new id. |
| `label` | Menu, palette and help sheet text (English, sentence case, ≤ 60). |
| `scope` | `engine`: the live engine of a running app. `library`: the collection and its jobs (library, analysis, stems, automix, offline render); runs in-process. `app`: the app shell and UI state. |
| `effect` | `read` changes nothing anywhere; `write` changes engine, library, cache, file or UI state. A `read` is never undoable, heavy or music-stopping. |
| `undoable` | The executor records an inverse before applying; `app.undo` reverts it (see [Undo](#undo)). Never for jobs. |
| `headless` | Runs with no app (`engine` scope never does). |
| `heavy` | CPU, GPU or disk-bound work (scans, analysis, splits, installs, exports, renders); refused from remote clients in Booth unless `allow_live`. |
| `stops_music` | Can silence a deck, pad or the output. In Booth the UI asks hold-to-confirm (duration and audibility as DESIGN.md, 800 ms) when its target is audible; remote clients follow [Booth rules](#booth-rules). |
| `workspaces` | `studio`, `booth` or both: where menus, palette and keymap offer it. A command missing `booth` is refused from the Booth keymap and palette with `refused_workspace`; remote clients may still run it subject to Booth rules. |
| `params` | JSON Schema 2020-12 fragment, always `type: object`, `additionalProperties: false`; `$ref`s point at other contracts by `$id` (engine `$defs` for deck, stem, row, quantize…, library `$defs` for uids, colours, queries). The executor validates every request against it (`invalid_params`, with `param` the JSON pointer; a value that fits no `oneOf` branch is told the accepted forms, e.g. `{frame: integer}, {beat: number}, {ms: number}`). |
| `result` | Optional schema of the result; absent means the called owner function's documented output. |
| `momentary` | Params carry `action` (`press` / `release`); a key sends `press` on key down and `release` on key up; key repeat never re-sends. |
| `job` | Starts a job; see [Jobs](#jobs). |
| `paths` | Params naming files or folders and whether they are read or written; checked against the client's grants. `param` is a top-level param or a path into one: `name/field` steps into an object, `name/*` into every array item (`path_map/*/to`). |
| `calls` | `domain:name` of the owner functions it runs, for implementers and `dry_run`. Informative; behaviour is the owner's contract. |
| `shortcuts` | Default keys: `code` (`KeyboardEvent.code`, physical, so every layout uses the same hands), `key` (US label; the UI shows Cmd for `primary` on macOS), `mods` (`primary` = Ctrl on Windows/Linux and Cmd on macOS, `shift`, `alt`), `params` bound to the key. A bound value `{"$from": "selection.tracks" \| "selection.crate" \| "focus.deck"}` is filled by the UI when the key fires; with no selection the key does nothing. `code`+`mods` pairs are unique across the registry's `shortcuts`. `Escape` is never bound. No key fires while a text field has focus (DESIGN.md). |
| `since` | Registry `revision` that added it. |

- The registry is data, embedded in `crates/control` from the fixture file. `revision` increases when commands are added, params gain optional fields or `pad_keymaps` changes; params never lose or tighten fields within schema_version 1. The one exception, in revision 3: `set.preview` `lead_bars` and `tail_bars` start at 1, because automix's preview always refused 0 (docs/automix.md, Preview), so no valid request changed meaning. Also in revision 3, `track.edit.put` `edit` takes a library-edit-list whose `uid`, `position`, `created_at` and `updated_at` are optional: the executor fills in a new ULID (a new edit list), 0 and the current time before anything runs (dry run, backends, undo and redo all see the filled params), and the library assigns position and timestamps itself. Revision 4 adds `library.source.grant` and `library.source.revoke`, the `output` part of `app.inspect` and `allow_fallback` on `app.output.configure`, and gives `app.output.configure` `master` and `cue` the engine's route shape `{device_id, channel_pair?}` (engine `output.configure`): the string form it had never reached a device, because the engine refuses it, so no valid request changed meaning. Revision 5 gives `view.waveform.zoom` the optional `step` (with `beats` now one of `beats | step`, so every request that was valid still is) and adds default keys: decks 3 and 4, `view.browse.up` and `view.browse.down`, and `step` on the zoom keys in place of fixed beats.
- **Pad keys** (`pad_keymaps`, revision 3): the pad grid's keyboard maps, so the panel defines no keys itself. Each entry is `{code, key, mods?, row, column}` (`code`, `key` and `mods` as in `shortcuts`) and runs `clip.launch` on that pad: `press` on key down, `release` on key up, never on key repeat, with the grid's quantize. They are live only while the pad grid panel has focus and its key map setting is `4x4` or `8x8` (off by default); there they take precedence over `shortcuts`, which is why they may share codes with them. `8x8`: the four letter rows of a US keyboard (`1`–`8`, `Q`–`I`, `A`–`K`, `Z`–`,`) are rows 1–4, and with Shift rows 5–8; column = position in the row. `4x4`: the left four keys of those rows (`1`–`4`, `Q`–`R`, `A`–`F`, `Z`–`V`), with `row` and `column` 1–4 inside the 4×4 block that holds the focused pad (block rows 1–4 or 5–8, columns 1–4 or 5–8), so on the top-left block every key plays the same pad as in `8x8`. Within a map `code`+`mods` pairs and pads are unique; every pad of the map has a key.
- User keymap overrides live in UI settings as `{code, mods, command, params}` and replace defaults by `code`+`mods`; controller mappings bind command ids too (hardware, mapping 1.1).
- The shipped registry compiles each command's `params` when that command is first validated, so a CLI run pays only for the commands it runs; `Registry::load` (used on any other registry text, and by the tests on the shipped one) compiles and checks everything up front.
- `crates/control` tests check: ids unique, key pairs unique, pad keymaps complete and unique, every `params` compiles with every contract schema, every `$ref` resolves, and this document's table equals `registry.json`.

### Requests and responses (`control-request`, `control-response`)

- **Request** `{v?: 1, id?, command, params?, dry_run?, detach?}`. `params` absent is `{}`. Unknown `command` is `unknown_command`; params failing the schema `invalid_params`.
- **Response** `{id?, ok: true, command, result, undo?, job?, ran}` or `{id?, ok: false, command?, error {code, message, domain?, domain_code?, param?, line?}}`. An owner's error is `code: failed` with `domain` (`engine`, `library`, `analysis`, `stems`, `automix`, `app`) and `domain_code` (its own code, e.g. `deck_empty`, `grid_locked`, `model_missing`); every other code is the control layer's own and has no `domain_code`.
- **Engine commands**: the executor sends them as client `ui` (automix-driven commands, `set.play` and `set.preview`, as client `automix`). Registry commands take no `at`; scheduling belongs to automix: `set.play` and `set.preview` send the compiled commands with tag `control.set`, and `set.stop` withdraws them with `schedule.cancel {match: {tag: "control.set"}}`. The response comes after the engine's `ack` (result `{applied_frame, late?}`) or its `error` (→ `failed`, `domain: engine`), timeout 2 s (`timeout`); `deck.load` and `export.start` answer at `deck.loaded` / `export.done`.
- **`dry_run`**: validation, permission, Booth and path checks only; result `{dry_run: true, calls, params}`: the registry entry's `calls` (the owner functions the command runs) and the validated params. For `app.script` every line also passes the script's own checks (`script_invalid` with `line` otherwise) and `lines` lists each line's `{command, calls, params}`. Nothing runs, no undo entry.
- **Order**: requests of one client run in the order received; a job command answers when its job ends unless `detach`.

### Jobs

`job` commands (`library.scan`, `library.import_rekordbox`, `library.export_rekordbox`, `analysis.run`, `stems.setup.install`, `stems.setup.import`, `stems.benchmark`, `stems.split`, `export.club`, `export.track`, `export.set`) get a control job id `<namespace>-<ULID>` (the `jobId` pattern) mapped to the owner's job, batch or export id.

- Waiting (the default): the response comes at the job's terminal event; `result` is the owner's report, `job` the id. A failed job is `failed` with the owner's code; cancelled is `cancelled`. Results, the same attached and headless:
  - library jobs (`library.scan`, `library.import_rekordbox`, `library.export_rekordbox`, `export.club`): `{job, report, counts, done, total}`, `job` the library's job id, `report` its report path; `counts` the `library.job` event's counts, else those of the report file (`counts` of a rekordbox report, `totals` of an export report), else null (`library_job_counts`). `library.scan` without `plugin_id` scans every index source in turn and answers `{scans: [...]}`, one such result per source with its `plugin_id` added.
  - `analysis.run`: `{total, done, cached, failed, failures: [{track, code, message}]}`: tracks asked for, analysed (`cached` of them read from the cache), failed, and why each failed.
  - `stems.setup.install`: `{model_id, installed: [{asset, event}], first_run}`: each asset of the plan installed in order with its terminal provision event, then the model's first-run benchmark (the `stems.benchmark` result). A step that needs consent stops it with `failed`/`stems`/`license_unverified`; a blocked step with its `blocked_code`, the message being its `blocked_reason` (docs/stems.md).
  - `stems.setup.import`: `{asset, event}`, the terminal provision event; `stems.benchmark`: the first-run result.
  - `stems.split`: `{model_id, total, split, cached, failed, failures: [{track, code, message}], analysis}`, `analysis` the `analysis.run` result of the decoded tracks with `analyze`, else null.
  - `export.track` and `export.set`: `{path, frames, sample_rate, bit_depth, seconds}`; `export.track` adds `stems`, false when it rendered the full mix (see Offline render under [The `mint` CLI](#the-mint-cli)).
- `detach: true` (attached only; headless answers `invalid_params`, except in `mint mcp`, whose process outlives the request): answers `{job}` at once; progress through `app.jobs`, `app.inspect {parts: [jobs]}` or the channel's `jobs` events.
- `app.job.cancel {job}` cancels through the owner (`library::job_cancel`, analysis `Queue::cancel`, stems `Queue::cancel`, engine `export.cancel`); unknown is `unknown_job`. The CLI's Ctrl-C on a waiting job sends it.
- Finished jobs stay in `app.jobs` for 10 minutes.

### Undo

- One stack per app session (UI and remote clients share it), depth 100; a new undoable command clears redo. `app.undo` / `app.redo` are attached-only (`not_headless` from the CLI without an app); a headless CLI applies undoable commands without recording them.
- The inverse is recorded before applying: library put/update commands store the previous value (fields, crate membership and order, cue list, grid, edit list, set) and restore it with the same function; creates are inverted by delete of the created uid; engine grid edits by the opposite edit (`shift −ms`, `scale 1/factor`, previous `set_bpm`, previous downbeat); hot cue and saved loop edits by the previous slot value. Commands whose inverse would need data the owner cannot restore (deletes of crates, tracks, clips, tags, history; `deck.beatgrid.reset`) are not undoable and are refused in scripts.
- An undo whose inverse fails (the uid was removed meanwhile) answers `failed` and drops the entry. Nothing is persisted across restarts.
- `app.script` is one undo entry for all its undoable lines.

### Booth rules

The UI in Booth offers only `booth` commands. For **remote clients** (CLI and MCP over the channel) while the app's workspace is Booth, unless their `hello` had `allow_live: true` (`--allow-live`):

| Refused (`refused_live`) | Allowed |
| --- | --- |
| Any `write` with scope `engine` or `app` (decks, mixer, clock, pad grid, effects, set playback, recording, workspace and view changes, undo/redo) | Every `read` (`app.inspect`, search, suggestions, crate and track reads) |
| Any `heavy` command, headless or not (scans, analysis, splits, installs, exports, renders), because it costs audio headroom | Light library writes: ratings, colours, comments, tags, crate edits, cue and grid puts, `track.add` |
| `app.script` with a line refused here (each line is judged by this table) | `app.script` whose every line is allowed; `app.job.cancel` (cancelling costs no headroom) |

A headless CLI started with `--headless` while an app runs still reads `workspace` from the channel's `welcome`, and refuses `heavy` commands in Booth the same way; an app that answers but refuses that `hello` (`too_many_clients`, `auth_failed`…) counts as Booth. `--allow-live` lifts all of the above; the app shows a persistent "Remote control" indicator while an `allow_live` client is connected. Switching workspace never interrupts audio and never cancels running jobs.

## Registry (initial, revision 5)

Flags: `r` read / `w` write, `u` undoable, `h` headless, `H` heavy, `j` job, `s` stops music, `S` Studio only (otherwise Studio and Booth). Params with `?` are optional; "one of a \| b" means exactly one. Keys show the default binding and its bound params in `registry.json` (deck 1 on the left hand, deck 2 on the right, as today's keymap; decks 3 and 4 are the same keys with Shift: Shift and a deck-1 key acts on deck 3, Shift and a deck-2 key on deck 4. The one exception is deck 4's loop, which has no default key because Shift `/` is `view.help` (`?`). The keys of decks 3 and 4 do nothing while the profile's deck layout is 2 (`view.decks`), so they never start a deck that is not on screen). `deck.bend` sends one tick (`delta` ±1, 1 ms of track time) every 20 ms from keydown to keyup, ignoring key repeat, as the on-screen bend button does, so holding the key bends until released: `D`/`F` slower/faster for deck 1, `H`/`J` for deck 2. `clock.nudge` moves the internal clock ±0.05 beat per press and repeat with `[`/`]`. `deck.cue.set` without `position` sets the cue point at the playhead (engine `deck.cue {action: set}`); with `position` it stores it there without moving the playhead (engine `deck.cue.set`), which is also how undo restores it. `deck.seek` `timeline: true` names an absolute `to` on the deck's edit-list timeline (engine 1.2). `library.history` `before` is a history session uid (the library pages past that session's `started_at`). `library.source.grant {plugin_id, path}` gives a source plugin that declares `user-selected` folders an existing folder named by absolute path, as the app's folder picker does (docs/plugin-api.md, Granted folders): the host saves it and tells the running plugin; `library.source.revoke` withdraws one (one that was never granted changes nothing). Both answer `{plugin_id, folders, enabled}`, the folders granted afterwards and whether the plugin is on: a plugin that is off keeps the grant but reads nothing until it is turned on (the CLI says so). The host's refusal (a relative path, not a folder, no such permission) is `failed`/`app`/`permission_denied`, an unknown plugin `failed`/`app`/`not_found`. They need the app, where plugins run; scanning the folder is then `library.scan`.

| `id` | Label | Params | Scope | Flags | Keys |
| --- | --- | --- | --- | --- | --- |
| `deck.load` | Load track | deck, track, edit? | engine | ws |  |
| `deck.load_selected` | Load the selected track | deck? | engine | ws | Enter · Shift ← · Shift → |
| `deck.eject` | Eject | deck | engine | ws |  |
| `deck.play` | Play | deck | engine | w |  |
| `deck.pause` | Pause | deck | engine | ws |  |
| `deck.play_pause` | Play / pause | deck | engine | ws | X · , · Shift X · Shift , |
| `deck.cue` | Cue (hold to preview) | deck, action | engine | ws | Z · M · Shift Z · Shift M |
| `deck.cue.set` | Set cue point here | deck, position? | engine | wu |  |
| `deck.seek` | Seek | deck, to, quantize?, timeline? | engine | w |  |
| `deck.beat_jump` | Beat jump | deck, beats | engine | w | A · S · K · L · Shift A · Shift S · Shift K · Shift L |
| `deck.tempo` | Set tempo | deck, bpm?, ratio?, ramp? (one of bpm \| ratio) | engine | w |  |
| `deck.tempo.reset` | Reset tempo | deck | engine | w |  |
| `deck.pitch` | Key shift | deck, semitones | engine | w |  |
| `deck.keylock` | Key lock | deck, on | engine | w |  |
| `deck.sync` | Sync | deck, mode, to? | engine | w |  |
| `deck.sync.toggle` | Sync on / off | deck | engine | w | C · . · Shift C · Shift . |
| `deck.quantize` | Quantize | deck, on | engine | w |  |
| `deck.slip` | Slip | deck, on | engine | w |  |
| `deck.reverse` | Reverse | deck, on | engine | w |  |
| `deck.censor` | Censor | deck, on | engine | w |  |
| `deck.trim` | Trim | deck, gain_db | engine | w |  |
| `deck.trim.auto` | Auto-gain from loudness | deck | engine | w |  |
| `deck.bend` | Pitch bend (nudge) | deck, delta | engine | w | D · F · H · J · Shift D · Shift F · Shift H · Shift J |
| `deck.loop.set` | Set loop | deck, beats, start? | engine | w |  |
| `deck.loop.toggle` | Loop on / off | deck, beats? | engine | w | V · / · Shift V |
| `deck.loop.halve` | Halve loop | deck | engine | w |  |
| `deck.loop.double` | Double loop | deck | engine | w |  |
| `deck.loop.move` | Move loop | deck, beats | engine | w |  |
| `deck.loop.roll` | Loop roll (hold) | deck, beats, action | engine | w |  |
| `deck.loop.clear` | Exit loop | deck | engine | w |  |
| `deck.loop.save` | Save loop | deck, index | engine | wu |  |
| `deck.loop.recall` | Recall saved loop | deck, index | engine | w |  |
| `deck.hotcue` | Hot cue (sets it when empty) | deck, index, action | engine | w | 1 · 2 · 3 · 4 · 7 · 8 · 9 · 0 · Shift 1 · Shift 2 · Shift 3 · Shift 4 · Shift 7 · Shift 8 · Shift 9 · Shift 0 |
| `deck.hotcue.set` | Set hot cue | deck, index, position? | engine | wu |  |
| `deck.hotcue.clear` | Clear hot cue | deck, index | engine | wu |  |
| `deck.stem.gain` | Stem level | deck, stem, gain | engine | w |  |
| `deck.stem.kill` | Stem mute | deck, stem, on | engine | w |  |
| `deck.stem.solo` | Stem solo | deck, stem, on | engine | w |  |
| `deck.eq` | EQ | deck, band, gain | engine | w |  |
| `deck.eq.kill` | EQ kill | deck, band, on | engine | w |  |
| `deck.filter` | Filter | deck, value | engine | w |  |
| `deck.beatgrid.shift` | Shift beat grid | deck, ms | engine | wuS |  |
| `deck.beatgrid.set_bpm` | Set grid tempo | deck, bpm | engine | wuS |  |
| `deck.beatgrid.set_downbeat` | Set downbeat here | deck, position? | engine | wuS |  |
| `deck.beatgrid.tap` | Tap beat grid | deck | engine | wS |  |
| `deck.beatgrid.scale` | Halve / double grid | deck, factor | engine | wuS |  |
| `deck.beatgrid.reset` | Reset beat grid | deck | engine | wS |  |
| `deck.beatgrid.save` | Save beat grid to track | deck | engine | wuS |  |
| `deck.edit.apply` | Play edit | deck, edit | engine | w |  |
| `mixer.crossfader` | Crossfader | value | engine | w |  |
| `mixer.crossfader.nudge` | Move crossfader | by | engine | w | Q · E |
| `mixer.crossfader.center` | Crossfader to center | – | engine | w | W |
| `mixer.crossfader.curve` | Crossfader curve | curve | engine | w |  |
| `mixer.deck.gain` | Channel gain | deck, gain | engine | w |  |
| `mixer.deck.fader` | Channel fader | deck, value | engine | w |  |
| `mixer.deck.xfade` | Crossfader side | deck, side | engine | w |  |
| `mixer.deck.cue` | Headphone cue | deck, on | engine | w |  |
| `mixer.cue.mix` | Cue / master mix | value | engine | w |  |
| `mixer.cue.gain` | Headphone level | gain | engine | w |  |
| `mixer.master.gain` | Master level | gain | engine | w |  |
| `clock.tempo` | Set master tempo | bpm?, beats_per_bar?, ramp? (one of bpm \| beats_per_bar) | engine | w |  |
| `clock.tap` | Tap tempo | – | engine | w | Shift T |
| `clock.nudge` | Nudge clock | beats | engine | w | [ · ] |
| `clock.source` | Clock source | source, deck? | engine | w |  |
| `clock.master` | Make master deck | deck | engine | w |  |
| `grid.quantize` | Launch quantize | value | engine | w |  |
| `grid.stop_all` | Stop all clips | quantize? | engine | ws | Shift Backspace |
| `grid.column.launch` | Launch column | column, quantize? | engine | w |  |
| `grid.row.stop` | Stop row | row, quantize? | engine | ws |  |
| `grid.row.gain` | Row level | row, gain | engine | w |  |
| `grid.row.mute` | Row mute | row, on | engine | w |  |
| `grid.row.filter` | Row filter | row, value | engine | w |  |
| `grid.row.cue` | Row headphone cue | row, on | engine | w |  |
| `grid.preset.load` | Load pad preset | preset | engine | w |  |
| `grid.preset.save` | Save pads as preset | name, preset? | app | wu |  |
| `grid.clear` | Unload all pads | – | engine | ws |  |
| `clip.load` | Load clip to pad | row, column, clip, mode?, quantize? | engine | w |  |
| `clip.unload` | Clear pad | row, column | engine | w |  |
| `clip.launch` | Launch pad | row, column, action, quantize? | engine | w |  |
| `clip.mode` | Pad launch mode | row, column, mode | engine | w |  |
| `clip.capture` | Capture to pad | deck, bars, stems?, row, column, launch?, name? | engine | w |  |
| `clip.list` | List clips | – | library | rh |  |
| `clip.import` | Import clip | path, name?, bpm?, beats? | library | whS |  |
| `clip.update` | Edit clip | uid, name?, colour?, gain_db?, bpm?, beats? | library | wuh |  |
| `clip.delete` | Delete clip | uid | library | whS |  |
| `fx.catalog` | Effect catalog | – | engine | r |  |
| `fx.deck.unit` | Choose deck effect | deck, slot, unit, stems? | engine | w |  |
| `fx.deck.on` | Deck effect on / off | deck, slot, on | engine | w |  |
| `fx.deck.mix` | Deck effect amount | deck, slot, mix | engine | w |  |
| `fx.deck.param` | Deck effect parameter | deck, slot, param, value | engine | w |  |
| `fx.deck.release` | Echo out | deck, slot | engine | w |  |
| `fx.master.unit` | Choose master effect | slot, unit | engine | w |  |
| `fx.master.on` | Master effect on / off | slot, on | engine | w |  |
| `fx.master.mix` | Master effect amount | slot, mix | engine | w |  |
| `fx.master.param` | Master effect parameter | slot, param, value | engine | w |  |
| `library.search` | Search the library | query | library | rh |  |
| `library.suggest` | Suggest next tracks | track?, deck?, crate?, limit?, direction?, bold?, max_shift_semitones?, require_stems? | library | rh |  |
| `library.scan` | Scan a source | plugin_id?, full? | library | whHjS |  |
| `library.source.grant` | Give a source a folder | plugin_id, path | app | wS |  |
| `library.source.revoke` | Take a folder from a source | plugin_id, path | app | wS |  |
| `library.import_rekordbox` | Import rekordbox XML | path, on_conflict?, path_map?, offset_ms?, grids?, into_folder? | library | whHjS |  |
| `library.export_rekordbox` | Export rekordbox XML | path, scope, tags_to_comment? | library | whjS |  |
| `library.tags` | Tag catalog | – | library | rh |  |
| `library.tag.category.create` | New tag category | name, position? | library | wuhS |  |
| `library.tag.create` | New tag | category, name, position? | library | wuhS |  |
| `library.tag.update` | Rename or move tag | uid, name?, category?, position? | library | wuhS |  |
| `library.tag.delete` | Delete tag or category | uid | library | whS |  |
| `library.history` | History sessions | limit, before? | library | rh |  |
| `library.history.show` | Show history session | uid | library | rh |  |
| `library.history.end` | End history session | – | library | wh |  |
| `library.history.rename` | Rename history session | uid, name | library | wuh |  |
| `library.history.delete` | Delete history session | uid | library | whS |  |
| `crate.list` | Crate tree | – | library | rh |  |
| `crate.show` | Crate contents | crate, limit, cursor? | library | rh |  |
| `crate.create` | New crate or folder | name, kind, parent?, position? | library | wuhS | Ctrl N |
| `crate.create_smart` | New smart crate | name, parent?, smart | library | wuh |  |
| `crate.build` | Build crate | name, parent?, tracks?, query?, chain? (one of tracks \| query \| chain) | library | wuh |  |
| `crate.rename` | Rename crate | uid, name | library | wuh |  |
| `crate.move` | Move crate | uid, parent, position? | library | wuh |  |
| `crate.rules` | Edit smart crate rules | uid, smart | library | wuhS |  |
| `crate.delete` | Delete crate or folder | uid | library | whS |  |
| `crate.add` | Add to crate | crate, tracks, position? | library | wuh |  |
| `crate.remove` | Remove from crate | crate, tracks | library | wuh |  |
| `crate.reorder` | Reorder crate | crate, tracks | library | wuh |  |
| `track.show` | Track details | uids | library | rh |  |
| `track.lookup` | Find track by file | path | library | rh |  |
| `track.add` | Add file | path | library | wh |  |
| `track.rate` | Rate | uids, rating | library | wuh | Ctrl 0 · Ctrl 1 · Ctrl 2 · Ctrl 3 · Ctrl 4 · Ctrl 5 |
| `track.colour` | Colour | uids, colour | library | wuh |  |
| `track.comment` | Comment | uid, comment | library | wuh |  |
| `track.tag` | Tag | uids, add?, remove? | library | wuh |  |
| `track.override` | Edit metadata | uid, overrides | library | wuhS |  |
| `track.relocate` | Relocate file | uid, path | library | whS |  |
| `track.remove` | Remove from library | uids | library | whS |  |
| `track.cues` | Saved cues and loops | track | library | rh |  |
| `track.cues.put` | Replace saved cues | cues | library | wuhS |  |
| `track.grid` | Beat grid | track | library | rh |  |
| `track.grid.put` | Replace beat grid | grid | library | wuhS |  |
| `track.grid.lock` | Lock beat grid | track, locked | library | wuhS |  |
| `track.grid.clear` | Back to analysed grid | track | library | wuhS |  |
| `track.edits` | Edit lists | track | library | rh |  |
| `track.edit.put` | Save edit list | edit | library | wuhS |  |
| `track.edit.delete` | Delete edit list | uid | library | wuhS |  |
| `analysis.run` | Analyse | tracks?, crate?, all?, force?, jobs? (one of tracks \| crate \| all) | library | whHj |  |
| `analysis.show` | Analysis result | track, effective? | library | rh |  |
| `stems.status` | Stem setup status | – | library | rh |  |
| `stems.setup.plan` | Plan stem setup | model_id?, analysis? | library | rh |  |
| `stems.setup.consent` | Accept model licence | asset, spdx | library | whS |  |
| `stems.setup.install` | Install models and runtime | model_id?, analysis? | library | whHjS |  |
| `stems.setup.import` | Install from a file | asset, path | library | whHjS |  |
| `stems.benchmark` | Benchmark accelerators | model_id? | library | whHjS |  |
| `stems.split` | Prepare stems | tracks?, crate?, model_id?, analyze? (one of tracks \| crate) | library | whHj |  |
| `set.list` | Sets | – | library | rh |  |
| `set.show` | Show set | uid | library | rh |  |
| `set.plan` | Plan a set | name, crate?, tracks?, options?, seed? (one of crate \| tracks) | library | wuhS |  |
| `set.put` | Save set | set | library | wuhS |  |
| `set.delete` | Delete set | uid | library | whS |  |
| `set.preview` | Preview transition | from, to, kind?, lead_bars?, tail_bars? | engine | w |  |
| `set.play` | Play set | uid, from_song? | engine | ws |  |
| `set.stop` | Stop set playback | – | engine | w |  |
| `export.club` | Prepare for rekordbox | target, scope, profile?, render_edits?, skip_unsupported? | library | whHjS |  |
| `export.track` | Render track or edit | track, edit?, path, sample_rate?, bit_depth? | library | whHjS |  |
| `export.set` | Render set | uid, path, sample_rate?, bit_depth? | library | whHjS |  |
| `export.record` | Record the mix | on, path? | engine | w |  |
| `export.record.toggle` | Start or stop recording | – | engine | w | Ctrl Shift R |
| `view.workspace` | Switch workspace | workspace | app | w |  |
| `view.workspace.toggle` | Switch Studio or Booth | – | app | w | Ctrl B |
| `view.search` | Search the browser | – | app | w | Ctrl F |
| `view.browse.up` | Library selection up | – | app | w | Shift ↑ |
| `view.browse.down` | Library selection down | – | app | w | Shift ↓ |
| `view.browse.scroll` | Move library selection | rows | app | w |  |
| `view.browse.enter` | Open selected folder or crate | – | app | w |  |
| `view.browse.back` | Up one level | – | app | w |  |
| `view.help` | Shortcuts and commands | – | app | w | ? |
| `view.palette` | Command palette | – | app | w | Ctrl K |
| `view.panel.next` | Next panel | – | app | w | F6 |
| `view.panel.previous` | Previous panel | – | app | w | Shift F6 |
| `view.panel.open` | Open panel | panel | app | w |  |
| `view.panel.close` | Close the focused panel | – | app | w | Ctrl Shift W |
| `view.decks` | Deck layout | count | app | w |  |
| `view.booth.lock` | Lock Booth layout | locked? | app | w |  |
| `view.dim` | Dimmer | level | app | w |  |
| `view.deck.focus` | Focus deck | deck | app | w |  |
| `view.waveform.zoom` | Waveform zoom | deck?, beats?, step? (one of beats \| step) | app | w | Ctrl + · Ctrl − |
| `view.editor` | Open track editor | track, edit? | app | wS |  |
| `view.library.reveal` | Show in library | track | app | w |  |
| `view.settings` | Settings | – | app | w | Ctrl , |
| `view.theme` | Theme | theme | app | w |  |
| `view.fullscreen` | Full screen | – | app | w | F11 |
| `app.commands` | List commands | namespace?, text? | app | rh |  |
| `app.describe` | Describe a command | id | app | rh |  |
| `app.inspect` | Inspect state | parts? | app | rh |  |
| `app.version` | Versions | – | app | rh |  |
| `app.jobs` | Running jobs | – | app | rh |  |
| `app.job.cancel` | Cancel job | job | app | wh |  |
| `app.script` | Run a script | requests | app | wuh |  |
| `app.undo` | Undo | – | app | w | Ctrl Z |
| `app.redo` | Redo | – | app | w | Ctrl Shift Z |
| `app.output.devices` | Audio devices | – | app | r |  |
| `app.output.configure` | Audio output | host?, mode?, buffer_frames?, sample_rate?, allow_fallback?, master?, cue? | app | wsS |  |
| `app.output.calibrate` | Measure latency | – | app | wsS |  |
| `app.quit` | Quit | – | app | ws | Ctrl Q |

### Workspace, browse and recording commands

These are the ids DESIGN.md and mapping 1.1 bind; no other ids exist for these actions.

| `id` | Semantics |
| --- | --- |
| `view.workspace.toggle` | Studio → Booth or Booth → Studio. `Ctrl B` is its only default key; `view.workspace {workspace}` sets one explicitly and has no default key. Never touches audio or jobs. |
| `view.decks {count: 2\|4}` | The deck layout of the profile (DESIGN.md's top bar `Decks 2 \| 4`). 4 → 2 while deck C or D plays is `failed`/`app`/`decks_playing`; while one is loaded the UI asks hold-to-confirm first, remote clients are not asked. |
| `view.booth.lock {locked?}` | Booth layout lock. `locked` sets it; absent toggles. Accepted in Studio too (sets Booth's lock for the next switch). Changes no audio. |
| `view.dim {level: 100\|70\|45}` | Booth dimmer level, remembered per profile; accepted in Studio, takes effect in Booth only. |
| `view.browse.up` / `view.browse.down` | Move the library selection by one row in the focused library panel (or the first library panel when none is focused); clamps at the ends. Default keys Shift ↑ and Shift ↓ (repeating while held), beside Shift ← / Shift → for loading; plain arrows stay with focused lists and scrolling panels. |
| `view.browse.scroll {rows}` | Move the selection by `rows` (−100…100, not 0; negative is up), clamped. Hardware rounds encoder deltas and carries the remainder before sending. |
| `view.browse.enter` | Selection is a folder, crate or smart crate: open it in the track list. Selection is a track: does nothing (loading is `deck.load_selected`). |
| `view.browse.back` | Go up one level in the source tree; at the root does nothing. |
| `view.waveform.zoom {deck?, beats \| step}` | Sets the beats the scrolling waveforms show across, on `deck` or (no `deck`) every deck. `beats` (1–256) is absolute; Booth shows the nearest of its 4, 8, 16, 32 and 64 bar steps. `step: in` or `out` moves each deck one step from its own current zoom, as the lane's zoom buttons do: Studio by a factor of √2 (clamped to 1–256 beats), Booth to the next bar step. At the end of the range the zoom stays and the answer is still `ok`; the UI shows that the limit is reached. `Ctrl +` and `Ctrl −` send `step`, so they keep stepping on repeat. |
| `deck.load_selected {deck?}` | Load the selected track onto `deck` (1–4); no `deck` loads to the first free visible deck. Mapping 1.1's `deck: focused` is resolved to a number by hardware before sending. `stops_music`: hold-to-confirm in the UI when the deck is audible. |
| `export.record.toggle` | Not recording: start recording the master to `<recordings folder>/<YYYY-MM-DD HH-MM-SS>.wav` from settings (as `export.record {on: true}` with no `path`). Recording: stop. `Ctrl Shift R` is its only default key; `export.record {on, path?}` stays for scripts and has no default key. State is the engine's `record.active`. |

A `view.*` command with nothing to act on (no library panel, empty list) answers `ok` with `result: null`; controllers never see errors (mapping 1.1).

## The `mint` CLI

`mint [global flags] <subcommand> [args]`. Every subcommand is a fixed mapping onto registry commands (shown below); `mint run` reaches any command.

| Global flag | Meaning |
| --- | --- |
| `--data-dir <dir>` | The app data dir (default: the app's, as [library](library.md#storage): `%APPDATA%\app.mint.studio`, `~/Library/Application Support/app.mint.studio`, `$XDG_DATA_HOME/app.mint.studio`; env `MINT_STUDIO_DATA_DIR` if set). Library, caches, models, runtime and the port file are all found under it. |
| `--json` | stdout gets exactly one `control-response` per line per command run, nothing else; stderr is silent unless the CLI itself fails. Without it: human tables on stdout (tracks, commands, crates, suggestions; a track table's KEY is `?` for an analysed track with no key and blank for one not analysed yet; `mint render` notes a full-mix render on stderr; other results as indented JSON; nothing for a null result or an engine command's acknowledgement `{applied_frame, late?}`), errors and progress on stderr. |
| `--headless` | Never attach; run in-process (`no_app` for commands that are not `headless`). |
| `--allow-live` | Sent in `hello`; lifts [Booth rules](#booth-rules). |
| `--detach` | Job commands return the job id at once (attached only). |

**Attach or headless.** Without `--headless`, the CLI reads `<data dir>/control/port.json`; if the app answers, **every** command runs in the app (one owner of the GPU, queues and undo stack; the UI shows the jobs). If there is no port file, or the pid is gone (then nothing is sent to its port), or the connection is refused, headless commands run in-process and the rest answer `no_app`. A port file whose app does not answer within 2 s is ignored (stale).

**Exit codes**: `0` every command succeeded; `1` a command failed or was refused (any error response other than below), including `no_app`, `cancelled` and `script_rolled_back`; `2` usage: bad flags or arguments, `unknown_command`, `invalid_params`, `script_invalid`.

**Track arguments** (`<track>`): a library uid (26-character ULID); otherwise a file path, looked up by location (`tracks_lookup`, Local files or `app.mint.studio.file`), then by content hash. Unknown paths are `failed`/`not_found`, except for `analyze` and `stems split`, which add them (`tracks_ensure` with the file) first. The CLI resolves files with `track.lookup` and adds them with `track.add`, run like every other command (in the app when attached), so it never opens the library itself. Path arguments (files, `-o` outputs, XML, export targets, `--map` targets) are relative to the working directory; the CLI makes them absolute before sending them. Directories passed to those two are walked for `wav`, `aif`, `aiff`, `flac`, `mp3`, `m4a`, `ogg`, `opus`. **Crate arguments** (`<crate>`): a uid or a slash path of names from the root (`Sets/Friday`), matched case-insensitively; ambiguous is `invalid_params`.

| Subcommand | Runs | Headless |
| --- | --- | --- |
| `mint commands [namespace] [--text <t>]` | `app.commands` | yes |
| `mint describe <id>` | `app.describe` (params schema, flags, keys, calls) | yes |
| `mint library scan [<plugin_id>] [--full]` | `library.scan` (default every `index` source) | yes |
| `mint library search [<text>] [--filter <rule json>] [--sort <field>] [--limit n] [--crate <crate>]` | `library.search` | yes |
| `mint library show <track>…` | `track.show` | yes |
| `mint library import-rekordbox <xml> [--on-conflict merge\|prefer-xml\|keep-library] [--map <from>=<to>]… [--offset-ms n] [--keep-analysis-grids] [--into <folder>]` | `library.import_rekordbox` | yes |
| `mint library export-rekordbox <xml> [--crate <crate>]… [--tags-to-comment]` | `library.export_rekordbox` | yes |
| `mint library export-club <target> [--crate <crate>]… [--profile cdj-safe\|any] [--render-edits] [--skip-unsupported]` | `export.club` | yes |
| `mint crate list` | `crate.list` | yes |
| `mint crate create <path> [--folder]` | `crate.create` (missing parent folders created) | yes |
| `mint crate add <crate> <track>…` / `remove <crate> <track>…` | `crate.add` / `crate.remove` | yes |
| `mint crate smart <path> --rule <rule json> [--limit n --sort f]` | `crate.create_smart`, or `crate.rules` if it exists | yes |
| `mint crate build <path> (--tracks <track>… \| --query <query json> \| --chain <seed> --length n [--from <crate>] [--direction d] [--bold b])` | `crate.build` | yes |
| `mint track tag <track>… [--add <category>/<tag>]… [--remove <category>/<tag>]…` | `track.tag` (unknown tags created) | yes |
| `mint track rate <track>… <0-5>` | `track.rate` | yes |
| `mint track cues <track> [--set <cues json>]` | `track.cues` / `track.cues.put` | yes |
| `mint track edit <track> --name <name> --bars <first>:<count>… [--uid <edit>]` | `track.grid` and `track.show` (the effective grid's bars), then `track.edit.put`: each `--bars` is a region in play order, bar 1 starting at the first downbeat of the grid override (beats form), else of the analysis; a tempo-marker override is refused (give source beats with `track.edit.put`). `--uid` replaces that edit list | yes |
| `mint analyze (<path\|track>… \| --crate <crate> \| --all) [--jobs n] [--force]` | `analysis.run` (`--jobs` 1–16, default the analysis queue's) | yes |
| `mint stems status` | `stems.status`; without `--json` the status's plain summary (`ProvisionStatus::summary`, docs/stems.md), then one line per model and runtime pack with its state | yes |
| `mint stems setup [--model <id>] [--analysis] [--accept-license]` | `stems.setup.plan`, then `stems.setup.consent` (only with `--accept-license`; otherwise a `needs_consent` step exits 1 after the plan, whose response carries the licence; the licence line goes to stderr except with `--json`) and `stems.setup.install`; without `--json` the plan prints as one line per step with its state and size, and each `blocked` step's `blocked_reason`; a blocked step exits 1 before installing | yes |
| `mint stems split (<path\|track>… \| --crate <crate>) [--model <id>] [--analyze]` | `stems.split` (`--analyze` feeds each decoded track to analysis, decoding once) | yes |
| `mint suggest [<track>] [--deck n] [--crate <crate>] [--limit n] [--direction d] [--bold b] [--require-stems]` | `library.suggest` (no track: the master deck's, attached only: `no_app`, or `not_headless` with `--headless`) | yes |
| `mint set plan <name> (--crate <crate> \| --tracks <track>…) [--options <json>] [--seed n]` | `set.plan` | yes |
| `mint set show <set>` | `set.show` (`<set>` a uid or a unique name) | yes |
| `mint set render <set> -o <file.wav> [--rate 44100\|48000\|96000] [--bits 16\|24]` | `export.set` | yes |
| `mint render <track> [--edit <uid\|name>] -o <file.wav> [--rate] [--bits]` | `export.track` | yes |
| `mint source grant <plugin_id> <dir>` / `revoke <plugin_id> <dir>` | `library.source.grant` / `library.source.revoke` (`<dir>` made absolute) | no |
| `mint run -c '<command> [<params json>]'` | that command (`dry_run` with `--dry-run`) | per command |
| `mint script <file.jsonl \| ->` | `app.script` | yes |
| `mint mcp [flags]` | the [MCP server](#mcp-server) | yes |

Commands that need a running app: every `engine` scope command (`deck.*`, `mixer.*`, `clock.*`, `grid.*`, `clip.load/unload/launch/mode/capture`, `fx.*`, `set.preview`, `set.play`, `set.stop`, `export.record`), every `view.*`, `app.undo`, `app.redo`, `app.output.*`, `app.quit`, `library.source.grant` and `library.source.revoke`. Everything else runs headless.

**Offline render** (`export.track`, `export.set`) needs no app and no device: the executor creates an in-process engine with no output (`output.state.mode: "none"`) and runs `export.start` on it. `export.track`: `deck.load` of the track's done stems (missing stems are split first, as part of the job), its effective beat grid (grid override, else analysis), `deck.edit.set` with the edit list's regions when `edit` is given, `deck.play` at frame 0; `duration_frames` is the edit timeline's length, or the track's. **Without stems**: when the track has no done stems and none can be made (no stem model or no ONNX Runtime pack installed, as `stems.status` reports), it renders the decoded full mix instead: `deck.load` with `mix {path, track_hash}` of the track's local file (engine 1.2, mix-only decks), the rest as above, and the result says `stems: false`. A track with no analysis yet has no known length or hash and is refused (`failed`/`analysis`/`invalid_input`, "analyse it first"). `export.set`: `automix::compile` of the set's arrangement for offline, with `mix_files` holding the local file of each full-mix song (a song without `model_id`, docs/automix.md); a full-mix song whose track has no local file is refused (`failed`/`library`/`source_unavailable`). **Default format** (both commands, offline and in the app alike): `bit_depth` 24, `sample_rate` the track's own for `export.track` (that of its stems, or of its file for a full-mix render, if 44100 or 48000, else 48000), 48000 for `export.set`. 24-bit keeps the headroom of gain, EQ and effects without dither (the engine renders 16, 24 or 32; recordings default to 24 too); pass `bit_depth: 16` for older players; the rate never depends on the live output device, so a render is the same with or without the app. Club export renders edits at 16-bit for CDJ-safe files (docs/library.md). An existing output file is replaced; the path's folder must exist (`failed`/`io_error`).

### Scripts (`app.script`, `mint script`)

A script is a JSON-lines file: one `control-request` per non-empty line (`id`, `dry_run`, `detach` not allowed; lines starting with `#` are comments). `mint script` turns the file into `app.script {requests}` (≤ 1000 lines) and runs it like any command.

- **Validation first**: every line is parsed and checked (command known, params valid, permissions, Booth) before any line runs. Allowed lines: `read` commands and `undoable` commands only; anything else (unknown commands, invalid lines, jobs, `stops_music`, non-undoable writes, nested `app.script`) is `script_invalid` with `line`, and nothing runs.
- **Atomic**: library-scope writes run inside one library write transaction committed after the last line succeeds; engine and app writes apply as reached and are reverted by their recorded inverses, newest first, if a later line fails. A failing line answers `script_rolled_back` with `line` and the owner's error in `message`; nothing of the script remains. Reads see the script's own earlier writes.
- **`line`** is the 1-based index of the request in `requests`; `mint script` replaces it with the line of the file (comments and blank lines counted). Messages never carry a line number of their own.
- Result: `{results: [per-line result]}`; one undo entry when attached.

## Attaching to a running app (control channel)

- **Server**: the app shell starts it at launch: TCP on **127.0.0.1** only (never `0.0.0.0` or `::`), port chosen by the OS. It is newline-delimited JSON (`control-channel`), not HTTP or WebSocket, so a web page cannot reach it; a first line that is not a valid `hello` closes the connection.
- **Port file** `<data dir>/control/port.json` (`control-port-file`): `pid`, `port`, `token` (32 random bytes, base64url, new each start), `app_version`, `channel` `{major: 1, minor: 0}`, `started_at`. Written to a temp file and renamed; created readable by the user only (mode 0600 on macOS and Linux, an ACL granting only the current user on Windows); removed on clean exit. A port file whose `pid` is gone is stale: clients send nothing to its port. A second app instance that finds a live port file does not start a channel; live means the pid runs and its port answers the token with `welcome` (any refusal there comes from another process holding the port).
- **Handshake**: the client sends `hello {channel, token, client {kind: cli | mcp, name}, allow_write?, allow_live?, grants?}` within 2 s; the token is compared in constant time. Wrong token: `closing {reason: auth_failed}`; another major: `version_mismatch`. Success: `welcome {app_version, channel, workspace, registry_revision}`. `allow_write` defaults to true for `cli`, false for `mcp`; `allow_live` to false.
- **Then**: `request {request}` (with `id`) → `response {response}`; `subscribe {events}` with `workspace` (`workspace.changed`), `jobs` (`job.progress` at most 4 a second per job, `job.done`), `library` (`library.changed`), `decks` (`deck.state` throttled to 4 Hz), `clock` (`clock.state` at 4 Hz), `grid` (`clip.state`) → `event {event, payload}`. Requests of one connection run in order; a job request does not block later requests on the same connection.
- **Limits**: 8 authenticated connections (`too_many_clients`); a connection counts once its `hello` is accepted, and the `hello` must arrive within 2 s of connecting in total, however slowly it is sent (`timeout`); at most 32 connections may be waiting for theirs (`too_many_clients`), 1 MiB per message (`message_too_large`), no message for 5 minutes closes it (`timeout`). `app_quit` is sent before the app exits, after the `app.quit` response. A client whose `app.quit` was sent and whose channel then closed before the response came takes the close as the response: `ok` with result `{}`; any other request on a closed channel is `no_app`.
- **Clients**: the server keeps the list of authenticated connections, in the order they connected, for the app's "Remote control" indicator: per connection `kind` (`cli` or `mcp`), `name` (from `hello`), `allow_write` and `allow_live` (after the defaults above) and `connected_at` (RFC 3339 UTC, milliseconds, when its `welcome` was sent). A connection joins when its `welcome` is sent and leaves when it closes; each change calls the shell's listener with the whole list. Grants and tokens are never in it.
- **Audit**: the app logs each remote request as client kind and name, command id and outcome code; never params (they can hold paths and library data).

## MCP server

`mint mcp [--data-dir d] [--headless] [--allow-write] [--allow-live] [--grant <dir>]…` speaks MCP over stdio (JSON-RPC 2.0, newline-delimited; stdout carries only protocol, logs go to stderr). Server name `mint-studio`, version the CLI's. It attaches like the CLI (`client.kind: mcp`) or runs headless. Tools are views over the registry; their `inputSchema` is the named command's `params`.

| Tool | Runs | Needs |
| --- | --- | --- |
| `commands` | `app.commands`; lists only commands this session may run | – |
| `inspect` | `app.inspect` (`control-inspect`: library summary; workspace, decks, clock, mixer and pad grid when attached; jobs) | – |
| `search_tracks` | `library.search` (`limit` capped at 100) | – |
| `suggest_next` | `library.suggest` | – |
| `execute` | any registry command: `{command, params, dry_run?}` → `control-response` | writes need `--allow-write` |
| `build_crate` | `crate.build` | `--allow-write` |
| `analyze` | `analysis.run`, always detached (returns `{job}`; poll `inspect`) | `--allow-write` |
| `export` | `{kind: club \| rekordbox \| track \| set, params}` → `export.club`, `library.export_rekordbox`, `export.track`, `export.set`, detached | `--allow-write` and a `--grant` |

- **Read-only by default**: without `--allow-write`, `build_crate`, `analyze` and `export` are not listed, `commands` lists only `read` commands, and `execute` refuses every `write` with `refused_read_only`. With it, everything the registry allows, subject to Booth rules (`--allow-live`), except `stems.setup.consent`: a model licence is accepted by a person (`mint stems setup --accept-license` or the app), so MCP clients get `refused_read_only` for it.
- **Files**: every `paths` param must be absolute and, after resolving symlinks and `..`, lie inside an allowed folder, else `refused_path` (with `param`). A part of the path that does not exist yet may not be a link (a dangling link would be followed by the writer), and writers create their output beside it and rename it into place, so the file written is the path checked. Reads: the data dir, the Local files source's folders, and `--grant` folders; headless, the Local files folders come from the plugin state file (docs/plugin-api.md, Host integration), and when it cannot be read `mint mcp` says so on stderr and starts without them. Writes: `--grant` folders only. The grants are also sent in `hello`, and the app enforces them for that connection.
- **Results**: a tool returns `structuredContent` (the result object) and the same JSON as one text item; an error response is a tool result with `isError: true` and the `control-response` error. Library and analysis content goes only to the MCP client on stdout; nothing is logged.
- A suggestion or search result lists tracks by uid with title, artist, bpm, key and energy; full records via `execute track.show`.

## Inspect (`control-inspect`)

`app.inspect {parts?}` (default all) returns `ran`, `workspace`, `library` (revision and counts), `decks` (per deck: track uid, title, artist, edit, playing, `on_air`, bpm, key, pitch, beat, remaining seconds, sync, loop), `clock`, `mixer`, `grid` (quantize and non-empty pads), `output` (from the engine's latest `output.state`: `mode`, `host`, `master` and `cue` routes, `sample_rate`, `granted_frames`, `reported_latency_ms`; `mode: none` with null `host`, `master` and `cue` when no device is open) and `jobs`. Live parts are `null` headless. Values come from the latest engine events; nothing is queried from the audio thread.

## Errors (`control-error-code`)

| Code | When |
| --- | --- |
| `unknown_command` | No registry entry with that id |
| `invalid_params` | Params fail the entry's schema, a CLI argument does not resolve, or `detach` headless |
| `not_headless` | A command needing the app was run with `--headless` |
| `no_app` | A command needing the app, and no app answers |
| `auth_failed` / `version_mismatch` | Wrong token / other channel major |
| `refused_read_only` | A write from a client without `allow_write`; `stems.setup.consent` from MCP |
| `refused_live` | [Booth rules](#booth-rules) |
| `refused_path` | A path param outside the client's grants, or relative over the channel or MCP |
| `refused_workspace` | The UI ran a command its workspace does not offer |
| `script_invalid` / `script_rolled_back` | Script refused before running / a line failed and the script was reverted |
| `nothing_to_undo` | `app.undo` / `app.redo` with an empty stack |
| `unknown_job` | `app.job.cancel` of an unknown or finished job |
| `too_many_clients` / `message_too_large` / `timeout` | Channel limits; `timeout` also for an engine command without ack in 2 s |
| `cancelled` | The job was cancelled |
| `failed` | The owner refused or failed: `domain` and `domain_code` carry its error |
| `internal` | A bug; the message says where |

## Needs from other domains

- **engine**: an in-process engine constructor with no output device that runs `export.start` for the headless offline render (the contract's `output.state.mode: "none"`, exposed as a Rust API usable outside the app).
- **library**: a transaction call that runs several API functions in one write transaction (`Library::transaction(|tx| …)`), for atomic scripts; the "Rust API" note should name registry ids from this document (`track.tag`, `crate.add`…, not `library.<group>.<verb>`), and the CLI flag is `--data-dir`, not `--library`.
- **automix**: `compile` with an offline mode that `export.set` can feed into `export.start` (no live load lead).
- **hardware**: mapping 1.1's closed command list uses these registry ids exactly: `deck.load_selected` (with `deck`), `view.browse.up`, `view.browse.down`, `view.browse.scroll` (`rows`), `view.browse.enter`, `view.browse.back`, `view.workspace.toggle`, `export.record.toggle`; the `app.*` spellings in controller-mapping.md and the mapping schema's command enum are renamed to them.
- **ui**: menus, palette (`view.palette`), keymap, help sheet and Booth hold-to-confirm read the registry; the app shell starts the channel and shows the "Remote control" indicator; DESIGN.md's keymap section moves to the registry. DESIGN.md binds `view.workspace.toggle` (Ctrl B), `view.decks`, `view.booth.lock` and `view.dim` in place of `app.workspace.toggle`, `app.decks.set`, `app.booth.lock` and `app.dim`; hold-to-confirm duration stays DESIGN.md's (800 ms).
- **agent-tooling**: glossary entries "command registry", "command id", "control channel".
- **ui** (registry revision 2): bind `track.lookup` (location, then content hash) and `track.add` (`tracks_ensure` with a file location) in the app's library backend; `library.scan` without `plugin_id` scans every index source; `export.track` and `export.set` render to a temp file beside the target and rename it into place, as the headless backend does; the channel's `read_roots` keep the Local files folders.
- **ui** (registry revision 4): run `library.source.grant` / `library.source.revoke` in the app's backend through the plugin service (`grant_folder` / `revoke_folder`), answering `{plugin_id, folders, enabled}`; fill `app.inspect`'s `output` part from the latest `output.state`; return the job results listed under [Jobs](#jobs) for `stems.setup.install` (with `first_run`) and `stems.setup.import`; render `export.track` from the full mix when no stems can be made, as under Offline render; give the new commands a UI handler or route them to the executor.
- **ui** (registry revision 5): `view.waveform.zoom {step}` steps each deck from its current zoom (Studio ×√2 or ÷√2 via `zoomBy`, Booth via `boothStep`) and shows the limit when there is no further step; the keymap leaves the deck 3 and 4 keys idle while the deck layout is 2; the help sheet and Settings, Keyboard list the new keys.
