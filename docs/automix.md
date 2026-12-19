# Automix

Contract owner: `automix`. Status: **Contract v1.2 (reviewed: no)**: v1 plus suggestions and transition preview (ADR 0007, additive), and full-mix songs (1.2, additive: a song whose stems are not split plays its full mix on a mix-only deck). Schemas: [`automix-request`](../schemas/automix-request.schema.json), [`automix-arrangement`](../schemas/automix-arrangement.schema.json), [`automix-suggest-request`](../schemas/automix-suggest-request.schema.json), [`automix-suggestions`](../schemas/automix-suggestions.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`. Validate with `node scripts/contracts/check.mjs automix`. Consumes the [engine protocol](engine-protocol.md) (`at`, `script[]`, `export.start`) and the [analysis result](analysis.md) (track facts); vocabulary in the [glossary](glossary.md).

Automix orders songs and arranges them: who plays which stem when, and how one song goes into the next. It also ranks what could come next (**suggest**) for the Studio and Booth library browser and the CLI. Every entry point is a **pure function**: analyzed tracks in, an arrangement or a ranking out, no I/O, no clock, no engine. The engine plays the arrangement; the UI shows and edits it. Automix never changes the user's library or playlists.

Two steps, from Mint's `mix-rs` (reference only: `order.rs`, `arrange.rs`, transition parts of `mash.rs`):

1. **Order**: from tempo, key, energy and whether one song's voice fits over another's band, find the order with the lowest total gap, shaped by `vibe`. Tracks with stems are preferred.
2. **Arrange**: place songs on one tempo map, pick the stems of each (`parts`), and a transition between neighbours (`swap`, `tease`, `drop`, `fade`, plus `cut`).

> **Porting.** `crates/automix` implements this contract; the Mint code it ports is recorded in [ADR 0005](adr/0005-mint-code-reuse.md) and file by file in [`crates/automix/PORTING.md`](../crates/automix/PORTING.md). ADR 0005's licence condition is still open with the user (ADR 0007, Risks).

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
- `options`: `vibe` (`smooth | build | party | wind`), `bold` (`subtle | club | wild`), `stay` (`short | medium | long`: the bars of each song between its landing and the next change, from `arrange::find_landing`: `short` 8 bars; `medium` the room after the landing, at most 24 bars, landing on one of its first four sung pieces when one leaves 24; `long` four fifths of the room in whole 4-bar phrases, 8 to 88 bars, landing in the best-scoring bed), `size?` (songs wanted, default all usable), `lead` (first track stays first), `max_decks` 2–4, `load_lead_ms?` (planning assumption, default 3000).
- `tracks[]` (built by the Rust core from the library, the [analysis result](analysis.md) and the stem cache; `bpm`, `beats`, `downbeat_index`, `beats_per_bar`, `key`, `energy` and `sections[]` are copied from the analysis result unchanged): `track {plugin_id, track_id}`, `track_hash` (a [`engine-cache-ref`](../schemas/engine-cache-ref.schema.json) `trackHash`: 64 lowercase hex), `duration_seconds`, `bpm`, `beats[]` (seconds; the engine beat grid), `downbeat_index`, `beats_per_bar`, `key` (`{tonic 0–11, mode}` or `null`; unknown key means no tune-over-tune transition), `energy` 0–1, `stems {state: ready|pending|absent, model_id}` (`model_id`, an `engine-cache-ref` `modelId`, required when `ready`; a track whose stems are not `ready` is placed as a [full-mix song](#full-mix-songs)), `sections[]` (`start_beat`, `end_beat` in **track beats**, `kind` (`intro|verse|build|chorus|drop|break|bridge|outro|other`), optional `energy`, optional `has_voice`; a stretch whose section has no `has_voice` counts as 0.6 sung, as a track without sections does). Optional `title`, `artist` for scene titles. From an analysis section: `start_beat` as is, `end_beat = start_beat + beats`, `kind`, `energy`, `has_voice` copied. `build` scores as `verse` when windows are picked.
- `base?`: the arrangement being re-run (see Manual edits).
- `preview?`: plan only the change between two tracks (see Transition preview). Excludes `base` (the schema refuses both).

The beat grid is the analysis's (the engine's grid); automix reads it and never produces or adjusts one. Beats are **track beats**: float beats counted from the grid's first beat, exactly the engine's `beat` in `deck.state`.

## Arrangement (`automix-arrangement`)

Positions are **mix beats** on one axis, except `start_beat` (track beats). Fields: `id`, `revision`, `parent_revision?`, `seed`, `options` (copied from the request so a re-run is reproducible), `beats_per_bar`, `tempo[]`, `total_beats`, `songs[]`, `lanes[]`, `parts[]`, `transitions[]`, `scenes[]`, `excluded[]`, `diagnostics[]`, and `preview: true` only on a transition preview.

| Part | Meaning |
| --- | --- |
| `tempo[]` | The mix tempo map `{beat, bpm, ramp_beats?}`, first point at beat 0; each point is one `deck.tempo` command. Without `ramp_beats` the tempo steps; with it the tempo glides **linearly in time** to `bpm` over `ramp_beats` counted at the tempo the ramp starts from, exactly the engine's `deck.tempo` `ramp {beats}`. A ramp must end before the next point. The `smooth` curve is not used in v1. |
| `songs[]` | One per placement: `track`, `track_hash`, `model_id` (absent on a [full-mix song](#full-mix-songs)), `at_beat` (mix beat where `start_beat` lands), `start_beat` (track beat), `beats` (how long it holds a deck), `counting` (0.5, 1 or 2 track beats per mix beat), `shift_semitones`, `locked`, `origin`. Track beat = `start_beat + (mix_beat − at_beat) × counting`. |
| `lanes[]` | One stem of one song: `id`, `song`, `stem` (`voice|drums|bass|rest`). A full-mix song has only a `rest` lane (any other is `invalid_arrangement`). |
| `parts[]` | A stretch of a lane that plays: `lane`, `at_beat` (mix), `beats`, `gain` 0–1.5, `rise`/`fall` (mix beats to come in and go out), `muted`, `locked`, `origin`. **A part has no read position of its own**: the four stems of a deck share one playhead, so a part plays the track beat given by its song's equation and cannot seek. It must lie inside its song's `[at_beat, at_beat + beats]` (`validate` reports `part_outside_song` as an error; the schema rejects a `from_beat`). A lane's loudness shape is the union of its parts, derived by the UI, not stored. |
| `transitions[]` | `kind` (`swap | tease | drop | fade | cut`), `from_song`, `to_song`, `at_beat`, `beats` (0 for `cut`), `locked`, `origin`. Descriptive and editable; the audible effect is already in `parts` and `tempo`, so the engine mapping never reads the kind. |
| `scenes[]` | `{at_beat, title, song}` for the arrangement view. |
| `excluded[]` | Tracks the user removed; never re-added. |
| `diagnostics[]` | `code` (`stems_missing`, `lock_conflict`, `no_fit`, `tempo_far`, `key_far`, `grid_unreliable`, `tempo_out_of_range`, `load_lead_short`, `decks_exceeded`, `part_outside_song`, `invalid_arrangement`), `severity` (`info|warning|error`; an error makes the arrangement unplayable and `compile` refuses it), `message`, optional `ref`/`track`. If an arrangement can be made it is; problems are diagnostics, not failures. |

Ids match `^[a-z0-9][a-z0-9_-]{0,39}$` and are stable across revisions: a re-run reuses the id of the same song, part or transition.

## Suggestions (`automix-suggest-request` → `automix-suggestions`)

`suggest(request)` ranks candidates to follow the outgoing track. Pure, no seed, no jitter: same request, same output byte for byte (the Determinism rules below apply). It never places a song and never reads beat times.

### Request

`{ schema_version: 1, current[], candidates[], options }`.

| Field | Meaning |
| --- | --- |
| `current[]` | 1–4 entries `{facts, shift_semitones, beat?}` in the order played; the **last** is the outgoing track `O` every suggestion is scored against. `shift_semitones` is its deck.pitch now. `beat` (track beat now) is read on `O` only. Earlier entries are never suggested and count for the artist repeat. |
| `candidates[]` | 1–20000 `facts`: `track`, `track_hash`, `title?`, `artist?`, `duration_seconds`, `bpm`, `downbeat_index`, `beats_per_bar`, `key`, `energy`, `stems`, `sections[]`, the same fields and meaning as a request track without `beats`. |
| `options.limit` | 1–200 suggestions returned. |
| `options.direction` | `any`, `keep`, `up`, `down`: where the energy should go. |
| `options.bold` | `subtle`, `club`, `wild`, as the arrangement option. |
| `options.max_shift_semitones` | 0–2; how far a candidate may be pitched (keylock on). |
| `options.require_stems` | Leave out candidates whose stems are not `ready`. |
| `options.master_bpm?` | The master clock tempo now; absent: `O.bpm`. Call it `M`. |

A track's length in beats is `L = floor(duration_seconds × bpm / 60)`; its first bar `f = downbeat_index mod beats_per_bar`; `bpb = beats_per_bar`. Sung shares and section energies are `facts::voice_share` and `facts::energy_between` (no sections: sung share 0.6).

**Skipped** (in input order, not ranked): `current` (same `track` or `track_hash` as an entry of `current[]`), `duplicate` (same `track_hash` as an earlier candidate), `stems_missing` (`require_stems` and stems not `ready`).

### Parts

Every part is a **gap**, 0 fits perfectly, 1 not at all. `ln` is `libm::log`.

| Part | Rule |
| --- | --- |
| `counting` | `tune::counting(M, bpm)`: 0.5, 1 or 2 track beats per mix beat, whichever puts the candidate nearest its own tempo. |
| `tempo` | `r = M × counting / bpm`. `min(1, max(0, abs(ln r) − 0.02) / 0.16 + (counting ≠ 1 ? 0.2 : 0))` (`order::gap` speed). `tempo.change_percent = (r − 1) × 100`, rounded to 0.1. |
| `shift_semitones` | Unknown key on either side: 0. Else the `s` in `−max…max` maximising `tune::agree(O.key, O.shift, key, s) − 0.06 × abs(s)`; ties: smaller `abs(s)`, then the negative one. |
| `key` | Unknown key on either side: 0.5. Else `clamp((1 − A − 0.15) / 0.6, 0, 1)` with `A` the maximised value above (`tune::key_gap`). With `direction: up` and relation `energy_boost`, `min(that, 0.2)`. |
| `energy` | `Δ = energy − O.energy` (track energies). `any`: `min(1, abs(force(c) − force(O)) / 0.35)` (`order::gap` force, both at `M`: the candidate's energy at the tempo it will play, not its own bpm, so a half-time candidate pays only the tempo part's counting cost). `keep`: `min(1, abs(Δ) / 0.25)`. `up`: 0 for `Δ` in [0.05, 0.3], `min(1, (0.05 − Δ) / 0.25)` below, `min(1, (Δ − 0.3) / 0.3)` above. `down`: `up` with `−Δ`. |
| `vocal` | `so` = sung share of `O` over `[O.beat, L)` (`beat` absent: `[max(0, L − 16·bpb), L)`); `si` = sung share of the candidate over `[f, f + 16·bpb)`. `fit` = `A` (unknown key: 0.3). `vocal = min(1, so/0.5) × min(1, si/0.5) × (0.5 + 0.5 × (1 − fit))`: two singers together clash at least half, in clashing keys fully. Reported as `vocal.outgoing_sung`, `vocal.incoming_sung`. |
| `artist` | 1 when the candidate's `artist` equals (exactly, both present) the artist of any `current[]` entry, else 0. |

**Score** = `1 − min(1, max(0.35·tempo + 0.30·key + 0.20·energy + 0.15·vocal + 0.1·artist, 0.8·tempo, 0.6·key))`: one terrible part dominates, as in `order::Gap::all`. Ranking: unrounded score descending, then input order. `score`, the parts and `energy.delta` are rounded to 3 decimals half away from zero for output only.

### Key relation and Camelot move

Computed after both shifts (`O.key + O.shift`, `key + s`). Camelot number of a key: `((m × 7) mod 12 + 7) mod 12 + 1` with `m` the tonic (major) or tonic + 3 (minor); letter `B` major, `A` minor (C major `8B`, A minor `8A`). `move` = steps from `from_camelot` to `to_camelot` the short way round, −5…+6.

| `relation` | Rule |
| --- | --- |
| `same` | Same number and letter. |
| `relative` | Same number, other letter. |
| `adjacent` | `move` ±1, same letter. |
| `diagonal` | `move` ±1, other letter. |
| `energy_boost` | `move` +2 (a whole tone up) or −5 (+7, a semitone up), same letter. |
| `far` | Anything else. |
| `unknown` | Either key null; no Camelot fields. |

### Transition kind and reason

Candidate kinds, scored without jitter or "same as before" (`arrange::ranked` with luck 0): `far = order::gap(O, c).all()`, `fit = A`, `sung` = whole-track sung shares, `strained = abs(ln r) > 0.13`, `bolder = 0.1` when `wild`.

| Kind | Allowed when | Score |
| --- | --- | --- |
| `drop` | stems ready on both | `0.35 − 0.5·far + bolder` |
| `fade` | always | `1.1·far + (subtle ? 0.2 : 0)` |
| `swap` | stems ready on both, keys known, `O` sung > 0.35, `fit > 0.35`, `far < 0.6` | `fit − 0.5·far` |
| `tease` | stems ready on both, keys known, candidate sung > 0.35, `fit > 0.15`, not `subtle`, not `strained` | `fit + 0.25 − 0.5·far + bolder` |

The highest wins (ties: drop, fade, swap, tease). `cut` wins instead when `tempo = 1` (too far to blend). Without stems on either side `fade` is a plain volume fade: a full-mix song's one lane rises, or falls, over the whole change. `bars`: cut 0, swap and drop 4, tease and fade 8.

`reason` is one English line, at most 120 characters: `<Kind> over <bars> bars: <why>; <key>, <tempo>, <energy>.` (cut: `Cut on the downbeat: <why>; …`).

| Slot | Text |
| --- | --- |
| why | swap `its band under your singer`; tease `its singer over your band`; drop `in on the drop`; fade `a long blend` (no stems: `stems not split`); cut `too far apart in tempo` |
| key | same `same key`; relative `relative key`; adjacent `one step <up/down> the wheel`; diagonal `one step across the wheel`; energy_boost `energy boost <+2/+7>`; far `keys clash`; unknown `key unknown`. A nonzero shift appends ` pitched <+s/−s>`. |
| tempo | `abs(change_percent) < 0.05`: `same tempo`; else `<p>% faster/slower`; counting ≠ 1 appends `, counted half-time` (0.5) or `, counted double-time` (2). |
| energy | `abs(Δ) < 0.05`: `energy level`; else `energy up` / `energy down`. |

Truncated at 120 characters on a word boundary, never mid-word.

## Transition preview

A request with `preview {from, to, kind?, from_beat?, to_beat?, shift_semitones?, master_bpm?, lead_bars, tail_bars}` plans only the change from `from` into `to`, for the Studio set planner and the Booth pre-listen. Rules:

1. `tracks[]` must be exactly `from` then `to`, both with stems `ready` and a reliable grid; anything else is `Error::Preview`. `options.size`, `vibe`, `lead`, `stay` are ignored; `bold`, `max_decks` (≥ 2) and `load_lead_ms` apply. `seed` is used as in `plan`.
2. `kind`, `shift_semitones` absent: what `suggest` gives for `current = [{from, shift 0}]`, `candidates = [to]`, same `bold`, `master_bpm` and `max_shift_semitones 2`, so the preview plays what the suggestion said. A given `kind` is honoured even where `suggest` would not allow it (stems are ready by rule 1); unknown keys or poor fit add `key_far`/`tempo_far` warnings as in `plan`.
3. Mix tempo: `master_bpm` (absent: `from.bpm`) while `from` plays; `to` gets `common_tempo` with `from` pinned, ramped over the transition as in `plan`. `from` counts 1.
4. `from_beat` absent: the bar-aligned start of `from`'s last `outro` section if it leaves `lead_bars` before it and the transition after it; else the last 4-bar phrase start (from `f`) with `transition bars × bpb` before `L`. `to_beat` absent: `find_landing` with `stay: short`. Both are snapped to the nearest bar of their track; one that leaves no room is `Error::Preview`.
5. Result: `preview: true`, `revision: 1`, songs `from` at mix beat 0 with `start_beat = from_beat − lead_bars·bpb` (clamped at 0, the lead shortened), `to` landing at `to_beat` when the change ends, one transition, lanes and parts as `plan` makes them, `total_beats = lead + transition + tail_bars·bpb` mix beats, `id = preview-<seed>`. `compile` and `validate` treat it as any arrangement. `lead_bars` is 1–16 (`Error::Request` outside), and a lead clamped to 0 is `Error::Preview`: `to` needs the lead to load in. A lead shorter than `load_lead_ms + margin_ms` (one bar at 96 bpm is 2.5 s) plans, and `validate` reports `load_lead_short` as an error, so it is never sent.
6. A preview arrangement is never a `base` (`Error::Base`) and is not saved as a set.
7. **Playing it.** A preview is heard on the cue output only and never disturbs a deck audible on master: the caller compiles it live with `route: cue_only` and `decks` set to the decks it may take (see [Mapping to engine commands](#mapping-to-engine-commands)). **Booth** always does this, with `decks` = the decks that are empty, or loaded, paused, not the master clock's deck and not followed by another deck's `deck.sync` (a follower would take the preview's `deck.tempo`); fewer than two gives `decks_exceeded` and nothing is sent. A preview deck must not become the [master clock](engine-protocol.md#master-clock)'s deck either, or its tempo would retime pads, decks synced to `master` and beat-synced master effects. `clock.source` takes no `at`, so compile cannot schedule this: the caller holds the clock for the preview's length, before sending the run, with `clock.source {source: "deck", deck: M}` when deck `M` is master, or `clock.source {source: "internal"}` when no deck is, and gives the previous `clock.source` back after the run's last restore command is acked or when it cancels the run. **Studio** does the same while anything plays on master; with nothing playing it may use `route: master`. A preview is never rendered with `mode: export` and `route: cue_only` (`Error::Options`).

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

## Full-mix songs

1.2. A track whose stems are not `ready` (not split, or the split is still `pending`) still plays: `plan` places it as a **full-mix song**, with no `model_id`, which `compile` loads as a [mix-only deck](engine-protocol.md#mix-only-decks) (`deck.load` with `mix`). A mix-only deck plays the whole track as one part, so:

- The song has one lane, `rest` (the engine reports a mix-only deck's level under `rest`), with one part shaped by its changes: rising over the whole change in, falling over the whole change out; a cut is instant.
- Only `fade` and `cut` join it to its neighbours (`swap`, `tease` and `drop` need stems on both sides), as `suggest` already says (`stems not split`).
- Its part gains are `mixer.deck.gain` set-points, not `deck.stem.gain`, and the deck goes back to gain 1 after its eject.
- Each such track gets a `stems_missing` **info** diagnostic, so the UI can offer to split it; once split, a re-run places it with stems.
- A transition preview still needs stems on both tracks ([Transition preview](#transition-preview) rule 1).

## Mapping to engine commands

The arrangement is deck-independent. `automix::compile(arrangement, tracks, CompileOptions { sample_rate, mode, load_lead_ms, margin_ms, decks, route })` allocates decks, and returns `Vec<ScheduledCommand>` (`{ at, command }`; `command` is an [engine command](../schemas/engine-command.schema.json) with `client: "automix"`, `seq` assigned by the sender). It emits only commands the protocol has; automix has no command of its own. `load_lead_ms` is `output.state.load_lead_ms` (default 3000 before the first measurement) and `margin_ms` defaults to 1000.

| `CompileOptions` field | Meaning |
| --- | --- |
| `sample_rate`, `mode` (`live \| export`), `load_lead_ms`, `margin_ms` | As above. |
| `decks` | Allowlist of `{deck, fader, pfl, stem_gain[4]}`: the decks compile may allocate, each with the caller's current `deck.N.fader`, `deck.N.pfl` and `deck.N.stem.{voice,drums,bass,rest}.gain` (restored after a `cue_only` run; ignored with `master`). Default with `master`: decks `1..max_decks`, fader 1, pfl false, stem gains 1. `cue_only` needs it given. Empty, a repeated deck, one outside 1–4, a fader outside 0–1 or a stem gain outside 0–1.5 is `Error::Options`. The caller lists only decks that are empty or loaded, paused and not audible on master, and, for `cue_only`, as [Transition preview](#transition-preview) rule 7 says: not the master clock's deck and not followed by another deck's sync. |
| `mix_files` | Track hash → the decoded file of the track (a local path the engine can open), for each full-mix song's `mix` load. Default empty. A full-mix song whose hash is missing makes `compile` fail with `Error::Unplayable` (`stems_missing` error); `validate` does not check it, so `plan` never needs paths. |
| `route` | `master` (default): the arrangement plays to master as below. `cue_only`: it plays on the cue output only (see Cue-only routing). `cue_only` with `mode: export`, or without `decks`, is `Error::Options`. |

**Deck allocation** is by interval availability, not round-robin. Song `i` needs a deck from `load_at(i) = frame(at_beat) − (load_lead_ms + margin_ms) × rate / 1000` (frames) to `frame(at_beat + beats)`, when it is paused and ejected. Songs are taken in start order and each gets the lowest-numbered deck in `decks` (at most `max_decks` distinct ones used) free for its whole interval. If none is free (including when `decks` has too few entries), the arrangement gets a `decks_exceeded` **error** diagnostic naming the song. The first song is exempt from the lead rule (it starts when its deck is ready).

**Loading**: `deck.load` with `prepare: true`, `start: {beat: start_beat}`, `stems {track_hash, model_id}` (a full-mix song: `mix {path, track_hash}`, the path from `CompileOptions.mix_files`), `track`, and `beat_grid` from the request track, sent at `load_at(i)` (live: when the previous song on the deck has ended and at least that far ahead). The player waits for the deck's `deck.ready` before the song's `deck.play`; a play `at` that fires before ready is rejected by the engine (`deck_not_ready`). If a song cannot be given `load_lead_ms + margin_ms` before its start (for example a short previous song on a full deck set, or a song at beat 0 that is not first), `validate` reports `load_lead_short` as an **error**. Both are re-checked at compile time with the engine's measured value, so an arrangement valid under the default 3 s can become an error when the machine is slower; the UI then shows the diagnostic.

Per song, on its deck `D`:

| Arrangement | Commands |
| --- | --- |
| song | `deck.load` as above; then `deck.keylock` on, `deck.pitch` (`shift_semitones`), and `deck.tempo { bpm }` to the mix bpm at the song's start times `counting`, all while paused. Then `deck.play`. For the **first song** these setup commands (load, keylock, pitch, tempo, play) carry **no `at`**: they apply when sent and `play` follows `deck.ready`; the first song's own `at_beat` is 0 and mix frame 0 is that `play`. |
| song start | Live: `at: { deck: P, beat: B }` where `P` is the deck audible at that moment and `B` its track beat at mix beat `at_beat` (the first song plays when ready). Export: `at: { frame }`. |
| `tempo[]` | One `deck.tempo` per point on every playing deck, `bpm` = point bpm × `counting` of that deck's song, with `ramp: { beats }` when `ramp_beats` is set (`ramp.beats` is in that deck's track beats, so `ramp_beats × counting`), `at` the point's beat. A song starting inside a ramp gets the current value from `Clock::bpm_at`, then a ramp to `ramp_left.to` over the frames left (`ramp {frames}`). No per-beat set-points: the engine computes the glide from its frame counter, so live and export match. |
| part | `deck.stem.gain` set-points on its deck and stem (on a full-mix song's deck, `mixer.deck.gain {deck, gain}`: a mix-only deck refuses stem gains), one per step (a step is a quarter beat): `0` before `at_beat`, up to `gain` over `rise`, back to `0` over `fall` after `at_beat + beats`. A `muted` part emits nothing; a stem with no part at some time is held at `0`. |
| song end | `deck.pause` then `deck.eject` at `at_beat + beats`; after a full-mix song, `mixer.deck.gain {deck, gain: 1}` (the mixer keeps the channel gain across eject and load). |

**Cue-only routing** (`route: cue_only`): before anything else, with no `at`, compile emits `mixer.deck.fader {deck, value: 0}` and `mixer.cue.route {deck, on: true}` for every deck it allocated, so nothing reaches master and the cue output hears every song. With the `at` of a deck's last `deck.pause`, after it, its `deck.eject` and its last gain step, compile emits `mixer.deck.fader {deck, value: fader}`, `mixer.cue.route {deck, on: pfl}` and `deck.stem.gain {deck, stem, gain}` for the four stems from that deck's `decks` entry: the engine keeps fader, pfl and stem gain on the mixer channel across eject and load, so without this the next track loaded there would be silent. Keylock and pitch need no restore: `deck.eject` gives them the engine's defaults. Song-start `at {deck: P, …}` uses the playing preview deck as `P`, never a deck outside `decks`. The caller that cancels a cue-only run early (`schedule.cancel`) sends the same restore commands itself. `validate` checks allocation against the same `decks`, so too few allowed decks is a `decks_exceeded` error before anything is sent.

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
pub struct SuggestRequest { /* automix-suggest-request */ }
pub struct Suggestions { /* automix-suggestions */ }
pub fn suggest(request: &SuggestRequest) -> Result<Suggestions, Error>;   // Error::Request only on schema violation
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

`Error` is only for unusable input: schema violation, a `preview` that breaks its rules (`Error::Preview`), `CompileOptions` that break their rules (`Error::Options`), a `base` that breaks the lock-pinning or id rules, an arrangement `compile` refuses because it carries an error diagnostic, a locked song with a `model_id` whose stems are not `ready` (`Error::LockedStemsNotReady`; a locked full-mix song needs only its track), no usable track (`Error::NoUsableTrack`: no unlocked track has a reliable grid, and nothing is locked; its message says to analyse the songs again, then plan again, because callers show it as is). Anything softer is a diagnostic.

**`invalid_arrangement`** (error) is the code for structural faults that are not about locks or tempo values: dangling references (a lane naming a missing song, a part a missing lane, a transition or scene a missing song), duplicate ids, a transition whose songs are not adjacent on the timeline, a song or part outside `[0, total_beats]`, and an invalid tempo map (first point not at beat 0, beats not strictly increasing, a ramp running into the next point). `ref` names the offending id. `lock_conflict` is only for a lock that cannot be honoured (a locked part whose song is unlocked, locked items that overlap), and `tempo_out_of_range` only for bpm or ratio limits. Nothing panics on bad input. Tests: a golden arrangement per fixture, `plan` twice equal, seeds differing, every locked item preserved.

## Key rules

1. Pure and seeded: same request, same arrangement, on every platform.
2. Locked items survive a re-run unchanged; unlocked ones adapt around them; a lock is never dropped for room.
3. Every edit is a new revision; the old one plays until the new one is ready.
4. Tracks with `stems.state = ready` are placed as stem songs; the rest are placed as full-mix songs, each with a `stems_missing` **info** diagnostic, so splitting them is offered but never needed. Parts never seek: they follow their song's playhead.
5. One mix beat axis and one tempo map; engine `at` and export frames are derived by `Clock`, never stored.
6. `suggest` takes no seed and no jitter: same request, same ranking; its transition kind is the one a preview of that pair plays.

## Needs from other domains

- **engine**: wanted: a per-deck cue-only or never-master flag (with `at`), so a preview deck cannot become the master clock's deck without the caller holding `clock.source` around the run (Transition preview rule 7). Relies on `mixer.deck.fader` and `mixer.cue.route` with and without `at` (cue-only preview), `deck.load` `prepare`/`start {beat}`, `deck.ready`, `output.state.load_lead_ms`, `deck.tempo` `ramp {beats}` (linear), `at {deck, beat}` in track beats and `at {frame}`, `export.start script[]`, `deck.stem.gain`, `deck.pitch`, `deck.load` with `mix` and `mixer.deck.gain` with `at` (full-mix songs, feature `mix_load`), and the 256-entry scheduler. To confirm: the engine's ramp-beats-to-frames rounding, which `Clock` must mirror. Optional later: a ramp on stem gain.
- **ui**: edits the arrangement with the lock rules, calls `plan` with `base` to re-run, shows `diagnostics`, draws lanes, parts and scenes with `Clock`, and sends `stems_missing` tracks to the stems flow.
- **analysis**: the analysis result carries `bpm`, `beats`, `downbeat_index`, `beats_per_bar`, `key {tonic, mode}` (or null), `energy` 0–1 and `sections[]` (`start_beat`, `beats`, `kind` within the nine above, `energy`, optional `has_voice`), mapped as in Request. Automix reads nothing else of it; a new section kind there needs this enum first.
- **library / control**: build `facts` from the library and its stored analysis; `control` exposes `suggest` and preview planning as commands (CLI, MCP). The stem state comes from the stem cache. Whoever compiles a set (live play, `export.set`) fills `CompileOptions.mix_files` with the decoded file of every full-mix song's track.
- **ui**: shows suggestions with their parts and `reason` in the Studio and Booth library browser; plays a preview arrangement on the cue output by compiling it with `route: cue_only` and `decks` from the deck state (empty, or loaded, paused, not the master clock's deck and not followed by another deck's sync), with each deck's current `fader`, `pfl` and four stem gains; holds the master clock with `clock.source` around the run as rule 7 says; on stopping a preview early it cancels the schedule and restores those values and the clock source.
