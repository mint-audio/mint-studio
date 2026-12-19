# Engine command and event protocol

Contract owner: `engine`. Status: **Contract v1.2 (reviewed: no)**; 1.2 is the [ADR 0007](adr/0007-studio-and-booth-hybrid.md) extension (master clock, pad grid, clip capture, edit list, deck performance commands, effects catalog, start without a device, gridless and mix-only decks). Evidence: [audio spike report](../spikes/audio/REPORT.md), [ADR 0003](adr/0003-audio-backend.md). Schemas: [`engine-command`](../schemas/engine-command.schema.json), [`engine-event`](../schemas/engine-event.schema.json), [`engine-cache-ref`](../schemas/engine-cache-ref.schema.json), [`engine-clip-ref`](../schemas/engine-clip-ref.schema.json), [`engine-control-paths`](../schemas/engine-control-paths.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`. The shipped control catalog is the valid fixture [`catalog.json`](../schemas/fixtures/engine-control-paths/valid/catalog.json) and is the source for the table below. Validate with `node scripts/contracts/check.mjs engine`.

The engine is a Rust crate with a real-time audio thread. Nothing else shares its state. The UI, controllers, automix, plugins and the recorder send **commands** and receive **events**.

```
ui / hardware / automix / plugin ──Command──▶ [SPSC ring] ──▶ audio thread
                                 ◀──Event─── [SPSC ring] ◀──┘
workers (decode, stems load, stretch render-ahead, recorder, export) ◀──▶ audio thread by SPSC rings and Arc swap
```

## Transport

- Messages are JSON objects, one per message. In the Tauri app the Rust core owns the engine; the webview reaches it through Tauri commands and one event channel, hardware and automix call the same Rust API in-process. A client is identified by `client` (`ui`, `hardware`, `automix`, `plugin`, `test`). Plugins never get a ring of their own: the plugin host forwards their commands with `client: "plugin"` after checking permissions.
- A command thread (non-real-time) validates a message against the command schema's rules, resolves control paths, and writes a fixed-size enum into a lock-free SPSC ring read by the audio callback. Invalid input never reaches the audio thread; it yields an `error` event.
- Events travel the other way: the audio thread writes fixed-size records into a ring; an event thread turns them into JSON, applies rate limits and fan-out to subscribers.
- Rates: `deck.state` 60 Hz per loaded deck while playing or changing, 10 Hz when idle; `clock.state` 30 Hz and on every tempo, source, master or epoch change; `meter` 30 Hz; `clip.state` on change; `control.changed` at the `rate_hz` of the subscription; `xrun`, `device.*`, `render.ahead` on change; `output.state` on change and once a second.

## Real-time rules

- The audio thread never allocates, locks, logs, does I/O or blocks. Commands are small fixed-size enums; large data (stems, beat grids, effect instances) are prepared on workers and handed over by `Arc` swap.
- **Render-ahead** ([ADR 0003](adr/0003-audio-backend.md), measured in the spike): time-stretch and stem decode run on per-deck worker threads that fill SPSC rings; the callback only sums, applies gains/EQ/fx sends and routes cue. Target lead is 4096 frames (above the measured 7–11 ms scheduling outliers and one 25 ms STFT hop); `render.ahead` reports `ok`, `low` (under half the target) or `starved`. Stretching inline is never done for more than two decks below 512 frames.
- Seeks, loads and loop jumps bump the deck's `epoch`; workers tag rendered blocks with it and the callback drops stale blocks, so the sample counter stays authoritative.
- A command either applies or yields an `error`; the engine never panics on bad input.

## The one clock

The engine's sample counter (`frame`, at the output sample rate) is the only clock. Every event carries the `frame` it was produced at; the UI renders the latest `deck.state` and extrapolates between events, it never owns time.

- **Parts**: the four stems (`voice`, `drums`, `bass`, `rest`) of a deck play sample-aligned from one cache entry ([stems](stems.md)); gain, kill and solo act per part.
- **Beats**: each deck's position is also `beat` (float, from the beat grid's first beat) and `bar`. A deck's grid maps track frames to beats; tempo ratio and sync change how fast the deck advances on the clock, not the grid.
- **Step grid**: a step is always a quarter of a beat. The bar length comes from the beat grid's `beats_per_bar` (1–12, default 4, reported in `deck.loaded`), so a bar has `4 × beats_per_bar` steps (16 in 4/4) and `deck.state.step` counts steps since the bar start (0–47 at most). Step sequencers, pads and automix quantise to it.
- **Scheduling**: any command may carry `at`: `{ "frame": N }` fires at that absolute engine frame; `{ "deck": D, "beat": B }` fires when deck D's playhead reaches source beat B (as in 1.1; with an [edit list](#edit-list), at B's next timeline occurrence after the playhead); `{ "deck": D, "timeline_beat": T }` (1.2) fires when it reaches timeline beat T; `{ "clock": { "beat": B } }` or `{ "clock": { "bar": N } }` (1.2) fires when the [master clock](#master-clock) reaches that beat or the start of that bar (`bar` is any integer 0…2^64 − 1, as `frame` is; one the clock never reaches waits until cancelled). Scheduled commands wait in a preallocated queue (256 entries; `scheduler_full` when exceeded). An `at` already in the past applies immediately and the `ack` has `late: true`. This is how automix and export stay sample-accurate. A scheduled command may also carry `tag` (1–64 of `A–Z a–z 0–9 . _ -`; only with `at`, else `invalid_value`) so that `schedule.cancel` can withdraw it (see [Cancelling scheduled commands](#cancelling-scheduled-commands)).
- **Deck frame D**: every position the engine schedules is counted on the deck's own frame counter D: output frames since the deck's last load or seek, frozen while paused. An event at deck frame D takes effect at block `ceil(D / 64)` (the engine renders in 64-frame blocks), so tempo, loop and jump changes land on block boundaries.
- **`at {deck, beat}` and `at {deck, timeline_beat}`** are resolved when the command is sent, at the deck's current tempo ratio, as if the tempo stayed constant until then (a later tempo change or ramp moves where the beat really falls; use `at {frame}` for exact times). If that deck is not playing, the beat never arrives and the command answers `invalid_value`, as does a source beat with no timeline occurrence ahead of the playhead, either form on a [gridless](#gridless-decks) deck, and either form on a deck playing in reverse (reverse or censor); an empty deck answers `deck_empty`.
- **Sync**: `deck.sync` `tempo` matches the followed deck's effective bpm; `phase` also aligns the **beat fraction** only (not the bar: downbeats may differ). With `to: "master"` (1.2) the deck follows the [master clock](#master-clock) instead of a deck. Otherwise the followed deck is `to` if given; otherwise the lowest-numbered other deck that is playing, else the lowest-numbered other loaded deck; with none, `invalid_value`. Circular sync is `invalid_value`, as is a sync that needs a ratio outside 0.5–2. A follower tracks its leader's tempo changes and ramps. A manual `deck.tempo` on a deck turns its sync off. Sync belongs to the deck, as quantize and slip do: a deck keeps its sync mode and what it follows across `deck.load`, takes the leader's (or the clock's) tempo as the new track loads, and aligns its phase when it plays; when the new track has no grid, or would need a ratio outside 0.5–2, its sync turns off (`deck.state.sync`).

## Master clock

1.2, feature `clock`. The master clock is a tempo and a beat and bar counter that is not a deck. It is derived from the one clock (the sample counter) and never owns time; pads, clock-scheduled commands, decks synced to `master` and master-bus effects run on it. It always runs, also with no device and with every deck stopped; there is no clock play or stop.

- **State** (`clock.state`, controls `clock.*`): `bpm` 20–400 (120 at start), `beats_per_bar` 1–12 (4 at start), `beat` (clock beats since engine start, 0 at frame 0), `bar` and `bar_beat` (beats into the bar, below `beats_per_bar`), `source`, `master_deck`, `pinned`, `epoch`. Between events `beat` advances by `bpm / (60 × rate)` per frame; clients extrapolate from `frame` as for `deck.state`. A `beats_per_bar` change takes effect at the next bar start.
- **`source: "deck"`** (the default): the clock follows the **master deck**. Its `bpm` is the master deck's effective bpm (`deck.state.bpm`) and its `beats_per_bar` the deck's grid's. Its beat phase is the deck's beat fraction and its `bar_beat` the deck's beat within its bar (from the grid's downbeat). The master deck plays its edit-list timeline if it has one; regions are whole bars, so both phases are the same in source and timeline time. When the master deck's phase jumps (seek, hot cue, loop wrap, a new master), the counters move at the next block by the smallest change that matches the new phase (under half a bar either way) and `epoch` bumps; pads follow because their position derives from the clock.
- **Master deck**: `clock.source {source: "deck", deck: D}` pins deck D (`pinned: true`): it stays master while loaded, also when paused. Without `deck` the engine picks (`pinned: false`): the current master stays while it plays; when it stops (pause, end of track, eject) the master becomes the playing deck that started playing earliest; with none playing `master_deck` is null and the clock runs on at its last tempo and phase until a deck plays, which becomes master. While the master deck is paused or ejected the clock also runs free. An ejected pinned deck unpins (`pinned: false`). A [gridless](#gridless-decks) deck is never master: the engine never picks it, `clock.source` pinning it answers `invalid_value`, and a pinned deck that loads a gridless track unpins.
- **Master deck in reverse**: while the master deck plays backwards (`deck.reverse` or a held `deck.censor`) the clock runs free at its last tempo and phase, as when the master is paused; when forward play resumes it catches up with the usual smallest-change jump (`epoch` bumps). The clock never runs backwards.
- **`source: "internal"`**: the clock runs free at the tempo `clock.set_tempo` or `clock.tap` gives. Switching to internal keeps the current tempo and phase; switching to deck adopts the master deck's at the next block (a jump, `epoch` bumps).
- **`clock.set_tempo`** `bpm?`, `beats_per_bar?`, `ramp?` (same shape and formula as [tempo ramps](#tempo-ramps), with `bpm` in place of the ratio; a `ramp.beats` length is counted at the target bpm). Takes `at`. While the clock follows a deck (`source: "deck"`, whether or not a deck is master at the moment) it answers `invalid_value` (set the master deck's tempo, or switch source).
- **`clock.tap`**: internal only (`invalid_value` otherwise). Taps more than 2 s apart start over; from the fourth tap on, `bpm` becomes `60 / mean interval` of the last (up to 8) taps, rounded to 0.01, and the beat phase is set so a beat falls on the tap. A tap's time is the engine frame when the command thread received it, so tapping on a controller is as precise as its message arrival. Not idempotent; `at` refused.
- **`clock.nudge`** `beats` −1…1 (not 0): internal only (`invalid_value` while the clock follows a deck). Moves the phase by `beats` without a jump: the clock runs 4 % faster (positive) or slower until the offset is consumed, then returns exactly to `bpm`. A new nudge adds to what remains. Not idempotent; `at` refused. To nudge in deck mode, bend the master deck ([Jog](#jog)).
- **Decks synced to `master`**: `deck.sync {mode, to: "master"}` sets the deck's ratio to `clock bpm / grid bpm` (`invalid_value` if outside 0.5–2) and, with `phase`, aligns its beat fraction to the clock's. A follower tracks clock tempo changes, ramps and nudges; after a clock jump (new master, master hot cue or seek) it re-phases by a tempo bend of at most ±10 % on top of its ratio until its beat fraction matches (at most half a beat, so within 5 beats), never by a jump; if the clock leaves the follower's ratio range the deck holds the nearest limit and reads `sync_locked: false`. The master deck itself may be synced to `master`: while it is master its sync is inert (it leads, `sync_locked: true`), and it starts following when mastership moves away. A manual `deck.tempo` on a follower turns its sync off as before. `deck.sync` without `to` keeps its 1.1 meaning (another deck).
- **`at {clock: {beat: B}}` / `{clock: {bar: N}}`**: fires when `beat` reaches B, or at the start of bar N. **Callback commands** (see [Cancelling scheduled commands](#cancelling-scheduled-commands); among them `clip.*`, `column.launch`, `row.*`, mixer, fx, play and pause) wait with their clock-beat key and the mixer scheduler compares it with the clock each 64-frame block, so they fire on the block where the callback's clock reaches the beat, also after tempo, ramp or phase changes. **Deck-timeline commands** at a clock time are resolved to a deck frame when accepted and re-resolved on every clock tempo, ramp or phase change only until that frame enters the deck's render-ahead window (target lead plus device buffer); from then on they keep that frame, which is the `ack`'s `applied_frame` (the ack is sent then, not on acceptance). A jump past it fires it at once (once); a target already passed applies immediately with `late: true`. It shares the 256-entry queue and `schedule.cancel`.

## Messages, order, ack, idempotency

- Every command: `{ "v": 1, "seq": N, "client": "…", "at"?: …, "tag"?: "…", "cmd": "…", … }`. `seq` is a per-client counter. Every command receives exactly one `ack` (`seq`, `client`, `applied_frame`, optional `late`) or one `error` carrying the same `seq`, except a scheduled command that `schedule.cancel` withdraws before it fires: it gets `schedule.cancelled` instead of its ack. `deck.load` and `export.start` ack when accepted and finish with `deck.loaded` / `export.done` or an `error` with the same `seq` (or `export_id`).
- **Order**: commands of one client apply in `seq` order; between clients, in the order they reach the command thread. A command with `at` is ordered by its time, then by arrival.
- **Idempotent**: all absolute setters (`deck.tempo`, `deck.stem.gain`, `mixer.crossfader`, every `on` flag, `control.set` on non-relative controls) set a value, so replays and duplicates are harmless. **Not idempotent**: relative controls (`deck.jog`, `deck.seek` with `relative`, `deck.beatgrid.shift`, `deck.loop.move`, `deck.loop.resize`, `deck.beatgrid.tap`, `deck.beatgrid.scale`, triggers; 1.2: `clock.tap`, `clock.nudge`, `clip.launch`, `column.launch`, `clip.capture`, `deck.loop.recall`, `deck.fx.release`). Clients must not retry these on timeout.
- Rapid controller values (jog, faders) may be coalesced by the command thread: for an absolute control only the latest value in a callback period is applied; relative deltas are summed.
- Unknown `cmd` yields `unsupported_command`; an unparsable message yields `error` with `seq: null`.

## Versioning

`v` is the protocol **major** and is a constant in both schemas. The `hello` command (`protocol: {major, minor}`) is answered by the `hello` event (`engine_version`, `protocol`, `sample_rate`); a major mismatch answers `version_mismatch` and the engine ignores the client. Minor versions add commands, events, optional fields, error codes and controls; consumers ignore events and fields they do not know. Removing or changing the meaning of anything bumps `v`, together with a new schema `$id`. Today: **1.2**.

- **1.2** adds the master clock, pad grid, clip capture, edit list, quantized seek, slip, reverse and censor, saved loops, beat grid edits, trim, jog bend, the effects catalog, the master effects bus, `deck.fx.release`, starting with no device (`output.state.mode: "none"`), the `engine-clip-ref` schema, error codes `pad_empty`, `pad_busy` and `pad_memory`, `at {deck, timeline_beat}`, [gridless decks](#gridless-decks) (`deck.load` without `beat_grid`, with null `bpm`, `beats_per_bar`, `beat`, `bar`, `step` and cue `beat`s on such a deck only), [mix-only decks](#mix-only-decks) (`deck.load` with `mix`, `deck.loaded.model_id` null on such a deck only), `renumbered` on `deck.beatgrid.changed`, `deck.cue.set`, the `deck.{deck}.loop.roll` control, `row`/`column` on `error`, optional `rows` on `meter`, optional fields on `hello`, `deck.loaded` and `deck.state`, and the controls marked 1.2 below. `output.state` may now carry `mode: "none"` with `host`, `master` and `cue` null: a 1.2 client must accept that. `to: "master"` in `deck.sync` was accepted but unspecified in 1.1 and now means the master clock. Nulls appear only on decks a 1.2 client loaded without a grid or with `mix`, so a 1.1 client never sees them. `at {deck, beat}` keeps its 1.1 meaning (source beats).
- **Feature detection**: the `hello` event lists `features` (`clock`, `pad_grid`, `clip_capture`, `edit_list`, `quantized_seek`, `slip`, `reverse`, `saved_loops`, `beatgrid_edit`, `trim`, `jog_bend`, `fx_catalog`, `fx_master`, `fx_release`, `output_none`, `gridless`, `mix_load`, `calibrate`), `decks: 4` and `grid {rows: 8, columns: 8}` (with `pad_grid`). An engine advertises a feature only when every command, event and control of it works; a command of a feature it does not list answers `unsupported_command` and its controls answer the same. A 1.0/1.1 engine sends no `features`: treat it as the empty list.
- **Decks**: four decks (1–4) always exist on a 1.2 engine. The UI may lay out four decks unconditionally; a deck without a track answers `deck_empty` as before.
- **1.1** adds `tag` on scheduled commands, `schedule.cancel` and the `schedule.cancelled` event; a recording without `path` never replaces an existing file; and an `export.start` whose script lists a later `at.frame` before an earlier one is refused with `invalid_value` (1.0 silently applied it late).

## Commands

Parameters not listed are rejected. `deck` is 1–4, `stem` is `voice | drums | bass | rest`, a `position` is `{frame}`, `{beat}` or `{ms}`.

| `cmd` | Parameters |
| --- | --- |
| `hello` | `protocol` |
| `capabilities.query` | none; answered by the `capabilities` event |
| `output.configure` | optional `host`, `mode` (`exclusive \| shared \| asio`), `buffer_frames` 32–4096 (a request; the engine rounds and reports `granted_frames`), `sample_rate`, `sample_format` (exclusive only), `allow_fallback` (default true), `master` and `cue` `{device_id, channel_pair}` (`cue: null` disables cue); at least one. `mode: "none"` (1.2, alone) closes the device (see [Output backend rules](#output-backend-rules-adr-0003)) |
| `output.calibrate` | `action`: `start \| cancel` (plays a click and expects it on a looped-back input; answered by `calibration.result`) |
| `deck.load` | `deck`, `track {plugin_id, track_id}`, exactly one of `stems {track_hash, model_id}` (the [`engine-cache-ref`](../schemas/engine-cache-ref.schema.json) shape) or `mix {path, track_hash}` (1.2, [mix-only](#mix-only-decks)), `beat_grid? {beats[], bpm, downbeat_index, beats_per_bar?}` (optional in 1.2: without it the deck is [gridless](#gridless-decks)), `start?`, `prepare?`; 1.2: `gain_db?` −24…24 (trim), `cue_point?` (position), `hot_cues?` `[{index 1–16, position}]`, `saved_loops?` `[{index 1–8, start, beats}]`, `edit?` (regions); duplicate indices answer `invalid_value` |
| `deck.eject` | `deck` |
| `deck.play` / `deck.pause` | `deck` |
| `deck.cue` | `deck`, `action`: `press` (go to cue, preview while held) `\| release \| set` |
| `deck.cue.set` | `deck`, `position` (1.2; stores the cue point at a source position without touching playback, see [Saved loops and cues](#saved-loops-and-cues)) |
| `deck.seek` | `deck`, `to` (position), `relative?` (then `to` is a signed offset, e.g. `{beat: -4}`; absolute positions are never negative), `quantize?` (see [Quantize](#quantize-and-beat-jump)), `timeline?` (1.2: absolute `to` on the edit-list timeline) |
| `deck.jog` / `deck.scratch` | `deck`, `delta`, `mode?` (`auto \| bend \| scratch \| search`) / `deck`, `on` (platter touched); see [Jog](#jog) |
| `deck.tempo` | `deck`, exactly one of `ratio` 0.5–2 or `bpm` 20–400, `ramp?` `{beats \| frames, curve?}` (`linear` default, or `smooth`) |
| `deck.keylock` / `deck.pitch` | `deck`, `on` / `deck`, `semitones` −12…12 |
| `deck.sync` | `deck`, `mode` (`off \| tempo \| phase`), `to?` (`master` or a deck) |
| `deck.beatgrid.shift` / `.set_bpm` / `.set_downbeat` / `.tap` / `.scale` / `.reset` | `deck`, `ms` / `bpm` / `position?` / – / `factor` 0.5 or 2 / –; see [Beat grid edits](#beat-grid-edits) |
| `deck.quantize` / `deck.slip` / `deck.reverse` / `deck.censor` | `deck`, `on` (1.2; [Quantize](#quantize-and-beat-jump), [Slip, reverse, censor](#slip-reverse-censor)) |
| `deck.trim` | `deck`, `gain_db` −24…24 (1.2) |
| `deck.edit.set` | `deck`, `regions` (`[{source_beat, beats}]`, 1–512) or `null` (1.2; [Edit list](#edit-list)) |
| `deck.loop.set` | `deck`, `beats` 0.0625–64, `start?` (without it the loop starts at the playhead, or at beat 0 while the playhead is before the grid's first beat, so a loop never starts at a negative beat; a roll's start is never below beat 0 either), `enable?`; also `.active` (`on`), `.resize` (`factor`), `.move` (`beats`), `.roll` (`beats` 0.0625–8, `on`; [Loop roll](#loop-roll)), `.clear` |
| `deck.loop.saved.set` / `deck.loop.recall` | `deck`, `index` 1–8, `loop` (`{start, beats}` or `null`) / `deck`, `index` (1.2; [Saved loops and cues](#saved-loops-and-cues)) |
| `deck.hotcue.set` / `.trigger` / `.clear` | `deck`, `index` 1–16, `position?` / `action` (`press \| release`) / – |
| `deck.stem.gain` / `.kill` / `.solo` | `deck`, `stem`, `gain` 0–1.5 / `on` / `on` |
| `deck.fx.unit` / `.on` / `.mix` / `.param` | `deck`, `slot` 1–4, `unit` (id or `null`), `stems?` (parts the slot processes, default all) / `on` / `mix` 0–1 / `param` 1–8, `value` 0–1 |
| `deck.fx.release` | `deck`, `slot` (1.2; echo-out, see [Effects](#effects)) |
| `fx.catalog.query` | none (1.2); answered by `fx.catalog` |
| `fx.master.unit` / `.on` / `.mix` / `.param` | `slot` 1–2, then as `deck.fx.*` without `deck` and `stems` (1.2) |
| `deck.eq` / `deck.eq.kill` / `deck.filter` | `deck`, `band` (`low \| mid \| high`), `gain` 0–1.5 / `band`, `on` / `value` −1…1 |
| `mixer.crossfader` / `.curve` | `value` −1…1 / `curve` (`smooth \| sharp \| constant_power \| cut`) |
| `mixer.deck.gain` / `.fader` / `.xfade` | `deck`, `gain` 0–1.5 / `value` 0–1 / `side` (`left \| center \| right`; before any is sent, decks 1 and 3 are left and decks 2 and 4 right) |
| `mixer.cue.route` / `.mix` / `.gain`, `mixer.master.gain` | `deck`, `on` / `value` 0–1 / `gain` 0–1.5 / `gain` 0–1.5 |
| `clock.set_tempo` | `bpm?` 20–400, `beats_per_bar?` 1–12, `ramp?` (only with `bpm`); at least one (1.2; [Master clock](#master-clock)) |
| `clock.tap` / `clock.nudge` | – / `beats` −1…1, not 0 (1.2) |
| `clock.source` | `source` (`deck \| internal`), `deck?` (only with `deck`) (1.2) |
| `clip.load` / `clip.unload` | `row` 1–8, `column` 1–8, `clip` ([`engine-clip-ref`](../schemas/engine-clip-ref.schema.json); at most 120 s, see [Pad memory](#pad-grid)), `mode?` (`loop` default `\| retrigger \| oneshot \| gate`), `follow_tempo?` (default true) / `row`, `column` (1.2; [Pad grid](#pad-grid)) |
| `clip.launch` | `row`, `column`, `quantize?`, `action?` (`press` default `\| release`) (1.2) |
| `clip.stop` | exactly one of `row` or `all: true`, `quantize?` (1.2) |
| `column.launch` | `column`, `quantize?` (1.2) |
| `grid.quantize` | `value` (`off \| beat \| bar \| 2bars \| 4bars`) (1.2) |
| `row.gain` / `.mute` / `.filter` / `.cue` | `row`, `gain` 0–1.5 / `on` / `value` −1…1 / `on` (1.2) |
| `clip.capture` | `deck`, `stems?` (default all), `bars` (1, 2, 4, 8, 16), `row`, `column`, `path` (`.wav`), `mode?`, `launch?` (1.2; [Clip capture](#clip-capture)) |
| `record.configure` / `record.start` / `record.stop` | `directory?`, `format?` (`wav \| flac`), `bit_depth?` / `path?` (see [Recording](#recording)) / – |
| `export.start` / `export.cancel` | `export_id`, `path`, `format`, `sample_rate`, `bit_depth`, `duration_frames`, `script[]` (commands with `at.frame`, rendered offline faster than real time on the same code path; see [Exporting](#exporting)) / `export_id` |
| `schedule.cancel` | `match {client?, tag?}` with at least one: withdraws the pending scheduled commands sent by `client`, carrying `tag`, or both (see [Cancelling scheduled commands](#cancelling-scheduled-commands)) |
| `control.set` | `path` (a concrete control path), `value` |
| `state.subscribe` / `state.unsubscribe` | `id` (client-chosen, unique per client), `paths[]` (control paths, `*` allowed per segment), `rate_hz` 1–120 (same `id` replaces that subscription only; at most 16 per client, else `too_many_subscriptions`) / `id` (`unknown_subscription` if absent) |

Automix has no command of its own: it loads decks and sends ordinary commands with `at`, or an `export.start` script.

## Events

Every event is `{ "v": 1, "frame": N, "event": "…", … }`.

| `event` | Fields |
| --- | --- |
| `hello` | `engine_version`, `protocol`, `sample_rate`; 1.2: `features[]`, `decks` (4), `grid {rows, columns}` |
| `ack` | `seq`, `client`, `applied_frame`, `late?` |
| `error` | `seq` (or null), `client`, `code`, `message`, `deck?`, `export_id?`, `row?`, `column?` |
| `capabilities` | `devices[]`: `device_id`, `name`, `host`, `modes`, `min_frames`, `default_frames`, `supported_rates`, `exclusive_formats`, `channels`, `is_default` (the host's own ranges are wrong on WASAPI, so these come from the engine's probe) |
| `output.state` | `host`, `mode`, `master`, `cue`, `sample_rate`, `requested_frames`, `granted_frames`, `reported_latency_ms`, `measured_round_trip_ms` (null unless calibrated), `render_ahead_frames`, `load_lead_ms` (null before the first load), `fallback_from?`; with `mode: "none"` `host`, `master` and `cue` are null |
| `xrun` | `count`, `late_count`, `starved_count`, `worst_wake_ms` (totals since the stream opened). Only a device's callback counts late wake-ups (and measures `worst_wake_ms`): the null backend of `mode: "none"` is heard by nobody, so its late wakes are not dropouts |
| `device.lost` / `device.changed` | `role` (`master \| cue`), `device_id`, `fallback_device_id` / `reason` (`user \| hotplug \| default_changed \| restored`) |
| `deck.loaded` | `seq`, `deck`, `track_hash`, `model_id` (null for a mix-only load), `duration_frames`, `sample_rate`, `bpm`, `beats_per_bar` (both null for a gridless load), `epoch`, `load_ms`, `gain_db` (1.2) |
| `deck.ready` | `seq`, `deck`, `epoch`, `start_frame`, `ahead_frames`, `prime_ms` |
| `deck.state` | `deck`, `epoch`, `loaded`, `playing`, `position_frame`, `beat`, `bar`, `step`, `bpm` (these four null on a gridless deck), `tempo_ratio`, `pitch_semitones`, `keylock`, `sync`, `sync_locked`, `loop` (null or `{active, start_beat, end_beat}`); 1.2 (always sent by a 1.2 engine): `master`, `quantize`, `reverse`, `trim_db`, `slip {on, shadow_beat}`, `edit` (null or `{region, timeline_beat, timeline_beats}`) |
| `meter` | `master`, `cue`, `decks[]` of `{deck, peak, stems{voice,drums,bass,rest}}`; peaks are linear `[left, right]` since the last meter event; 1.2: `rows[]` of `{row, peak}` with `pad_grid` |
| `control.changed` | `subscription` (the id), `snapshot` (true for the full values sent right after `state.subscribe`), `changes[]` of `{path, value}`; a change matching several subscriptions is sent once per subscription |
| `render.ahead` | `deck`, `ahead_frames`, `target_frames`, `state` (`ok \| low \| starved`) |
| `record.progress` | `state` (`recording \| stopped \| failed`), `path`, `frames`, `bytes` |
| `export.progress` / `export.done` | `export_id`, `fraction` / `export_id`, `path`, `frames` |
| `schedule.cancelled` | `seq`, `client`, `tag?` of a scheduled command that `schedule.cancel` withdrew |
| `calibration.result` | `round_trip_ms`, `round_trip_frames` |
| `clock.state` | `bpm`, `beat`, `bar`, `bar_beat`, `beats_per_bar`, `source`, `master_deck` (or null), `pinned`, `epoch` (1.2) |
| `clip.state` | `row`, `column`, `state` (`empty \| loaded \| queued \| playing \| stopping`), `mode`, `beats`, `follow_tempo` (null when empty), `at_beat` (pending start or stop, else null), `position_beats` (playing or stopping, else null), `seq?` (1.2) |
| `clip.captured` | `seq`, `client`, `deck`, `row`, `column`, `stems` (`[]` from a mix-only deck), `clip` (clip ref), `source_regions[]` (`sourceSpans`: whole beats from any grid beat), `frames` (1.2) |
| `deck.beatgrid.changed` | `deck`, `reason` (`shift \| set_bpm \| set_downbeat \| tap \| scale \| reset`), `renumbered?`, `beat_grid` (the whole grid, `deck.load` shape with `beats_per_bar`; null after `reset` of a deck loaded without one) (1.2) |
| `deck.cues.changed` | `deck`, `cue_point {beat, ms}`, `hot_cues[] {index, beat, ms}` (`beat` null on a gridless deck), `saved_loops[] {index, start_beat, start_ms, beats}` (1.2; the full set after any change, and after `deck.loaded`) |
| `fx.catalog` | `units[]` of `{id, name, release, params[] {index, name, unit, min, max, default, scale, steps?, beat_synced}}` (1.2) |

Error codes: `bad_message`, `unsupported_command`, `version_mismatch`, `invalid_value`, `unknown_control`, `control_read_only`, `no_such_deck`, `deck_empty`, `deck_not_ready`, `unknown_subscription`, `too_many_subscriptions`, `stems_not_ready`, `stems_meta_invalid`, `device_not_found`, `device_busy`, `exclusive_unavailable`, `format_unsupported`, `buffer_unsupported`, `queue_full`, `scheduler_full`, `record_failed`, `export_failed`, `io_error`, `internal`; 1.2: `pad_empty` (launch of a pad without a clip), `pad_busy` (load, unload or capture into a pad that is queued, playing or stopping), `pad_memory` (a `clip.load` or `clip.capture` that would exceed the [pad memory budget](#pad-grid)).

## Loading from the stem cache

`deck.load` names a cache entry by `stems {track_hash, model_id}` and carries the beat grid. The engine resolves `<cache>/stems/<track_hash>/<model_id>/`, loads it only if `done` exists (`stems_not_ready` otherwise; it never waits for a running job), reads `meta.json` for `layout`, `files`, `sample_rate` and `duration_seconds` (`stems_meta_invalid` on mismatch), decodes on a worker, converts to the engine's f32 stereo-pair format and hands the deck over by `Arc` swap. It never writes into the cache. `deck.loaded` reports the loaded duration, `beats_per_bar`, epoch and `load_ms`. The engine never analyses audio: `mint_studio_mix::analysis::analyse` gives a `beat_grid` (`beats`, `bpm`, `downbeat_index`, `beats_per_bar`) in exactly this shape, with `trust`, `key`, `energy` and `sections` (in track beats) for automix.

### Gridless decks

1.2, feature `gridless`. `deck.load` without `beat_grid` (analysis gave `grid: null`: beatless, or under 8 s) loads a **gridless** deck. It plays linearly from `start` at ratio 1; `deck.tempo {ratio}`, keylock, pitch, stems, EQ, fx, mixer, hot cues and the cue point at `{frame}` or `{ms}` work as on any deck.

- **State**: `deck.loaded.bpm` and `beats_per_bar` are null; `deck.state` `beat`, `bar`, `step` and `bpm` are null, `sync` is `off`, `loop` null, `edit` null; `deck.cues.changed` `beat` values are null (ms are set); controls `deck.N.bpm` and `deck.N.beat.phase` read 0.
- **Refused with `invalid_value`**: any position given as `{beat}` (seek, hot cue, cue point, `deck.load start`), `quantize: true` on `deck.seek`, `deck.quantize {on: true}`, beat jump (`deck.N.beatjump`, `seek.beats`), `deck.tempo {bpm}` and `ramp.beats`, `deck.sync` (as follower, and as `to` of another deck's sync), `deck.loop.*` (set, active, resize, move, roll), `deck.loop.saved.set`, `deck.loop.recall`, `deck.load saved_loops` and `edit`, `deck.edit.set`, `clip.capture`, `at {deck, beat}` and `at {deck, timeline_beat}` naming it, `clock.source {deck}` pinning it, `deck.beatgrid.shift`, `.set_downbeat`, `.scale`, and `.reset` while it is still gridless.
- **Clock**: never master deck (see [Master clock](#master-clock)); with only gridless decks playing the clock runs free.
- **Deck fx**: `beat_synced` params of its slots use master clock beats, as master slots do; `deck.fx.release` pauses at the next block instead of the next beat.
- **Creating a grid**: `deck.beatgrid.set_bpm {bpm}` or four `deck.beatgrid.tap`s give a uniform grid with a beat at the playhead (its first beat the earliest at or after 0 s, the playhead's beat a downbeat); `deck.beatgrid.changed` carries it with `renumbered: true`, and the deck is from then on an ordinary deck. `deck.beatgrid.reset` returns to the load's state: gridless, with `beat_grid: null`.

### Mix-only decks

1.2, feature `mix_load`. A track whose stems are not split yet still plays: `deck.load` with `mix {path, track_hash}` in place of `stems` decodes that file (wav, flac, mp3, ogg vorbis, m4a/aac; another format answers `format_unsupported`, an unreadable file `io_error`) on a worker to the engine's format, as one part. `beat_grid`, `start`, `prepare`, cues, loops, `edit` and every deck command work as with stems, except:

- `deck.stem.gain`, `.kill`, `.solo`, and `deck.fx.unit` with `stems` other than all four answer `stems_not_ready`. Meters and `deck.N.stem.{stem}.level` report the mix under `rest` and 0 for `voice`, `drums` and `bass`.
- `deck.loaded.model_id` is null. `clip.capture` without `stems` takes the mix (`clip.captured.stems: []`); with `stems` it answers `stems_not_ready`.
- **Attaching the stems**: once the split is `done`, the caller sends `deck.load` with `stems` for the same `track_hash` to the mix-only deck, playing or paused. The engine decodes them on a worker as for any load, then plays them in place of the mix from the next block it renders, crossfaded over the engine's fade (the stems are time-aligned with the mix, so nothing moves and the switch is not heard). Everything else stays as it was: playhead, transport, `epoch`, grid, cues, loops, edit list, tempo, sync, trim, scheduled events; the load's other fields (`beat_grid`, `start`, `prepare`, cues, loops, `edit`, `gain_db`) are not applied and no `deck.ready` follows. `deck.loaded` (same `epoch`, the stems' `model_id` and `duration_frames`) tells the caller the deck plays stems; from then on stem commands and stem-scoped fx work. A `deck.load` with `stems` of another track, or with `mix`, loads as usual.
- In export scripts mix loads work like stem loads; the file must exist when the export runs.

### Preparing a deck ahead (`deck.ready`)

`deck.load` with `prepare: true` loads paused and primes the deck's render-ahead ring at `start` (default 0). `deck.loaded` follows decode and hand-over; `deck.ready` follows when the ring reaches its target lead (`prime_ms`). A deck is `ready` (control `deck.N.ready`) until it plays, seeks or is ejected. The new load never disturbs a deck that is still playing the old track on another slot; automix loads the incoming deck, waits for `deck.ready`, then sends `deck.play` with `at`. A `deck.play`, `deck.cue` press or `deck.loop.*` on a deck that is loaded but not yet ready is accepted but may starve (`render.ahead` `starved`); an `at`-scheduled `deck.play` whose deck is not ready when it fires is rejected with `deck_not_ready` and the deck stays paused. **Lead time**: `output.state.load_lead_ms` is the 95th percentile of `load_ms + prime_ms` over recent loads (null until a first load, so the first load must use a conservative default such as 3 s). Automix sends `deck.load` at least `load_lead_ms` plus a safety margin before the first scheduled command needing the deck.

### Tempo ramps

`deck.tempo` with `ramp` glides from the current ratio `from` to the target ratio `to`, starting at the deck frame D of the command (or its `at`), which becomes the ramp's start block. The ramp length `L` in frames is `ramp.frames`, or for `ramp.beats` `max(1, round(beats * 60 * rate / (bpm * tempo)))` with `rate` the output sample rate, `bpm` the track's grid bpm and `tempo` the target ratio, fixed when the command applies. For step `s` = 0, 1, 2… blocks after the start block the ratio rendered is

```
ratio(s) = from + (to - from) * shape(min(1, (64 * s + 32) / L))
shape(t) = t                  (curve linear, the default)
shape(t) = t * t * (3 - 2 * t) (curve smooth)
```

Once `64 * s >= L` the ratio is exactly `to` and the ramp ends. A later `deck.tempo`, `deck.sync` or `deck.load` on the deck cancels it. Because the curve depends only on D, a live set and an `export.start` script produce the same glide.

### Real time versus offline

The offline renderer (export) is frame-exact. Live, an event is applied at the block it names, but blocks already rendered ahead into the ring (up to the 4096-frame target, plus the device buffer) have been sent to the device: a command can be heard up to about 85 ms after its frame. Schedule with `at` and the lead times above rather than relying on immediate effect.

### Cancelling scheduled commands

`schedule.cancel` withdraws every command that was accepted with an `at` still in the future, matches `match` (sent by `match.client` if given, carrying `match.tag` if given) and has not taken effect yet. It acks at once; it does not take `at` itself. Each withdrawn command then gets one `schedule.cancelled` with its own `seq`, `client` and `tag`, usually within the next callback. A command whose frame arrives before the withdrawal reaches the audio thread fires normally and is answered as usual, so a client that needs certainty waits for either the command's `ack` or its `schedule.cancelled`.

- **Callback commands** (`deck.play`, `deck.pause`, `deck.stem.*`, `deck.fx.*`, `deck.eq*`, `deck.filter`, `mixer.*`; 1.2: `deck.trim`, `fx.master.*`, `clock.set_tempo`, `clip.launch`, `clip.stop`, `column.launch`, `row.*`): ack when they fire, so a withdrawn one never acks and the engine forgets the value it would have set (controls and `deck.state` read as before).
- **Deck-timeline commands** (`deck.tempo`, `deck.keylock`, `deck.pitch`, `deck.loop.*`; 1.2: `deck.slip`, `deck.reverse`, `deck.censor`): ack when accepted, with `applied_frame` the frame they are due at; a withdrawn one follows its ack with `schedule.cancelled`, and the tempo, keylock, pitch and sync it set read as before. Live, an event that a deck worker has already rendered into the ring ahead (up to about 85 ms, see below) has taken effect and is not withdrawn. The tempo of a deck that follows another by sync is withdrawn with the leader's command.
- A seek, load or eject of a deck already drops that deck's pending deck-timeline events, without `schedule.cancelled`.
- `match` may name another client: the ui can withdraw what automix scheduled. A match with nothing pending acks and sends nothing else. In an export script `schedule.cancel` has nothing to withdraw, since script commands run when the script reaches them.

### Recording

The caller chooses the file. `record.start` with `path` writes exactly there: a relative path is relative to the engine process's working directory, the directory must exist, and an existing file is replaced. Without `path` the engine writes `mint-studio-<unix seconds>.wav` into the `record.configure` `directory` (default `.`, the process's working directory), adding `-2`, `-3`, … so that it never replaces a file. A host that records without `path` must first send `record.configure` with an absolute `directory` (the app shell does, on every engine it opens); the `.` default only serves tools and tests that always pass `path`. Either way the file is a wav at the output sample rate with `bit_depth` (default 24); `flac` answers `format_unsupported`. A file that cannot be created answers `record_failed`, as does a `record.start` while recording. The `ack` comes when the audio thread starts feeding the recorder; the chosen path is in every `record.progress` (the first one at the next poll, then every second, and on `stopped` or `failed`). `at` is refused on `record.*`.

### Exporting

`export.start` renders `duration_frames` frames of a fresh offline engine at `sample_rate` into `path` (wav; `flac` answers `format_unsupported`; relative to the engine's working directory, replaced if present). The live decks and mixer are not used and not disturbed; only registered effect units are shared. The export engine's decks start through the crossfader (`mixer.deck.xfade` `center`), not on the live default sides, so a script renders each deck at its own level unless it assigns a side. The script runs in the order listed: each command with `at {frame}` applies exactly at that frame of the export, a command without `at` applies where the script has got to (after the previous one), and `at {deck, beat}` is resolved against the export's own decks as live. `at.frame` values must not decrease along the script (`invalid_value`); commands at or after `duration_frames` are not run. Because script commands run when reached, commands that refuse `at` live (`deck.load`, `deck.eject`, `deck.seek`, …) may carry `at.frame` here. A `deck.load` loads synchronously (with `prepare: true` its `deck.ready` is immediate). Any `error` from a script command aborts the export: the partial file is removed and the client gets `export_failed` with `export_id`.

A caller that holds an automix compiled plan (`automix::compile` with `Playback::Export` at the export's `sample_rate`) sends:

```json
{ "v": 1, "seq": 30, "client": "ui", "cmd": "export.start", "export_id": "set-1", "path": "exports/set.wav",
  "format": "wav", "sample_rate": 48000, "bit_depth": 24, "duration_frames": 14400000,
  "script": [ { "v": 1, "seq": 0, "client": "automix", "at": { "frame": 0 }, "cmd": "deck.load", "deck": 1, "…": "…" } ] }
```

- `script` is `ScheduledCommand::wire(i)` of every compiled command, in the order `compile` returns them (which is by frame), with any `seq` (the index is fine); each carries `at {frame}` from `Clock::frame`, the first song's setup at frame 0.
- `duration_frames` is `Clock::frame(total_beats)` of the same clock; `sample_rate` is the `CompileOptions` rate, so script frames and the export clock agree.
- The stems of every song must be in the engine's cache (`done` present) at the time of the export; a missing one fails the export with `export_failed`.
- Progress is `export.progress` with `export_id`; the end is `export.done` (`path`, `frames`) or `export_failed`; `export.cancel` stops it.

### Not supported in 1.2

The 1.2 protocol answers `unsupported_command` for: `deck.scratch`, `deck.jog` with `mode: "scratch"`, `output.calibrate` (feature `calibrate`, which no 1.2 engine lists: a client offers a latency measurement only when `hello.features` has it), `flac` for recording and export (`wav` only), and a `sample_rate` in `output.configure` that differs from the engine's rate. Commands of a feature the engine does not list in `hello.features` answer the same (a 1.1 engine: `deck.jog`, all `deck.beatgrid.*` and `quantize: true` on `deck.seek`). `at` is refused with `unsupported_command` on `hello`, `capabilities.query`, `output.*`, `deck.load`, `deck.eject`, `deck.cue`, `deck.cue.set`, `deck.seek`, `deck.sync`, `deck.hotcue.*`, `deck.jog` (a jog is a hand on the platter, heard at once), `deck.beatgrid.*`, `deck.quantize`, `deck.edit.set`, `deck.loop.saved.set`, `deck.loop.recall`, `clock.source`, `clock.tap`, `clock.nudge`, `clip.load`, `clip.unload`, `clip.capture`, `grid.quantize`, `fx.catalog.query`, `record.*`, `export.*`, `schedule.cancel` and `state.*` (outside an export script); it works on play/pause, tempo, loops, slip, reverse, censor, trim, stem, fx (deck and master), eq, filter, mixer, `clock.set_tempo`, `clip.launch`, `clip.stop`, `column.launch` and `row.*`. The schema still accepts these messages so the protocol stays stable; consumers must handle the error and not rely on them. Controls whose only command is unsupported (`deck.N.jog.touch`) answer the same.

## Pad grid

1.2, feature `pad_grid`. 8 rows × 8 columns of pads; a pad is empty or holds one **clip**. Rows are exclusive: at most one pad per row plays and at most one is queued. Every pad's audio goes through its row; rows sum into master after the crossfader and before the master effects bus and `mixer.master.gain`. Rows are not effect targets in 1.2 (they have a filter only).

- **Clip** ([`engine-clip-ref`](../schemas/engine-clip-ref.schema.json)): `path` (wav or flac, any rate, mono or stereo; relative to the engine's working directory), `bpm`, `beats` (0.25–256, quarter beats), `start_ms?` (where clip beat 0 is in the file, default 0), `gain_db?` −24…24. The clip is the `beats × 60 / bpm` seconds from `start_ms`, at most **120 s** (`invalid_value` above); a file shorter than that answers `invalid_value`, an unreadable one `io_error`, another format `format_unsupported`. The engine never writes a clip it loads.
- **`clip.load`** acks when accepted; a worker decodes, resamples to the engine rate and (with `follow_tempo`) stretches it to the clock; then `clip.state` `loaded` with the load's `seq`, or an `error` with `seq`, `row`, `column`. Loading onto a loaded pad replaces it; onto a queued, playing or stopping pad answers `pad_busy`, as does `clip.unload` there. `clip.unload` of an empty pad acks. `at` is refused on `clip.load`, `clip.unload` and `clip.capture`.
- **Pad memory**: a loaded clip counts 3 × its length (its decoded copy plus room for one stretched copy at the 2× limit below); the sum over loaded pads may not exceed **1800 s** (about 690 MB at 48 kHz). A `clip.load` or `clip.capture` past it answers `pad_memory` and the pad is unchanged. Replacing a pad's clip counts the new clip only.
- **`follow_tempo`** (default true): the clip plays at the clock tempo with its pitch kept, so `beats` clip beats last `beats` clock beats, within a stretch of clock bpm / clip `bpm` of 0.5–2 (outside it the clip plays at the nearest limit and its passes drift from the clock). Only **playing and queued** pads hold a stretched copy. It is rendered on a stretch worker that runs at lower priority than the deck render workers: when a pad is queued, and again once the clock tempo has **settled** (stayed within 0.5 % for 250 ms) more than 0.5 % away from the copy's tempo; the new copy is handed over by `Arc` swap at a pass start. Until then the current copy (or, for a pad whose first copy is not ready at its launch, the decoded clip) is resampled to the exact clock tempo, so pitch moves by at most 0.5 % **once the tempo has settled**, and by the unsettled difference during a ramp, bend or fader ride. In an export the copy is re-rendered synchronously at every pass start whose tempo differs by more than 0.5 % from the copy's, so the export is deterministic. `false`: the clip plays at its own speed; launches and stops are still quantized but its passes are not re-aligned to the clock.
- **Launch modes** (`mode`, default `loop`):

| Mode | `clip.launch` press | while playing, press again | `release` |
| --- | --- | --- | --- |
| `loop` | starts at the boundary, repeats until stopped | restarts from the clip start at the next boundary | ignored (ack) |
| `retrigger` | plays once from the start | restarts from the start at the next boundary | ignored (ack) |
| `oneshot` | plays once to the end | ignored (ack) | ignored (ack) |
| `gate` | starts at the boundary, repeats while held | ignored (ack) | stops at once with a 5 ms fade, unquantized; before the start it cancels the queue |

- **Quantize** (`grid.quantize`, default `bar`; a command's own `quantize` overrides it for that command): `off` = the block the command applies at; `beat` = the next integer clock `beat`; `bar` = the next bar start; `2bars` / `4bars` = the next bar start whose `bar` is a multiple of 2 / 4. "Next" is the first boundary at or after the block the command applies at. Clips are rendered ahead of the callback, so a launch lands on its boundary sample-accurately. With `at`, a launch or stop fires exactly at `at` and `quantize` is ignored.
- **`clip.launch`** on an empty pad answers `pad_empty`. Launching queues the pad (`queued`, `at_beat` = its boundary). A pad already queued in the row goes back to `loaded` (newer replaces). At the boundary the row's playing pad ends (5 ms fade) and the queued pad starts from clip beat 0 on the same frame. A pass that reaches its end in `retrigger` or `oneshot` returns the pad to `loaded`.
- **`clip.stop`** `row` or `all: true`: a playing pad becomes `stopping` (`at_beat` = the boundary) and `loaded` at the boundary (5 ms fade); queued pads in those rows go back to `loaded` at once. Nothing playing: ack.
- **`column.launch`**: every loaded pad of the column launches as `clip.launch` press would, on one boundary; rows whose pad in the column is empty are left alone.
- **Rows**: `row.gain` 0–1.5 (1), `row.mute` (master only; cue still hears a routed row), `row.filter` −1…1 (as `deck.filter`), `row.cue` (to the cue output, pre-mute). These, `clip.launch`, `clip.stop` and `column.launch` take `at`; `grid.quantize` does not.
- **Events**: `clip.state` on every state change and, for a playing pad, at each pass start; `position_beats` (clip beats into the pass at `frame`) and `at_beat` let the UI draw progress from `clock.state` between events. A full set for all 64 pads is not sent on its own: subscribe to `clip.*.*.state` for a snapshot. `meter.rows` carries each row's peak post gain, mute and filter.
- **Export**: pad commands work in `export.start` scripts like deck commands; the clips must exist when the export runs.

## Clip capture

1.2, feature `clip_capture`. `clip.capture {deck, stems?, bars, row, column, path, mode?, launch?}` copies material from a loaded deck (playing or paused) into a pad.

- **What**: the chosen stems (default all four) summed at unity, from the deck's source audio: before stem gain, kill and solo, EQ, filter, effects, trim and fader. It is the material, not the mix.
- **Span**: if a loop is active and the playhead is in it (with an edit list, in a region that holds the loop), one pass of the loop (`bars` is ignored; `beats` = the loop length); a loop whose start is not on a grid beat or whose length is not a whole number of beats answers `invalid_value` (so `source_regions` and the clip's `beats` are always whole beats). Otherwise the last `bars` bars of the deck's timeline (its edit list if any, else the track) ending at the last bar start at or before the playhead. Fewer bars than that before the playhead answers `invalid_value`; an empty deck `deck_empty`; a gridless deck `invalid_value`; a busy pad `pad_busy`; a clip over 120 s `invalid_value`; past the pad budget `pad_memory`. Reverse and slip do not change the span: it is always read forwards from the timeline.
- **Write**: a worker writes `path` (a stereo wav, 32-bit float, at the stems' sample rate; the directory must exist; an existing file is replaced; failure answers `io_error` and the pad is unchanged). The caller (the library) chooses `path` and keeps the file; the engine never deletes it.
- **Result**: the pad holds `{path, bpm, beats}` with `beats` = bars × `beats_per_bar` (or the loop's beats) and `bpm` = `beats × 60 / duration` (the grid's tempo over that span), `mode` (default `loop`), `follow_tempo: true`. `clip.captured` (`seq`, `client`, `deck`, `row`, `column`, `stems`, `clip`, `source_regions` the source spans copied in order (the `sourceSpans` def of the command schema: integer `source_beat` and `beats`, not necessarily bars), `frames`) comes first, then `clip.state` `loaded`. With `launch: true` the pad then launches at the grid quantize, so it lands on the clock's bar grid.
- The audio thread is not involved: the deck's stems are already in memory.

## Edit list

1.2, feature `edit_list`. An edit list is an ordered list of bar-snapped **regions** of the source track that a deck plays instead of the linear track: cut, repeat, reorder, extend. It is non-destructive; the library stores it with the track.

- **`deck.edit.set {deck, regions}`**: `regions` is `[{source_beat, beats}]` (1–512) or `null` (clear). `source_beat` must be a downbeat of the deck's grid (`(source_beat − downbeat_index) mod beats_per_bar = 0`), `beats` a positive multiple of `beats_per_bar`, and `source_beat + beats` at most the grid's last beat index; regions may repeat, overlap and come in any order. Anything else answers `invalid_value`. `deck.load` takes the same list as `edit`.
- **Timeline**: the regions in order; timeline beat 0 is the first region's `source_beat`, and a timeline frame is a source frame at tempo 1 (the timeline is `Σ (beats[source_beat + beats] − beats[source_beat])` seconds long). Region boundaries are joins handled like loop wraps: the cut falls on the exact frame where the playhead passes the region's end (its start while playing backwards, into the previous region), inside the 64-frame block being rendered; from that frame the next region starts on a new time-stretch voice primed at its first frame while the outgoing voice, still fed the source that follows the region, fades out over 32 frames (linear, weight 1 at the cut frame, 0 after 32). A block holds at most one cut: a join that falls in a block after a jump or a wrap is taken at the start of the next block. The deck's end is the end of the timeline (the end of the last region), not the end of the source: from the frame it is reached (the timeline's start while playing backwards) the deck fades out over the same 32 frames and pauses, as at the end of the track. Without an edit list the timeline is the track and the deck renders exactly as in 1.1 (the same bytes).
- **Positions stay in source time on the wire**: `position_frame`, `beat`, `bar`, `step`, loops, hot cues, the cue point, saved loops, the beat grid, `slip.shadow_beat` and `deck.load start` are source positions. `deck.state.edit` adds `region` (index of the region playing; at a join the next one), `timeline_beat` and `timeline_beats` (the regions' beats summed). Why: everything stored against a track (grid, cues, loops, analysis sections, waveforms) is in source time and stays valid when the edit list changes; a source beat can occur on the timeline zero or many times, so only the things that must name one moment use timeline beats.
- **Timeline addressing**: `at {deck, timeline_beat}` names a timeline beat; relative `deck.seek`, beat jump and a jog search move along the timeline, across joins; absolute `deck.seek` with `timeline: true` names a timeline position (`frame` and `ms` count timeline frames from the timeline's start; `timeline` has no effect on a relative seek). A quantized seek or hot cue and a quantized saved-loop recall wait for the next timeline beat, as without an edit list. Slip's shadow runs along the timeline. `at {deck, beat}` stays a source beat (1.1 meaning) and fires at that beat's next timeline occurrence after the playhead (`invalid_value` if none, also when it only played before).
- **Source addressing**: an absolute seek, hot cue, cue point (`deck.cue` press and release; `deck.cue.set` stores any source position) or saved loop lands on the first timeline occurrence of that source position; a position in no region answers `invalid_value`. `deck.load` starts at `start`'s first occurrence, and at the timeline's start without `start` or when no region holds it.
- **Loops**: a loop must lie inside the region the playhead is in: `deck.loop.set`, `.move`, `.resize`, `.active` on and `.roll` on whose loop would not (checked against the playhead at the command's frame) answer `invalid_value`, and so does `deck.loop.recall` of a saved loop that does not lie inside the region of its start's first occurrence. A loop wraps in source time, which is the same as timeline time inside one region; one that ends where its region ends wraps there instead of joining. When the playhead is in a region that does not hold the loop, the loop does not wrap. A seek or a new edit list drops the loop, as a seek does without one.
- **Sync and clock**: regions are whole bars, so beat fraction and bar phase are the same in source and timeline time; sync and the master clock need nothing else.
- **Beat grid edits**: only `deck.beatgrid.shift` is allowed while an edit list is set (others answer `invalid_value`: clear the list, edit the grid, re-snap the list). A shift never renumbers beats (see [Beat grid edits](#beat-grid-edits)), so the list's `source_beat`s keep naming the same bars.
- **Setting a list while playing**: the playhead keeps its source frame if a region holds it (first occurrence), otherwise it moves to timeline beat 0; clearing the list (`null`) keeps the source frame. The epoch bumps, the loop and pending deck-timeline events are dropped and slip's shadow keeps its distance from the playhead, as for a seek; the tempo stays. The deck answers `deck_empty` without a track and `invalid_value` without a beat grid. `at` is refused live (`unsupported_command`) and allowed in export scripts, where `at {frame}` places it in the script.
- **Clip capture** reads the bars from the timeline ([Clip capture](#clip-capture)): `source_regions` lists the spans in timeline order, neighbours that continue each other in the source as one span, and each join in the clip is crossfaded as the deck plays it.
- **Rendering an edited track** uses the [export](#exporting) path: a script of `deck.load` (with `edit`, `prepare: true`) and `deck.play`, both at frame 0, on a fresh export engine whose mixer defaults are neutral; `sample_rate` = the stems' rate; `duration_frames` = `round(rate × Σ (beats[source_beat + beats] − beats[source_beat]))` over the regions, with `beats[]` the grid's beat times. The file is what the deck plays: the sum of its four stems.

## Deck performance commands

1.2. Each is optional per engine (`features`).

### Quantize and beat jump

Feature `quantized_seek`. `deck.seek` with `quantize: true`: an absolute target snaps to the nearest grid beat, a relative offset rounds to whole beats; while the deck plays the jump happens on the deck's first beat at or after the **render-ahead horizon** (now + target lead + device buffer), so the beat phase continues and a synced deck stays locked; the engine renders it as a timed epoch switch at that frame. While paused it is immediate. A relative quantized seek sent while an earlier one still waits for its beat adds to it: two `{beat: 32}` jumps pressed within one beat move 64 beats, as fast presses do on hardware; an absolute one lands on its own target. A deck that has played to the end of its timeline (or back to its start, playing backwards) is paused like any other, so a quantized seek there is immediate and nothing is left waiting for the next `deck.play`. Unquantized seeks and hot cues jump at once (epoch bump, re-render from the frame the callback has reached). A **beat jump** is `deck.seek {to: {beat: ±N}, relative: true, quantize: true}`, control `deck.{deck}.beatjump`. `deck.quantize {deck, on}` (default off, `deck.state.quantize`) applies the same snapping to `deck.seek` without its own `quantize`, the `seek.beats` control, hot cue presses, `deck.loop.set` without `start` (the start snaps to the nearest beat) and `deck.loop.recall`.

### Slip, reverse, censor

Features `slip` and `reverse`. `deck.slip {deck, on}`: while on, a shadow playhead keeps moving as if nothing interrupted the track; loops and rolls, held hot cues, reverse and censor become temporary, and when the action ends (loop off, roll or hot cue released, reverse off) playback continues at the shadow position (`slip.shadow_beat`, null when nothing holds the playhead). A seek or beat jump moves both. Turning slip off keeps the current position. `deck.reverse {deck, on}` latches backwards playback at the deck's tempo (keylock as set); at the timeline start the deck pauses. `deck.censor {deck, on}` plays backwards while on with slip forced for its duration; on release the deck continues at the shadow position. Without `at`, reverse and censor start and end like a hot cue: the epoch bumps and the worker re-renders from the frame the callback has reached, so they are heard within one device buffer. With `at` they are deck-timeline commands. While a deck plays backwards: a loop wraps at its start (from start back to end); `at {deck, …}` naming it answers `invalid_value`; `deck.seek` with `quantize` snaps but jumps at once; beat-synced deck fx use the absolute tempo ratio; if it is the master deck the clock runs free ([Master clock](#master-clock)).

### Loop roll

`deck.loop.roll {deck, beats, on}` (control `deck.{deck}.loop.roll`: a value 0.0625–8 is `on` with that size, 0 is `on: false`). On: a loop of `beats` starting at the last multiple of `beats` on the grid at or before the playhead (always quantized, whatever `deck.quantize`), active at once, with slip forced on for its duration. Another `on` while rolling changes the size, keeping the roll's start snapped to the new size. Off: the roll's loop is cleared and playback continues at the shadow position, so the track kept time ([Slip](#slip-reverse-censor)); a loop that was active before the roll is restored inactive. A roll on a gridless deck answers `invalid_value`. Takes `at` (deck-timeline command).

### Saved loops and cues

Feature `saved_loops`. A deck holds a cue point, 16 hot cues and 8 saved loops, internally as source frames, so a beat grid edit keeps them in time and only their beat values change. `deck.load` may set them (`cue_point`, `hot_cues`, `saved_loops`). `deck.loop.saved.set {deck, index, loop}` stores `{start, beats}` (from `deck.state.loop`, for instance) or clears with `null`; `deck.loop.recall {deck, index}` sets that loop, activates it and jumps to its start (quantized with `deck.quantize`); an empty slot answers `invalid_value`. `deck.cue.set {deck, position}` stores the cue point at `position` (a source position, clamped to the track, as `deck.hotcue.set` with `position` stores a hot cue), playing or paused: it never moves the playhead, stops a cue preview or changes what is heard, so the app can restore an earlier cue point (undo) while the deck plays. As for every cue and loop setter, `deck.quantize` does not snap it (quantize applies when a cue is pressed, not stored), the position is kept in source time with or without an [edit list](#edit-list) (one that no region holds is stored, and a later `deck.cue` press answers `invalid_value` until the list holds it), a `{beat}` position on a gridless deck answers `invalid_value` and a deck without a track answers `deck_empty`. After `deck.loaded` and after every change (`deck.cue` set, `deck.cue.set`, `deck.hotcue.set` and `.clear`, `deck.loop.saved.set`, a grid edit) the engine sends `deck.cues.changed` with the full set in source beats and ms, for the caller to persist.

### Beat grid edits

Feature `beatgrid_edit`; these were `unsupported_command` in 1.1. Each answers its ack and then `deck.beatgrid.changed` with the whole new grid in the `deck.load` shape; `deck.state.bpm` and any sync follow, and the deck's `epoch` does not change.

**Index stability**: beat indices (edit-list `source_beat`, analysis `sections`, `deck.state.beat`) count from the grid's first beat. `shift` and `set_downbeat` never change which time an index names apart from the shift itself: a `shift` that would move the first beat before 0 s, or drop or add a beat, answers `invalid_value`. `set_bpm`, `tap`, `scale` and `reset` build a new grid whose first beat is the earliest at or after 0 s and send `renumbered: true` when any index now names a different beat; a consumer holding beat indices against the old grid converts them through the old grid's beat times (index → seconds → nearest beat of the new grid). Cues and loops need nothing: the engine keeps them as frames.

| Command | Effect |
| --- | --- |
| `shift {ms}` | every beat time moves by `ms` (−1000…1000) |
| `set_bpm {bpm}` | a uniform grid at `bpm` through the beat nearest the playhead (that beat keeps its time and bar position), covering the track |
| `set_downbeat {position?}` | the beat nearest `position` (default the playhead) becomes a downbeat; beat times unchanged |
| `tap` | as `clock.tap` (four taps, 2 s gap, last 8), then `set_bpm` anchored on the latest tap |
| `scale {factor}` | 2 inserts a beat midway between neighbours; 0.5 keeps every other beat counted from the downbeat |
| `reset` | the grid `deck.load` gave |

`at` is refused. With an edit list only `shift` is allowed.

### Trim

Feature `trim`. `deck.load gain_db` and `deck.trim {deck, gain_db}` (−24…24 dB, default 0) set a gain applied at the channel's gain stage together with `mixer.deck.gain` (after EQ, filter and deck fx, before the fader); the library computes auto-gain from loudness and sends it. `deck.loaded.gain_db` and `deck.state.trim_db` report it. Takes `at`.

### Jog

Feature `jog_bend`. `deck.jog` `delta` is in ticks (the mapping converts raw encoder values). `bend`, and `auto` while playing: each tick moves the playhead by 1 ms of track time, applied as a bend: a separate factor of at most ±10 % that multiplies the deck's ratio (ramped or not) in following blocks (no jump, no epoch bump). A bend never cancels a tempo ramp or sync and is not a `deck.tempo`. `search`, and `auto` while paused: each tick is a relative seek of 10 ms (the epoch bumps). `deck.jog` takes no `at` (`unsupported_command`, see [Not supported in 1.2](#not-supported-in-12)). `mode: "scratch"`, `deck.scratch` and the `deck.{deck}.jog.touch` control answer `unsupported_command`: vinyl scratching is out of scope ([ADR 0007](adr/0007-studio-and-booth-hybrid.md)).

## Effects

Features `fx_catalog`, `fx_master`, `fx_release`.

- **`fx.catalog.query`** answers `fx.catalog`: every registered unit (built-in and plugin) with `id`, `name`, `release` (supports echo-out) and up to 8 `params` `{index, name, unit, min, max, default, scale, steps?, beat_synced}`. Wire values stay 0–1 (`deck.fx.param`, `fx.master.param`); value `v` means `min + v × (max − min)` for `linear`, `min × (max / min)^v` for `log`, and `steps[min(n − 1, floor(v × n))]` for `steps` (n steps). `default` is the wire value a new instance starts with. A `beat_synced` value is in beats of the deck (deck slots) or of the master clock (master slots). The UI renders slots from the catalog; it hard-codes no unit.
- **Built-in units** (1.2):

| `id` | Params (index: name, unit, scale) | `release` |
| --- | --- | --- |
| `echo` | 1 time beats steps [0.125, 0.25, 0.5, 0.75, 1, 2] (synced); 2 feedback 0–0.92 linear; 3 tone 0–1 linear | yes |
| `delay` | 1 time beats steps [0.0625, 0.125, 0.25, 0.5, 0.75, 1, 2, 4] (synced); 2 feedback 0–0.95 linear; 3 ping-pong 0–1 linear | yes |
| `reverb` | 1 size 0–1; 2 damping 0–1; 3 width 0–1 (linear) | yes |
| `flanger` | 1 rate 0.05–5 Hz log; 2 depth 0–1; 3 feedback 0–1 | no |
| `phaser` | 1 rate beats steps [0.5, 1, 2, 4, 8, 16] (synced, one sweep); 2 depth 0–1; 3 feedback 0–0.9 | no |
| `bitcrush` | 1 bits 2–16 linear (rounded); 2 downsample 1–32 x log | no |
| `gate` | 1 rate beats steps [0.0625, 0.125, 0.25, 0.5, 1] (synced); 2 duty 0–1; 3 depth 0–1 | no |
| `filter-sweep` | 1 rate beats steps [1, 2, 4, 8, 16] (synced, one sweep); 2 depth 0–1; 3 resonance 0–1 | no |

  `echo`, `reverb` and `flanger` keep their 1.1 parameters. An unknown `unit` answers `invalid_value`. An `echo` or `delay` time is at most 4 s: a beat value longer than that at the current tempo (2 or 4 beats at a slow tempo) is held at 4 s.
- **Master bus**: two slots, `fx.master.unit {slot 1–2, unit}`, `.on`, `.mix`, `.param` as `deck.fx.*`, processing the sum of decks and rows before `mixer.master.gain`, the recorder and the cue's master blend. They take `at`.
- **`deck.fx.release {deck, slot}`** (echo-out): the slot must hold a unit with `release: true` and be on (`invalid_value` otherwise). At the deck's next beat after the device's next buffer (a deck playing forwards on a beat grid); a paused, gridless or reversed (reverse or censor) deck releases at the next 64-frame block, which on a paused deck lets the slot ring out what it holds the deck pauses and its input to the slot stops; the slot keeps rendering its tail post-fx through the deck's channel: trim, `mixer.deck.gain`, fader and crossfader apply; EQ and filter do not (they sit before the deck fx). While the tail is live the slots run on the paused deck with silent input, and the play/pause fade acts on the slots' input, not on the channel output, so the tail is not silenced by the pause. It ends once the tail (the deck's signal after its fx slots, sample peak of either channel) has stayed below −90 dBFS for 4 s without a break (at least the longest built-in delay, so a slow echo's silent gap between repeats is not taken for its end), when the deck plays again, or when the slot is switched off or changed. The pause is reported like `deck.pause`. Takes `at` (then it fires at `at`, not the next beat).

## Output backend rules (ADR 0003)

- **Windows** default is the engine's own WASAPI backend in **exclusive** mode at **256 frames** @ 48 kHz (5.3 ms); 128 is opt-in via `buffer_frames`. If exclusive fails (virtual cables, busy device, unsupported format) and `allow_fallback` is true, the engine falls back to **shared** (IAudioClient3 low-latency period where the driver exposes one, else the fixed 480-frame period) and `output.state.fallback_from` says why. With `allow_fallback: false` it answers `exclusive_unavailable`. `asio` is opt-in and only offered when a driver is present in `capabilities`.
- **macOS / Linux**: cpal (CoreAudio, JACK/ALSA, PipeWire) behind the same backend trait, 256 frames default; no latency is claimed until measured there. Never below 256 on virtual devices.
- The callback thread gets MMCSS "Pro Audio" (or the platform's real-time priority); `output.state` reports what was granted. The engine processes f32 stereo pairs and converts at the edge (exclusive devices may be i16/i24/i32).
- `granted_frames` and `reported_latency_ms` are what the driver reports; the acoustic round trip is `null` until `output.calibrate` runs with a loopback.
- **Starting** (1.2): the engine opens the default output device if one opens and adopts its rate (WASAPI shared mode runs at the device's mix format rate); it uses the null backend below only when no device opens, or after `output.configure {mode: "none"}`. The null backend is an explicit offline state of its own, not "no host": everything that works with a device (asynchronous loads, workers, the mixer, `output.configure`) works on it.
- **Running without a device** (1.2, feature `output_none`): the engine runs on a **null realtime backend**: a thread that pulls 256-frame blocks at the engine rate (48 kHz unless configured) in real time and discards them. The clock, decks, pads, meters, scheduling and recording run as with a device; nothing is heard. `output.state` reports `mode: "none"`, `host`, `master` and `cue` null, `granted_frames` 256, `reported_latency_ms` 0. `output.configure` with a `master` route (or `host`/`mode` for the default device) attaches a device. While no deck and no pad is loaded the engine adopts the device's rate and sends `hello` and `output.state` again with the new `sample_rate`; otherwise it keeps the engine rate (exclusive mode falls back as above) and a device that cannot run at it in any mode answers `format_unsupported` and the engine stays on the null backend. The frame count never changes; `output.configure {mode: "none"}` detaches it. A lost device with no fallback also moves the engine to the null backend (`device.lost` with `fallback_device_id: null`, then `output.state` `none`), so the clock never stops.
- A lost device emits `device.lost` and the engine moves the role to the default device if one exists (`fallback_device_id`) or silences it; when the device returns, `device.changed` with `restored`. A stream restart never changes the clock's frame count.

## Addressable controls (`mapping`)

Every control the [controller mapping](controller-mapping.md) needs is a **control path**: dot-separated, lowercase, placeholders expanded over `deck` 1–4, `stem` `voice|drums|bass|rest`, `band` `low|mid|high`, `slot` 1–4, `param` 1–8, `index` 1–16; 1.2: `saved` 1–8, `row` 1–8, `column` 1–8, `master_slot` 1–2. Mappings write with `control.set` (or name the equivalent typed command) and read state for lights and displays by `state.subscribe` (one subscription per consumer, each with its own id); the engine answers each with a `control.changed` snapshot and then only changes. Types: `bool`; `float`/`enum` with the range or values shown; `trigger` (send `true`); `relative` (a signed delta in the unit; the mapping's encoder mode converts raw values first). Writes outside a range are rejected with `invalid_value`; `ro` controls reject writes with `control_read_only`. Load, output, record configuration, export, clip load and capture, and subscriptions are not controls (`deck.{deck}.ready` is the read-only state of a prepared load); mappings reach those commands by name. The machine-readable table is the catalog fixture; the two must not differ. The 1.2 catalog has 84 entries, which expand to 961 paths (`deck.{deck}.loop.roll` included).

| Path | Type | Range / values | Default | Access | Command |
| --- | --- | --- | --- | --- | --- |
| `deck.{deck}.play` | bool | false\|true | – | rw | `deck.play`, `deck.pause` |
| `deck.{deck}.cue` | bool | false\|true | – | rw | `deck.cue` |
| `deck.{deck}.cue.set` | trigger | – | – | wo | `deck.cue` |
| `deck.{deck}.seek.beats` | relative (beats) | – | – | wo | `deck.seek` |
| `deck.{deck}.jog` | relative (ticks) | – | – | wo | `deck.jog` (bend while playing, search while paused) |
| `deck.{deck}.jog.search` | relative (ticks) | – | – | wo | `deck.jog` |
| `deck.{deck}.jog.touch` | bool | false\|true | – | wo | `deck.scratch` |
| `deck.{deck}.tempo` | float (ratio) | 0.5…2 | 1 | rw | `deck.tempo` |
| `deck.{deck}.keylock` | bool | false\|true | true | rw | `deck.keylock` |
| `deck.{deck}.pitch` | float (semitones) | −12…12 | 0 | rw | `deck.pitch` |
| `deck.{deck}.sync` | enum | off\|tempo\|phase | off | rw | `deck.sync` |
| `deck.{deck}.sync.locked` | bool | false\|true | – | ro | – |
| `deck.{deck}.beatgrid.shift` | relative (ms) | – | – | wo | `deck.beatgrid.shift` |
| `deck.{deck}.beatgrid.tap` | trigger | – | – | wo | `deck.beatgrid.tap` |
| `deck.{deck}.beatgrid.set_downbeat` | trigger | – | – | wo | `deck.beatgrid.set_downbeat` |
| `deck.{deck}.loop.active` | bool | false\|true | false | rw | `deck.loop.active` |
| `deck.{deck}.loop.beats` | float (beats) | 0…64 (0 clears) | 0 | rw | `deck.loop.set`, `deck.loop.clear` |
| `deck.{deck}.loop.halve` | trigger | – | – | wo | `deck.loop.resize` |
| `deck.{deck}.loop.double` | trigger | – | – | wo | `deck.loop.resize` |
| `deck.{deck}.loop.move` | relative (beats) | – | – | wo | `deck.loop.move` |
| `deck.{deck}.loop.roll` | float (beats, held) | 0…8 (0 releases; 0.0625 minimum otherwise) | – | wo | `deck.loop.roll` |
| `deck.{deck}.hotcue.{index}.trigger` | bool (press/release) | false\|true | – | wo | `deck.hotcue.trigger` |
| `deck.{deck}.hotcue.{index}.set` | trigger | – | – | wo | `deck.hotcue.set` |
| `deck.{deck}.hotcue.{index}.clear` | trigger | – | – | wo | `deck.hotcue.clear` |
| `deck.{deck}.hotcue.{index}.active` | bool | false\|true | – | ro | – |
| `deck.{deck}.stem.{stem}.gain` | float | 0…1.5 | 1 | rw | `deck.stem.gain` |
| `deck.{deck}.stem.{stem}.kill` | bool | false\|true | false | rw | `deck.stem.kill` |
| `deck.{deck}.stem.{stem}.solo` | bool | false\|true | false | rw | `deck.stem.solo` |
| `deck.{deck}.stem.{stem}.level` | float | 0…4 | – | ro | – |
| `deck.{deck}.fx.{slot}.on` | bool | false\|true | false | rw | `deck.fx.on` |
| `deck.{deck}.fx.{slot}.mix` | float | 0…1 | 0 | rw | `deck.fx.mix` |
| `deck.{deck}.fx.{slot}.param.{param}` | float | 0…1 | 0.5 | rw | `deck.fx.param` |
| `deck.{deck}.eq.{band}` | float | 0…1.5 (1 flat) | 1 | rw | `deck.eq` |
| `deck.{deck}.eq.{band}.kill` | bool | false\|true | false | rw | `deck.eq.kill` |
| `deck.{deck}.filter` | float | −1…1 | 0 | rw | `deck.filter` |
| `deck.{deck}.gain` | float | 0…1.5 | 1 | rw | `mixer.deck.gain` |
| `deck.{deck}.fader` | float | 0…1 | 1 | rw | `mixer.deck.fader` |
| `deck.{deck}.xfade` | enum | left\|center\|right | left (decks 1, 3), right (decks 2, 4) | rw | `mixer.deck.xfade` |
| `deck.{deck}.pfl` | bool | false\|true | false | rw | `mixer.cue.route` |
| `deck.{deck}.loaded` | bool | false\|true | – | ro | – |
| `deck.{deck}.ready` | bool | false\|true | – | ro | – |
| `deck.{deck}.bpm` | float | 20…400 | – | ro | – |
| `deck.{deck}.position` | float | 0…1 | – | ro | – |
| `deck.{deck}.beat.phase` | float | 0…1 | – | ro | – |
| `deck.{deck}.level` | float | 0…4 | – | ro | – |
| `deck.{deck}.beatjump` | relative (beats) | – | – | wo | `deck.seek` (quantized) |
| `deck.{deck}.quantize` | bool | false\|true | false | rw | `deck.quantize` |
| `deck.{deck}.slip` | bool | false\|true | false | rw | `deck.slip` |
| `deck.{deck}.reverse` | bool | false\|true | false | rw | `deck.reverse` |
| `deck.{deck}.censor` | bool (hold) | false\|true | – | wo | `deck.censor` |
| `deck.{deck}.trim` | float (dB) | −24…24 | 0 | rw | `deck.trim` |
| `deck.{deck}.loop.saved.{saved}.recall` | trigger | – | – | wo | `deck.loop.recall` |
| `deck.{deck}.loop.saved.{saved}.present` | bool | false\|true | – | ro | – |
| `deck.{deck}.fx.{slot}.release` | trigger | – | – | wo | `deck.fx.release` |
| `deck.{deck}.master` | bool | false\|true | – | ro | – |
| `mixer.crossfader` | float | −1…1 | 0 | rw | `mixer.crossfader` |
| `mixer.crossfader.curve` | enum | smooth\|sharp\|constant_power\|cut | constant_power | rw | `mixer.crossfader.curve` |
| `mixer.master.gain` | float | 0…1.5 | 1 | rw | `mixer.master.gain` |
| `mixer.cue.gain` | float | 0…1.5 | 1 | rw | `mixer.cue.gain` |
| `mixer.cue.mix` | float | 0…1 | 0.5 | rw | `mixer.cue.mix` |
| `mixer.master.level` | float | 0…4 | – | ro | – |
| `mixer.cue.level` | float | 0…4 | – | ro | – |
| `clock.bpm` | float (bpm) | 20…400 | 120 | rw | `clock.set_tempo` |
| `clock.tap` | trigger | – | – | wo | `clock.tap` |
| `clock.nudge` | relative (beats) | – | – | wo | `clock.nudge` |
| `clock.source` | enum | deck\|internal | deck | rw | `clock.source` |
| `clock.master_deck` | int | 0…4 (0 none) | – | ro | – |
| `clock.beat.phase` | float | 0…1 | – | ro | – |
| `clock.bar.phase` | float | 0…1 | – | ro | – |
| `clip.{row}.{column}.launch` | bool (press/release) | false\|true | – | wo | `clip.launch` |
| `clip.{row}.{column}.state` | enum | empty\|loaded\|queued\|playing\|stopping | – | ro | – |
| `row.{row}.gain` | float | 0…1.5 | 1 | rw | `row.gain` |
| `row.{row}.mute` | bool | false\|true | false | rw | `row.mute` |
| `row.{row}.filter` | float | −1…1 | 0 | rw | `row.filter` |
| `row.{row}.cue` | bool | false\|true | false | rw | `row.cue` |
| `row.{row}.stop` | trigger | – | – | wo | `clip.stop` |
| `row.{row}.level` | float | 0…4 | – | ro | – |
| `column.{column}.launch` | trigger | – | – | wo | `column.launch` |
| `grid.quantize` | enum | off\|beat\|bar\|2bars\|4bars | bar | rw | `grid.quantize` |
| `grid.stop` | trigger | – | – | wo | `clip.stop` |
| `fx.master.{master_slot}.on` | bool | false\|true | false | rw | `fx.master.on` |
| `fx.master.{master_slot}.mix` | float | 0…1 | 0 | rw | `fx.master.mix` |
| `fx.master.{master_slot}.param.{param}` | float | 0…1 | 0.5 | rw | `fx.master.param` |
| `record.active` | bool | false\|true | false | rw | `record.start`, `record.stop` |

## Open questions

ASIO (no driver was available to test), CoreAudio, JACK and PipeWire buffer behaviour, and the acoustic round trip are unmeasured ([report](../spikes/audio/REPORT.md)). Effect units from plugins appear in `fx.catalog` once the effect extension point has a contract; 1.2 defines only the built-in units.
