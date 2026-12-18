# Track analysis (`analysis`)

> Beat grid, key, sections, energy, loudness and three-band waveform data per track, cached and batched; DSP with the neural models of ADR 0006 when installed.

## Boundaries

- Owns `crates/analysis` (`mint-studio-analysis`): beat grid with trust, key, energy, bar-snapped sections, loudness (BS.1770-4) and waveform data v2 per decoded track, the analysis cache `<cache>/analysis/<track-hash>/` and the background queue with its `analysis-event`s.
- Decodes only through `mint_studio_stems::audio::decode_track` and reads stems entries only when `done` exists; never writes the stems cache, never sends engine commands, never stores user edits (the library holds overrides; `effective` applies them).
- DSP comes from `crates/mix` (engine); neural beats (ADR 0006) run through the stems crate's verified analysis model registry and `session::open`.

## Invariants

- `track_hash` equals the stems cache hash; a track is decoded once and the same `Arc<DecodedTrack>` feeds stems and analysis.
- Every file is written to `*.tmp`, fsynced and renamed: complete or absent, no `done` marker. The `.lock` is held from cache check to last write, across the app and the CLI.
- No grid is a result, not a failure: `grid: null`, `bpm: null`, `sections: []`; loudness, energy and the mix waveform are always produced. `analyse` fails only with the contract's five codes.
- A missing or failing model falls back to DSP for that part (`fallback_from`), never fails the job. Any output change for the same PCM and models bumps `ANALYSIS_VERSION`.
- `result.json` never holds `source: user`; a user override always wins over a newer analysis. A changed `target_lufs` recomputes `gain_db` and never re-analyses.
- `deck` priority runs before every `batch` job; a suspended batch job releases its lock and re-reads the cache on resume.

## Entry points and gotchas

- Start with `docs/analysis.md`, then `analyzer.rs` (`Analyzer::analyse`, stages and checkpoints), `queue.rs` and `cache.rs`. `beatnet.rs` is the Beat This! front end and post-processing; `key.rs` the HPCP key.
- Accuracy is ADR 0006's measurement on GiantSteps only; do not quote better numbers without a measured run on this machine.
- Tests use generated audio (`tests/analysis/support.rs`); `tests/analysis/neural.rs` covers the neural path with a stand-in network; the real Beat This! weights and ONNX Runtime run only with `--ignored` on a machine that has them.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** Beat grid, key, sections, energy, loudness and three-band waveform data per track, cached and batched; DSP with the neural models of ADR 0006 when installed
- **Depends on (their contracts land first):** [`stems`](stems.md), [`engine`](engine.md)
- **Depended on by:** [`control`](control.md), [`ui`](ui.md), [`automix`](automix.md)
- **Read before editing:** [docs/analysis.md](../../docs/analysis.md), [docs/adr/0006-neural-beat-and-key-analysis.md](../../docs/adr/0006-neural-beat-and-key-analysis.md)
- **Contracts owned:** Analysis result and cache ([docs/analysis.md](../../docs/analysis.md))

### Owned files (57)

- `crates/analysis/` `Cargo.toml`
- `crates/analysis/src/` `analyzer.rs`, `beatnet.rs`, `cache.rs`, `error.rs`, `grid.rs`, `key.rs`, `lib.rs`, `loudness.rs`, `models.rs`, `overrides.rs`, `queue.rs`, `stems.rs`, `types.rs`, `waveform.rs`
- `crates/analysis/tests/analysis/` `cache.rs`, `dsp.rs`, `main.rs`, `neural.rs`, `overrides.rs`, `queue.rs`, `support.rs`
- `docs/` `analysis.md`
- `schemas/` `analysis-event.schema.json`, `analysis-override.schema.json`, `analysis-result.schema.json`
- `schemas/fixtures/analysis-event/invalid/` `done-missing-cached.json`, `failed-with-cancelled-code.json`, `fraction-over-one.json`, `unknown-priority.json`, `unknown-type.json`
- `schemas/fixtures/analysis-event/valid/` `cancelled.json`, `done-cached.json`, `done-fallback.json`, `failed.json`, `progress.json`, `started.json`, `waveform.json`
- `schemas/fixtures/analysis-override/invalid/` `missing-track-hash.json`, `none-with-bpm.json`, `steady-without-anchor.json`, `unknown-mode.json`
- `schemas/fixtures/analysis-override/valid/` `beats.json`, `none.json`, `steady-and-key.json`
- `schemas/fixtures/analysis-result/invalid/` `bpm-without-grid.json`, `fractional-section-start.json`, `gain-out-of-range.json`, `missing-analysis-version.json`, `neural-grid-without-model.json`, `sections-without-grid.json`, `tonic-out-of-range.json`, `unknown-section-kind.json`
- `schemas/fixtures/analysis-result/valid/` `beatless.json`, `dsp.json`, `neural-with-voice.json`, `user-override.json`

### Validate

```bash
cargo test -p mint-studio-analysis
```

<!-- agents:generated:end -->
