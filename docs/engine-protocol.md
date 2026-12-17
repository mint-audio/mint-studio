# Engine command and event protocol

Contract owner: `engine`. Status: **Contract v1 (reviewed: no)**. Evidence: [audio spike report](../spikes/audio/REPORT.md), [ADR 0003](adr/0003-audio-backend.md). Schemas: [`engine-command`](../schemas/engine-command.schema.json), [`engine-event`](../schemas/engine-event.schema.json), [`engine-cache-ref`](../schemas/engine-cache-ref.schema.json), [`engine-control-paths`](../schemas/engine-control-paths.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`. The shipped control catalog is the valid fixture [`catalog.json`](../schemas/fixtures/engine-control-paths/valid/catalog.json) and is the source for the table below. Validate with `node scripts/contracts/check.mjs engine`.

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
- Rates: `deck.state` 60 Hz per loaded deck while playing or changing, 10 Hz when idle; `meter` 30 Hz; `control.changed` at the `rate_hz` of the subscription; `xrun`, `device.*`, `render.ahead` on change; `output.state` on change and once a second.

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
- **Scheduling**: any command may carry `at`: `{ "frame": N }` fires at that absolute engine frame; `{ "deck": D, "beat": B }` fires when deck D's playhead reaches beat B. Scheduled commands wait in a preallocated queue (256 entries; `scheduler_full` when exceeded). An `at` already in the past applies immediately and the `ack` has `late: true`. This is how automix and export stay sample-accurate. A scheduled command may also carry `tag` (1–64 of `A–Z a–z 0–9 . _ -`; only with `at`, else `invalid_value`) so that `schedule.cancel` can withdraw it (see [Cancelling scheduled commands](#cancelling-scheduled-commands)).
- **Deck frame D**: every position the engine schedules is counted on the deck's own frame counter D: output frames since the deck's last load or seek, frozen while paused. An event at deck frame D takes effect at block `ceil(D / 64)` (the engine renders in 64-frame blocks), so tempo, loop and jump changes land on block boundaries.
- **`at {deck, beat}`** is resolved when the command is sent, at the deck's current tempo ratio, as if the tempo stayed constant until then (a later tempo change or ramp moves where the beat really falls; use `at {frame}` for exact times). If that deck is not playing, the beat never arrives and the command answers `invalid_value`; an empty deck answers `deck_empty`.
- **Sync**: `deck.sync` `tempo` matches the followed deck's effective bpm; `phase` also aligns the **beat fraction** only (not the bar: downbeats may differ). The followed deck is `to` if given; otherwise the lowest-numbered other deck that is playing, else the lowest-numbered other loaded deck; with none, `invalid_value`. Circular sync is `invalid_value`, as is a sync that needs a ratio outside 0.5–2. A follower tracks its leader's tempo changes and ramps. A manual `deck.tempo` on a deck turns its sync off.

## Messages, order, ack, idempotency

- Every command: `{ "v": 1, "seq": N, "client": "…", "at"?: …, "tag"?: "…", "cmd": "…", … }`. `seq` is a per-client counter. Every command receives exactly one `ack` (`seq`, `client`, `applied_frame`, optional `late`) or one `error` carrying the same `seq`, except a scheduled command that `schedule.cancel` withdraws before it fires: it gets `schedule.cancelled` instead of its ack. `deck.load` and `export.start` ack when accepted and finish with `deck.loaded` / `export.done` or an `error` with the same `seq` (or `export_id`).
- **Order**: commands of one client apply in `seq` order; between clients, in the order they reach the command thread. A command with `at` is ordered by its time, then by arrival.
- **Idempotent**: all absolute setters (`deck.tempo`, `deck.stem.gain`, `mixer.crossfader`, every `on` flag, `control.set` on non-relative controls) set a value, so replays and duplicates are harmless. **Not idempotent**: relative controls (`deck.jog`, `deck.seek` with `relative`, `deck.beatgrid.shift`, `deck.loop.move`, `deck.loop.resize`, `deck.beatgrid.tap`, `deck.beatgrid.scale`, triggers). Clients must not retry these on timeout.
- Rapid controller values (jog, faders) may be coalesced by the command thread: for an absolute control only the latest value in a callback period is applied; relative deltas are summed.
- Unknown `cmd` yields `unsupported_command`; an unparsable message yields `error` with `seq: null`.

## Versioning

`v` is the protocol **major** and is a constant in both schemas. The `hello` command (`protocol: {major, minor}`) is answered by the `hello` event (`engine_version`, `protocol`, `sample_rate`); a major mismatch answers `version_mismatch` and the engine ignores the client. Minor versions add commands, events, optional fields, error codes and controls; consumers ignore events and fields they do not know. Removing or changing the meaning of anything bumps `v`, together with a new schema `$id`. Today: **1.1**.

- **1.1** adds `tag` on scheduled commands, `schedule.cancel` and the `schedule.cancelled` event; a recording without `path` never replaces an existing file; and an `export.start` whose script lists a later `at.frame` before an earlier one is refused with `invalid_value` (1.0 silently applied it late).

## Commands

Parameters not listed are rejected. `deck` is 1–4, `stem` is `voice | drums | bass | rest`, a `position` is `{frame}`, `{beat}` or `{ms}`.

| `cmd` | Parameters |
| --- | --- |
| `hello` | `protocol` |
| `capabilities.query` | none; answered by the `capabilities` event |
| `output.configure` | optional `host`, `mode` (`exclusive \| shared \| asio`), `buffer_frames` 32–4096 (a request; the engine rounds and reports `granted_frames`), `sample_rate`, `sample_format` (exclusive only), `allow_fallback` (default true), `master` and `cue` `{device_id, channel_pair}` (`cue: null` disables cue); at least one |
| `output.calibrate` | `action`: `start \| cancel` (plays a click and expects it on a looped-back input; answered by `calibration.result`) |
| `deck.load` | `deck`, `track {plugin_id, track_id}`, `stems {track_hash, model_id}` (the [`engine-cache-ref`](../schemas/engine-cache-ref.schema.json) shape), `beat_grid {beats[], bpm, downbeat_index, beats_per_bar?}`, `start?`, `prepare?` |
| `deck.eject` | `deck` |
| `deck.play` / `deck.pause` | `deck` |
| `deck.cue` | `deck`, `action`: `press` (go to cue, preview while held) `\| release \| set` |
| `deck.seek` | `deck`, `to` (position), `relative?` (then `to` is a signed offset, e.g. `{beat: -4}`; absolute positions are never negative), `quantize?` |
| `deck.jog` / `deck.scratch` | `deck`, `delta`, `mode?` (`auto \| bend \| scratch \| search`) / `deck`, `on` (platter touched) |
| `deck.tempo` | `deck`, exactly one of `ratio` 0.5–2 or `bpm` 20–400, `ramp?` `{beats \| frames, curve?}` (`linear` default, or `smooth`) |
| `deck.keylock` / `deck.pitch` | `deck`, `on` / `deck`, `semitones` −12…12 |
| `deck.sync` | `deck`, `mode` (`off \| tempo \| phase`), `to?` (`master` or a deck) |
| `deck.beatgrid.shift` / `.set_bpm` / `.set_downbeat` / `.tap` / `.scale` / `.reset` | `deck`, `ms` / `bpm` / `position?` / – / `factor` 0.5 or 2 / – |
| `deck.loop.set` | `deck`, `beats` 0.0625–64, `start?`, `enable?`; also `.active` (`on`), `.resize` (`factor`), `.move` (`beats`), `.roll` (`beats`, `on`), `.clear` |
| `deck.hotcue.set` / `.trigger` / `.clear` | `deck`, `index` 1–16, `position?` / `action` (`press \| release`) / – |
| `deck.stem.gain` / `.kill` / `.solo` | `deck`, `stem`, `gain` 0–1.5 / `on` / `on` |
| `deck.fx.unit` / `.on` / `.mix` / `.param` | `deck`, `slot` 1–4, `unit` (id or `null`), `stems?` (parts the slot processes, default all) / `on` / `mix` 0–1 / `param` 1–8, `value` 0–1 |
| `deck.eq` / `deck.eq.kill` / `deck.filter` | `deck`, `band` (`low \| mid \| high`), `gain` 0–1.5 / `band`, `on` / `value` −1…1 |
| `mixer.crossfader` / `.curve` | `value` −1…1 / `curve` (`smooth \| sharp \| constant_power \| cut`) |
| `mixer.deck.gain` / `.fader` / `.xfade` | `deck`, `gain` 0–1.5 / `value` 0–1 / `side` (`left \| center \| right`) |
| `mixer.cue.route` / `.mix` / `.gain`, `mixer.master.gain` | `deck`, `on` / `value` 0–1 / `gain` 0–1.5 / `gain` 0–1.5 |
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
| `hello` | `engine_version`, `protocol`, `sample_rate` |
| `ack` | `seq`, `client`, `applied_frame`, `late?` |
| `error` | `seq` (or null), `client`, `code`, `message`, `deck?`, `export_id?` |
| `capabilities` | `devices[]`: `device_id`, `name`, `host`, `modes`, `min_frames`, `default_frames`, `supported_rates`, `exclusive_formats`, `channels`, `is_default` (the host's own ranges are wrong on WASAPI, so these come from the engine's probe) |
| `output.state` | `host`, `mode`, `master`, `cue`, `sample_rate`, `requested_frames`, `granted_frames`, `reported_latency_ms`, `measured_round_trip_ms` (null unless calibrated), `render_ahead_frames`, `load_lead_ms` (null before the first load), `fallback_from?` |
| `xrun` | `count`, `late_count`, `starved_count`, `worst_wake_ms` (totals since the stream opened) |
| `device.lost` / `device.changed` | `role` (`master \| cue`), `device_id`, `fallback_device_id` / `reason` (`user \| hotplug \| default_changed \| restored`) |
| `deck.loaded` | `seq`, `deck`, `track_hash`, `model_id`, `duration_frames`, `sample_rate`, `bpm`, `beats_per_bar`, `epoch`, `load_ms` |
| `deck.ready` | `seq`, `deck`, `epoch`, `start_frame`, `ahead_frames`, `prime_ms` |
| `deck.state` | `deck`, `epoch`, `loaded`, `playing`, `position_frame`, `beat`, `bar`, `step`, `bpm`, `tempo_ratio`, `pitch_semitones`, `keylock`, `sync`, `sync_locked`, `loop` (null or `{active, start_beat, end_beat}`) |
| `meter` | `master`, `cue`, `decks[]` of `{deck, peak, stems{voice,drums,bass,rest}}`; peaks are linear `[left, right]` since the last meter event |
| `control.changed` | `subscription` (the id), `snapshot` (true for the full values sent right after `state.subscribe`), `changes[]` of `{path, value}`; a change matching several subscriptions is sent once per subscription |
| `render.ahead` | `deck`, `ahead_frames`, `target_frames`, `state` (`ok \| low \| starved`) |
| `record.progress` | `state` (`recording \| stopped \| failed`), `path`, `frames`, `bytes` |
| `export.progress` / `export.done` | `export_id`, `fraction` / `export_id`, `path`, `frames` |
| `schedule.cancelled` | `seq`, `client`, `tag?` of a scheduled command that `schedule.cancel` withdrew |
| `calibration.result` | `round_trip_ms`, `round_trip_frames` |

Error codes: `bad_message`, `unsupported_command`, `version_mismatch`, `invalid_value`, `unknown_control`, `control_read_only`, `no_such_deck`, `deck_empty`, `deck_not_ready`, `unknown_subscription`, `too_many_subscriptions`, `stems_not_ready`, `stems_meta_invalid`, `device_not_found`, `device_busy`, `exclusive_unavailable`, `format_unsupported`, `buffer_unsupported`, `queue_full`, `scheduler_full`, `record_failed`, `export_failed`, `io_error`, `internal`.

## Loading from the stem cache

`deck.load` names a cache entry by `stems {track_hash, model_id}` and carries the beat grid. The engine resolves `<cache>/stems/<track_hash>/<model_id>/`, loads it only if `done` exists (`stems_not_ready` otherwise; it never waits for a running job), reads `meta.json` for `layout`, `files`, `sample_rate` and `duration_seconds` (`stems_meta_invalid` on mismatch), decodes on a worker, converts to the engine's f32 stereo-pair format and hands the deck over by `Arc` swap. It never writes into the cache. `deck.loaded` reports the loaded duration, `beats_per_bar`, epoch and `load_ms`. The engine never analyses audio: `mint_studio_mix::analysis::analyse` gives a `beat_grid` (`beats`, `bpm`, `downbeat_index`, `beats_per_bar`) in exactly this shape, with `trust`, `key`, `energy` and `sections` (in track beats) for automix.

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

- **Callback commands** (`deck.play`, `deck.pause`, `deck.stem.*`, `deck.fx.*`, `deck.eq*`, `deck.filter`, `mixer.*`): ack when they fire, so a withdrawn one never acks and the engine forgets the value it would have set (controls and `deck.state` read as before).
- **Deck-timeline commands** (`deck.tempo`, `deck.keylock`, `deck.pitch`, `deck.loop.*`): ack when accepted, with `applied_frame` the frame they are due at; a withdrawn one follows its ack with `schedule.cancelled`, and the tempo, keylock, pitch and sync it set read as before. Live, an event that a deck worker has already rendered into the ring ahead (up to about 85 ms, see below) has taken effect and is not withdrawn. The tempo of a deck that follows another by sync is withdrawn with the leader's command.
- A seek, load or eject of a deck already drops that deck's pending deck-timeline events, without `schedule.cancelled`.
- `match` may name another client: the ui can withdraw what automix scheduled. A match with nothing pending acks and sends nothing else. In an export script `schedule.cancel` has nothing to withdraw, since script commands run when the script reaches them.

### Recording

The caller chooses the file. `record.start` with `path` writes exactly there: a relative path is relative to the engine process's working directory, the directory must exist, and an existing file is replaced. Without `path` the engine writes `mint-studio-<unix seconds>.wav` into the `record.configure` `directory` (default `.`, the process's working directory), adding `-2`, `-3`, … so that it never replaces a file. Either way the file is a wav at the output sample rate with `bit_depth` (default 24); `flac` answers `format_unsupported`. A file that cannot be created answers `record_failed`, as does a `record.start` while recording. The `ack` comes when the audio thread starts feeding the recorder; the chosen path is in every `record.progress` (the first one at the next poll, then every second, and on `stopped` or `failed`). `at` is refused on `record.*`.

### Exporting

`export.start` renders `duration_frames` frames of a fresh offline engine at `sample_rate` into `path` (wav; `flac` answers `format_unsupported`; relative to the engine's working directory, replaced if present). The live decks and mixer are not used and not disturbed; only registered effect units are shared. The script runs in the order listed: each command with `at {frame}` applies exactly at that frame of the export, a command without `at` applies where the script has got to (after the previous one), and `at {deck, beat}` is resolved against the export's own decks as live. `at.frame` values must not decrease along the script (`invalid_value`); commands at or after `duration_frames` are not run. Because script commands run when reached, commands that refuse `at` live (`deck.load`, `deck.eject`, `deck.seek`, …) may carry `at.frame` here. A `deck.load` loads synchronously (with `prepare: true` its `deck.ready` is immediate). Any `error` from a script command aborts the export: the partial file is removed and the client gets `export_failed` with `export_id`.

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

### Not supported in v1

The v1 engine answers `unsupported_command` for: `deck.jog`, `deck.scratch`, all `deck.beatgrid.*`, `output.calibrate`, a quantized seek (`quantize: true`), `flac` for recording and export (`wav` only), and a `sample_rate` in `output.configure` that differs from the open stream. `at` is refused with `unsupported_command` on `hello`, `capabilities.query`, `output.*`, `deck.load`, `deck.eject`, `deck.cue`, `deck.seek`, `deck.sync`, `deck.hotcue.*`, `record.*`, `export.*`, `schedule.cancel` and `state.*` (outside an export script); it works on play/pause, tempo, loops, stem, fx, eq, filter and mixer commands. The schema still accepts these messages so the protocol stays stable; consumers must handle the error and not rely on them. Controls whose only command is unsupported (`deck.N.jog*`, `deck.N.beatgrid.*`) answer the same.

## Output backend rules (ADR 0003)

- **Windows** default is the engine's own WASAPI backend in **exclusive** mode at **256 frames** @ 48 kHz (5.3 ms); 128 is opt-in via `buffer_frames`. If exclusive fails (virtual cables, busy device, unsupported format) and `allow_fallback` is true, the engine falls back to **shared** (IAudioClient3 low-latency period where the driver exposes one, else the fixed 480-frame period) and `output.state.fallback_from` says why. With `allow_fallback: false` it answers `exclusive_unavailable`. `asio` is opt-in and only offered when a driver is present in `capabilities`.
- **macOS / Linux**: cpal (CoreAudio, JACK/ALSA, PipeWire) behind the same backend trait, 256 frames default; no latency is claimed until measured there. Never below 256 on virtual devices.
- The callback thread gets MMCSS "Pro Audio" (or the platform's real-time priority); `output.state` reports what was granted. The engine processes f32 stereo pairs and converts at the edge (exclusive devices may be i16/i24/i32).
- `granted_frames` and `reported_latency_ms` are what the driver reports; the acoustic round trip is `null` until `output.calibrate` runs with a loopback.
- A lost device emits `device.lost` and the engine moves the role to the default device if one exists (`fallback_device_id`) or silences it; when the device returns, `device.changed` with `restored`. A stream restart never changes the clock's frame count.

## Addressable controls (`mapping`)

Every control the [controller mapping](controller-mapping.md) needs is a **control path**: dot-separated, lowercase, placeholders expanded over `deck` 1–4, `stem` `voice|drums|bass|rest`, `band` `low|mid|high`, `slot` 1–4, `param` 1–8, `index` 1–16. Mappings write with `control.set` (or name the equivalent typed command) and read state for lights and displays by `state.subscribe` (one subscription per consumer, each with its own id); the engine answers each with a `control.changed` snapshot and then only changes. Types: `bool`; `float`/`enum` with the range or values shown; `trigger` (send `true`); `relative` (a signed delta in the unit; the mapping's encoder mode converts raw values first). Writes outside a range are rejected with `invalid_value`; `ro` controls reject writes with `control_read_only`. Load, output, record configuration, export and subscriptions are not controls (`deck.{deck}.ready` is the read-only state of a prepared load); mappings reach those commands by name. The machine-readable table is the catalog fixture; the two must not differ.

| Path | Type | Range / values | Default | Access | Command |
| --- | --- | --- | --- | --- | --- |
| `deck.{deck}.play` | bool | false\|true | – | rw | `deck.play`, `deck.pause` |
| `deck.{deck}.cue` | bool | false\|true | – | rw | `deck.cue` |
| `deck.{deck}.cue.set` | trigger | – | – | wo | `deck.cue` |
| `deck.{deck}.seek.beats` | relative (beats) | – | – | wo | `deck.seek` |
| `deck.{deck}.jog` | relative (ticks) | – | – | wo | `deck.jog` |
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
| `deck.{deck}.xfade` | enum | left\|center\|right | center | rw | `mixer.deck.xfade` |
| `deck.{deck}.pfl` | bool | false\|true | false | rw | `mixer.cue.route` |
| `deck.{deck}.loaded` | bool | false\|true | – | ro | – |
| `deck.{deck}.ready` | bool | false\|true | – | ro | – |
| `deck.{deck}.bpm` | float | 20…400 | – | ro | – |
| `deck.{deck}.position` | float | 0…1 | – | ro | – |
| `deck.{deck}.beat.phase` | float | 0…1 | – | ro | – |
| `deck.{deck}.level` | float | 0…4 | – | ro | – |
| `mixer.crossfader` | float | −1…1 | 0 | rw | `mixer.crossfader` |
| `mixer.crossfader.curve` | enum | smooth\|sharp\|constant_power\|cut | constant_power | rw | `mixer.crossfader.curve` |
| `mixer.master.gain` | float | 0…1.5 | 1 | rw | `mixer.master.gain` |
| `mixer.cue.gain` | float | 0…1.5 | 1 | rw | `mixer.cue.gain` |
| `mixer.cue.mix` | float | 0…1 | 0.5 | rw | `mixer.cue.mix` |
| `mixer.master.level` | float | 0…4 | – | ro | – |
| `mixer.cue.level` | float | 0…4 | – | ro | – |
| `record.active` | bool | false\|true | false | rw | `record.start`, `record.stop` |

## Open questions

ASIO (no driver was available to test), CoreAudio, JACK and PipeWire buffer behaviour, and the acoustic round trip are unmeasured ([report](../spikes/audio/REPORT.md)). Effect-unit discovery and parameter naming for `deck.fx.unit` follow the effect extension point once its contract exists.
