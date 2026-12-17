# Automix

Contract owner: `automix`. Status: **Contract v1 (reviewed: no)**. Schemas: [`automix-request`](../schemas/automix-request.schema.json), [`automix-arrangement`](../schemas/automix-arrangement.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`. Validate with `node scripts/contracts/check.mjs automix`. Consumes the [engine protocol](engine-protocol.md) (`at`, `script[]`, `export.start`); vocabulary in the [glossary](glossary.md).

Automix orders songs and arranges them: who plays which stem when, and how one song goes into the next. It is a **pure function**: analyzed tracks in, an arrangement out, no I/O, no clock, no engine. The engine plays the arrangement; the UI shows and edits it. Automix never changes the user's library or playlists.

Two steps, from Mint's `mix-rs` (reference only: `order.rs`, `arrange.rs`, transition parts of `mash.rs`):

1. **Order**: from tempo, key, energy and whether one song's voice fits over another's band, find the order with the lowest total gap, shaped by `vibe`. Tracks with stems are preferred.
2. **Arrange**: place songs on one tempo map, pick the stems of each (`parts`), and a transition between neighbours (`swap`, `tease`, `drop`, `fade`, plus `cut`).

> **Open prerequisite: licensing.** Porting Mint's algorithms into `crates/automix` needs an ADR recording the source files, their license and the attribution, as the project rules require. This contract copies no Mint code; the crate is not started until that ADR is accepted.

## Data flow

```
tracks (+ stems state) + options + seed + [base arrangement]
        │  automix::plan (pure)
        ▼
arrangement ── edit by hand ──▶ revision n+1 (locked items) ──▶ request.base (re-run)
        │  automix::compile (pure)
        ▼
engine commands with `at`   (live: a rolling window; export: export.start script[])
```

## Request (`automix-request`)

`{ schema_version: 1, seed, options, tracks[], base? }`.

- `seed`: integer 0…2⁵³−1 (safe in JSON/JS).
- `options`: `vibe` (`smooth | build | party | wind`), `bold` (`subtle | club | wild`), `stay` (`short | medium | long`), `size?` (songs wanted, default all usable), `lead` (first track stays first), `max_decks` 2–4, `load_lead_ms?` (planning assumption, default 3000).
- `tracks[]` (built by the Rust core from source plugins, analysis and the stem cache): `track {plugin_id, track_id}`, `track_hash` (a [`engine-cache-ref`](../schemas/engine-cache-ref.schema.json) `trackHash`: 64 lowercase hex), `duration_seconds`, `bpm`, `beats[]` (seconds; the engine beat grid), `downbeat_index`, `beats_per_bar`, `key` (`{tonic 0–11, mode}` or `null`; unknown key means no tune-over-tune transition), `energy` 0–1, `stems {state: ready|pending|absent, model_id}` (`model_id`, an `engine-cache-ref` `modelId`, required when `ready`), `sections[]` (`start_beat`, `end_beat` in **track beats**, `kind`, optional `energy`, `has_voice`). Optional `title`, `artist` for scene titles.
- `base?`: the arrangement being re-run (see Manual edits).

The beat grid is the analysis's (the engine's grid); automix reads it and never produces or adjusts one. Beats are **track beats**: float beats counted from the grid's first beat, exactly the engine's `beat` in `deck.state`.

## Arrangement (`automix-arrangement`)

Positions are **mix beats** on one axis, except `start_beat` (track beats). Fields: `id`, `revision`, `parent_revision?`, `seed`, `options` (copied from the request so a re-run is reproducible), `beats_per_bar`, `tempo[]`, `total_beats`, `songs[]`, `lanes[]`, `parts[]`, `transitions[]`, `scenes[]`, `excluded[]`, `diagnostics[]`.

| Part | Meaning |
| --- | --- |
| `tempo[]` | The mix tempo map `{beat, bpm, ramp_beats?}`, first point at beat 0; each point is one `deck.tempo` command. Without `ramp_beats` the tempo steps; with it the tempo glides **linearly in time** to `bpm` over `ramp_beats` counted at the tempo the ramp starts from, exactly the engine's `deck.tempo` `ramp {beats}`. A ramp must end before the next point. The `smooth` curve is not used in v1. |
| `songs[]` | One per placement: `track`, `track_hash`, `model_id`, `at_beat` (mix beat where `start_beat` lands), `start_beat` (track beat), `beats` (how long it holds a deck), `counting` (0.5, 1 or 2 track beats per mix beat), `shift_semitones`, `locked`, `origin`. Track beat = `start_beat + (mix_beat − at_beat) × counting`. |
| `lanes[]` | One stem of one song: `id`, `song`, `stem` (`voice|drums|bass|rest`). |
| `parts[]` | A stretch of a lane that plays: `lane`, `at_beat` (mix), `beats`, `gain` 0–1.5, `rise`/`fall` (mix beats to come in and go out), `muted`, `locked`, `origin`. **A part has no read position of its own**: the four stems of a deck share one playhead, so a part plays the track beat given by its song's equation and cannot seek. It must lie inside its song's `[at_beat, at_beat + beats]` (`validate` reports `part_outside_song` as an error; the schema rejects a `from_beat`). A lane's loudness shape is the union of its parts, derived by the UI, not stored. |
| `transitions[]` | `kind` (`swap | tease | drop | fade | cut`), `from_song`, `to_song`, `at_beat`, `beats`, `locked`, `origin`. Descriptive and editable; the audible effect is already in `parts` and `tempo`, so the engine mapping never reads the kind. |
| `scenes[]` | `{at_beat, title, song}` for the arrangement view. |
| `excluded[]` | Tracks the user removed; never re-added. |
| `diagnostics[]` | `code` (`stems_missing`, `lock_conflict`, `no_fit`, `tempo_far`, `key_far`, `grid_unreliable`, `tempo_out_of_range`, `load_lead_short`, `decks_exceeded`, `part_outside_song`, `invalid_arrangement`), `severity` (`info|warning|error`; an error makes the arrangement unplayable and `compile` refuses it), `message`, optional `ref`/`track`. If an arrangement can be made it is; problems are diagnostics, not failures. |

Ids match `^[a-z0-9][a-z0-9_-]{0,39}$` and are stable across revisions: a re-run reuses the id of the same song, part or transition.

## Manual edits and locks

The UI edits the arrangement document directly (move or trim a song, change a transition kind, mute a lane, add or delete a song) and saves it as a **new revision** (`revision = n+1`, `parent_revision = n`). The old revision keeps playing until the new one is compiled and handed over.

1. Any item the user touches gets `origin: "user"` and `locked: true`. Deleting a song adds its track to `excluded[]`.
2. **A re-run keeps locked items exactly as they are** (every field). Unlocked songs, parts and transitions may change, move, appear or vanish; the order of locked songs is kept.
3. Locked items are absolute: their mix beats do not move. Unlocked material is planned in the gaps between them (its `beats` may stretch or shrink). If a gap cannot be filled well, the unlocked song is dropped and a `lock_conflict` or `no_fit` diagnostic says why. A locked item is never dropped or altered to make room.
4. A locked part or transition **pins its song(s)**: those songs must be `locked` too (the UI sets it; `automix::validate` rejects the revision otherwise). A transition's two songs must be adjacent on the timeline.
5. Unlocking an item makes it automatic again on the next re-run.
6. Without `base` nothing is locked and the result is `revision: 1`.

## Determinism

`plan(request)` returns the same arrangement, byte for byte after canonical JSON serialisation (schema key order, shortest round-trip floats), on every platform. The implementation must:

- take randomness only from a PRNG seeded by `seed` (one fixed algorithm in the crate, e.g. ChaCha8) consumed in a fixed order; break ties by input track order, then `track_id`;
- use no wall clock, no thread-order-dependent result, no `HashMap` iteration, no environment, no I/O;
- use only `+ − × ÷ sqrt` and the `libm` crate for `ln/exp` (never the platform libm, no fused multiply-add), so Windows, macOS and Linux agree;
- derive `revision` and ids from `base` and item order, never from time.

Different seeds give different but equally valid arrangements; the UI offers "another take" with a new seed.

## Mapping to engine commands

The arrangement is deck-independent. `automix::compile(arrangement, tracks, CompileOptions { sample_rate, mode, load_lead_ms, margin_ms })` allocates decks, and returns `Vec<ScheduledCommand>` (`{ at, command }`; `command` is an [engine command](../schemas/engine-command.schema.json) with `client: "automix"`, `seq` assigned by the sender). It emits only commands the protocol has; automix has no command of its own. `load_lead_ms` is `output.state.load_lead_ms` (default 3000 before the first measurement) and `margin_ms` defaults to 1000.

**Deck allocation** is by interval availability, not round-robin. Song `i` needs a deck from `load_at(i) = frame(at_beat) − (load_lead_ms + margin_ms) × rate / 1000` (frames) to `frame(at_beat + beats)`, when it is paused and ejected. Songs are taken in start order and each gets the lowest-numbered deck among `1..max_decks` free for its whole interval. If none is free, the arrangement gets a `decks_exceeded` **error** diagnostic naming the song. The first song is exempt from the lead rule (it starts when its deck is ready).

**Loading**: `deck.load` with `prepare: true`, `start: {beat: start_beat}`, `stems {track_hash, model_id}`, `track`, and `beat_grid` from the request track, sent at `load_at(i)` (live: when the previous song on the deck has ended and at least that far ahead). The player waits for the deck's `deck.ready` before the song's `deck.play`; a play `at` that fires before ready is rejected by the engine (`deck_not_ready`). If a song cannot be given `load_lead_ms + margin_ms` before its start (for example a short previous song on a full deck set, or a song at beat 0 that is not first), `validate` reports `load_lead_short` as an **error**. Both are re-checked at compile time with the engine's measured value, so an arrangement valid under the default 3 s can become an error when the machine is slower; the UI then shows the diagnostic.

Per song, on its deck `D`:

| Arrangement | Commands |
| --- | --- |
| song | `deck.load` as above; then `deck.keylock` on, `deck.pitch` (`shift_semitones`), and `deck.tempo { bpm }` to the mix bpm at the song's start times `counting`, all while paused. Then `deck.play`. For the **first song** these setup commands (load, keylock, pitch, tempo, play) carry **no `at`**: they apply when sent and `play` follows `deck.ready`; the first song's own `at_beat` is 0 and mix frame 0 is that `play`. |
| song start | Live: `at: { deck: P, beat: B }` where `P` is the deck audible at that moment and `B` its track beat at mix beat `at_beat` (the first song plays when ready). Export: `at: { frame }`. |
| `tempo[]` | One `deck.tempo` per point on every playing deck, `bpm` = point bpm × `counting` of that deck's song, with `ramp: { beats }` when `ramp_beats` is set (`ramp.beats` is in that deck's track beats, so `ramp_beats × counting`), `at` the point's beat. A song starting inside a ramp gets the current value from `Clock::bpm_at`, then a ramp to `ramp_left.to` over the frames left (`ramp {frames}`). No per-beat set-points: the engine computes the glide from its frame counter, so live and export match. |
| part | `deck.stem.gain` set-points on its deck and stem, one per step (a step is a quarter beat): `0` before `at_beat`, up to `gain` over `rise`, back to `0` over `fall` after `at_beat + beats`. A `muted` part emits nothing; a stem with no part at some time is held at `0`. |
| song end | `deck.pause` then `deck.eject` at `at_beat + beats`. |

**Tempo limits**: for every song and every tempo point (and ramp end) the compiled `bpm = mix_bpm × counting` must be within the engine's 20–400, and the ratio to the track's own `bpm` within 0.5–2. Otherwise `validate` reports `tempo_out_of_range` as an **error** naming the song (only for tempo values: structural tempo-map faults are `invalid_arrangement`). `plan` avoids such placements by choosing `counting` and the mix bpm; a manual edit can still produce one.

**Clock.** `automix::Clock` maps mix beats to engine frames by the engine's own tempo rule ([Tempo ramps](engine-protocol.md)), so the UI axis, live scheduling and export agree. A virtual deck counts 64-frame blocks. A tempo point whose beat is reached at frame `D` applies at block `ceil(D/64)` and cuts a ramp still under way. A ramp of `r` mix beats to bpm `t` is `L = max(1, round(r × 60 × rate / t))` frames long (the engine's `beats × 60 × rate / (bpm × tempo)`, since a deck's grid bpm times its target ratio is `t × counting` and its ramp beats are `r × counting`). The tempo of ramp step `s` is `from + (to − from) × min(1, (64·s + 32) / L)`, exactly `to` once `64·s ≥ L`; only the `linear` curve is used. It is not `60·r/b0` seconds: the length depends on the target, not the start tempo. `Clock::new(tempo, sample_rate)` builds it; `frame(beat)` is the engine frame of a mix beat (rounded), `seconds(beat)` is the same unrounded over the rate, `beat_at_frame(frame)` and `beat(seconds)` invert it, `bpm_at(beat)` is the tempo of the block, and `ramp_left(beat)` gives the ramp still gliding at a beat (`to`, frames left), which `compile` uses for a song that starts inside a ramp. Every other time in this document is `Clock::frame` of a mix beat; nothing converts with a bare rate.

- **Live**: `at {deck, beat}`. The sender keeps a rolling window of at most 128 pending scheduled commands so the engine's 256-entry scheduler is never exceeded (`scheduler_full`), refilling as decks advance. On `late: true` it reports and does not retry (setters are idempotent, `deck.play` is not).
- **No silent gaps**: Live `compile` walks `[0, total_beats]` and, if some stretch has no song playing (a gap between songs, or `total_beats` beyond the last song), refuses with a `no_fit` **error** instead of waiting in silence; `plan` never leaves one. Export renders what the arrangement says but `validate` reports the same gap.
- **Export**: `compile` returns commands only; the **caller assembles `export.start`** (`export_id`, `path`, `format`, `sample_rate`, `bit_depth`) with `duration_frames = clock.frame(total_beats)` and a `script[]` where every command has `at {frame}` from `Clock::frame` (the no-`at` first-song setup becomes frame 0) and `duration_frames = clock.frame(total_beats)`; rendered offline on the same code path, so it matches what was heard.

## Rust API (crate `automix`, package `mint-studio-automix`)

Pure and synchronous; `Send + Sync` data types that serialize to the schemas with `serde`; no I/O, no async, no global state; depends on the engine only for protocol types.

```rust
pub struct Request { /* automix-request */ }
pub struct Arrangement { /* automix-arrangement */ }
pub struct Clock { /* tempo map + sample rate <-> mix beats / engine frames */ }

pub fn plan(request: &Request) -> Result<Arrangement, Error>;          // order + arrange, honours request.base
pub fn validate(a: &Arrangement, tracks: &[Track], o: &CompileOptions) -> Vec<Diagnostic>; // part_outside_song, tempo_out_of_range, load_lead_short, decks_exceeded, no_fit, invalid_arrangement
pub fn compile(a: &Arrangement, tracks: &[Track], o: &CompileOptions) -> Result<Vec<ScheduledCommand>, Error>;
impl Clock {
    pub fn new(tempo: &[TempoPoint], sample_rate: u32) -> Clock;
    pub fn frame(&self, beat: f64) -> u64;               // engine frame of a mix beat
    pub fn seconds(&self, beat: f64) -> f64;
    pub fn beat_at_frame(&self, frame: f64) -> f64;
    pub fn beat(&self, seconds: f64) -> f64;
    pub fn bpm_at(&self, beat: f64) -> f64;
    pub fn ramp_left(&self, beat: f64) -> Option<RampLeft>; // { to, frames } of a ramp still gliding
}
```

`Error` is only for unusable input: schema violation, a `base` that breaks the lock-pinning or id rules, an arrangement `compile` refuses because it carries an error diagnostic, a locked song whose stems are not `ready`, no usable track. Anything softer is a diagnostic.

**`invalid_arrangement`** (error) is the code for structural faults that are not about locks or tempo values: dangling references (a lane naming a missing song, a part a missing lane, a transition or scene a missing song), duplicate ids, a transition whose songs are not adjacent on the timeline, a song or part outside `[0, total_beats]`, and an invalid tempo map (first point not at beat 0, beats not strictly increasing, a ramp running into the next point). `ref` names the offending id. `lock_conflict` is only for a lock that cannot be honoured (a locked part whose song is unlocked, locked items that overlap), and `tempo_out_of_range` only for bpm or ratio limits. Nothing panics on bad input. Tests: a golden arrangement per fixture, `plan` twice equal, seeds differing, every locked item preserved.

## Key rules

1. Pure and seeded: same request, same arrangement, on every platform.
2. Locked items survive a re-run unchanged; unlocked ones adapt around them; a lock is never dropped for room.
3. Every edit is a new revision; the old one plays until the new one is ready.
4. Only tracks with `stems.state = ready` are placed; the rest become `stems_missing` diagnostics. Parts never seek: they follow their song's playhead.
5. One mix beat axis and one tempo map; engine `at` and export frames are derived by `Clock`, never stored.

## Needs from other domains

- **engine**: nothing new. Relies on `deck.load` `prepare`/`start {beat}`, `deck.ready`, `output.state.load_lead_ms`, `deck.tempo` `ramp {beats}` (linear), `at {deck, beat}` in track beats and `at {frame}`, `export.start script[]`, `deck.stem.gain`, `deck.pitch`, and the 256-entry scheduler. To confirm: the engine's ramp-beats-to-frames rounding, which `Clock` must mirror. Optional later: a ramp on stem gain.
- **ui**: edits the arrangement with the lock rules, calls `plan` with `base` to re-run, shows `diagnostics`, draws lanes, parts and scenes with `Clock`, and sends `stems_missing` tracks to the stems flow.
- **stems / sources / plugin-host**: supply beat grid, key, energy, sections and stem state for the request. No contract yet produces `key`, `energy` or `sections`; the analysis owner is to be decided.
