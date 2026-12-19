# Automix (`automix`)

> Ordering and arrangement of songs, from Mint's order.rs and arrange.rs, with manual editing.

## Boundaries

- Owns song ordering, arrangement (who plays over which band, smart fades) and the automix plan format, ported from Mint's `mix-rs/src/{order,arrange}.rs` (and the transition parts of `mash.rs`).
- Produces plans; the engine plays them.

## Invariants

- Parts, beats and the step grid stay on one clock.
- Never changes the user's library or playlists.
- Manual edits produce a new plan revision; the old one keeps playing until the new one is ready.

## Entry points and gotchas

- Format: `docs/automix.md`, `schemas/automix-request.schema.json`, `schemas/automix-arrangement.schema.json`.
- Depends on the engine's analysis and protocol; the `mix-rs` split between `crates/mix` and `crates/automix` is decided in the engine spike.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** Ordering and arrangement of songs, from Mint's order.rs and arrange.rs, with manual editing
- **Depends on (their contracts land first):** [`engine`](engine.md), [`analysis`](analysis.md)
- **Depended on by:** [`control`](control.md), [`ui`](ui.md)
- **Read before editing:** [docs/automix.md](../../docs/automix.md)
- **Contracts owned:** Automix plan format ([docs/automix.md](../../docs/automix.md))

### Owned files (76)

- `crates/automix/` `Cargo.toml`, `PORTING.md`
- `crates/automix/src/` `arrange.rs`, `clock.rs`, `compile.rs`, `error.rs`, `facts.rs`, `lib.rs`, `order.rs`, `pick.rs`, `plan.rs`, `preview.rs`, `rng.rs`, `suggest.rs`, `tune.rs`, `types.rs`, `validate.rs`
- `crates/automix/tests/automix/` `behaviour.rs`, `contract.rs`, `engine_golden.rs`, `main.rs`, `preview.rs`, `suggest.rs`, `support.rs`
- `docs/` `automix.md`
- `schemas/` `automix-arrangement.schema.json`, `automix-request.schema.json`, `automix-suggest-request.schema.json`, `automix-suggestions.schema.json`
- `schemas/fixtures/automix-arrangement/invalid/` `diagnostic-code-unknown.json`, `lane-stem-all.json`, `part-own-read-position.json`, `part-zero-length.json`, `preview-false.json`, `song-hash-not-hex.json`, `song-missing-locked.json`, `tempo-bpm-out-of-range.json`, `tempo-ramp-zero.json`, `transition-kind-unknown.json`
- `schemas/fixtures/automix-arrangement/valid/` `dangling-lane-diagnostic.json`, `full-mix-song-fade.json`, `transition-preview.json`, `two-songs-swap.json`, `user-edit-locked.json`
- `schemas/fixtures/automix-request/invalid/` `base-revision-zero.json`, `energy-above-one.json`, `key-mode-unknown.json`, `no-tracks.json`, `preview-lead-too-long.json`, `preview-shift-three.json`, `preview-with-base.json`, `ready-without-model.json`, `seed-negative.json`
- `schemas/fixtures/automix-request/valid/` `rerun-with-base.json`, `transition-preview-defaults.json`, `transition-preview.json`, `two-tracks.json`
- `schemas/fixtures/automix-suggest-request/invalid/` `candidate-with-beats.json`, `current-without-shift.json`, `direction-unknown.json`, `five-current.json`, `limit-zero.json`, `no-current.json`, `shift-above-two.json`
- `schemas/fixtures/automix-suggest-request/valid/` `minimal-unknown-key.json`, `two-candidates.json`
- `schemas/fixtures/automix-suggestions/invalid/` `bars-for-cut-wrong.json`, `camelot-thirteen.json`, `counting-three.json`, `known-key-without-move.json`, `score-above-one.json`, `skipped-code-unknown.json`, `transition-kind-unknown.json`, `unknown-key-with-camelot.json`
- `schemas/fixtures/automix-suggestions/valid/` `empty.json`, `ranked.json`

### Validate

```bash
cargo test -p mint-studio-automix
```

<!-- agents:generated:end -->
