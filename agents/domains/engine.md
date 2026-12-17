# Audio engine (`engine`)

> Rust audio engine: output, decks, clock, time-stretch, mixing and the engine command and event protocol. Reuses Mint's mix-rs.

## Boundaries

- Owns the real-time audio thread, device output (master and cue), decks, the one clock, tempo/key, loops, cues, effects, recording, and the command/event protocol.
- Reuses Mint's `services/mix-rs` (`track`, `grid`, `stretch`, `filter`, `audio`, `words`, `song`, `vendor/signalsmith-*`) as `crates/mix`. Extract; do not rewrite. `order`, `arrange`, `mash` belong to `automix`.
- Does not decode sources, split stems, parse controllers or draw UI.

## Invariants

- Audio thread: no allocation, locks, I/O, logging or blocking. Large data arrives by `Arc` swap.
- The engine's sample counter is the only clock; the UI renders it.
- A command either applies or yields an `error` event; the engine never panics on bad input.
- Protocol changes land in `docs/engine-protocol.md` and `schemas/engine-*.json` first, with a version bump when breaking.

## Entry points and gotchas

- Start with `docs/engine-protocol.md`, then Mint's `services/mix-rs/src/stretch.rs` and `grid.rs` (reference, read-only).
- Latency numbers are measured per host (WASAPI, CoreAudio, ALSA/JACK) with the command that produced them.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** Rust audio engine: output, decks, clock, time-stretch, mixing and the engine command and event protocol. Reuses Mint's mix-rs
- **Depends on (their contracts land first):** [`stems`](stems.md)
- **Depended on by:** [`hardware`](hardware.md), [`ui`](ui.md), [`automix`](automix.md)
- **Read before editing:** [docs/engine-protocol.md](../../docs/engine-protocol.md), [docs/architecture.md](../../docs/architecture.md)
- **Contracts owned:** Engine command and event protocol ([docs/engine-protocol.md](../../docs/engine-protocol.md))

### Owned files (202)

- `crates/engine/` `Cargo.toml`
- `crates/engine/examples/` `engine-demo.rs`
- `crates/engine/src/` `cache.rs`, `controls.rs`, `dsp.rs`, `engine.rs`, `fx.rs`, `lib.rs`, `mixer.rs`, `render.rs`
- `crates/engine/src/backend/` `cpal_out.rs`, `mod.rs`, `offline.rs`, `wasapi.rs`
- `crates/engine/src/engine/` `capture.rs`, `deck.rs`, `mixing.rs`, `schedule.rs`, `session.rs`
- `crates/engine/src/protocol/` `command.rs`, `event.rs`, `mod.rs`, `types.rs`
- `crates/engine/tests/` `engine.rs`, `fixtures.rs`
- `crates/mix/` `Cargo.toml`, `PORTING.md`, `build.rs`
- `crates/mix/src/` `analysis.rs`, `audio.rs`, `filter.rs`, `grid.rs`, `lib.rs`, `stretch.rs`, `track.rs`
- `crates/mix/src/analysis/` `frontend.rs`, `key.rs`, `rhythm.rs`, `sections.rs`
- `crates/mix/tests/` `analysis.rs`
- `crates/mix/vendor/` `LICENSE-signalsmith-linear.txt`, `LICENSE-signalsmith-stretch.txt`, `shim.cpp`, `signalsmith-stretch.h`
- `crates/mix/vendor/signalsmith-linear/` `approx.h`, `fft.h`, `linear.h`, `stft.h`
- `crates/mix/vendor/signalsmith-linear/platform/` `approx-cmsisdsp.h`, `basic-fill-warnings.h`, `fft-accelerate.h`, `fft-cmsisdsp.h`, `fft-ipp.h`, `fft-linear.h`, `fft-pffft-double.h`, `fft-pffft.h`, `linear-accelerate.h`, `linear-cmsisdsp.h`, `linear-xsimd-dispatch.cpp`, `linear-xsimd.h`
- `docs/` `engine-protocol.md`
- `schemas/` `engine-cache-ref.schema.json`, `engine-command.schema.json`, `engine-control-paths.schema.json`, `engine-event.schema.json`
- `schemas/fixtures/engine-cache-ref/invalid/` `extra-field.json`, `hash-uppercase.json`, `model-too-long.json`
- `schemas/fixtures/engine-cache-ref/valid/` `entry.json`
- `schemas/fixtures/engine-command/invalid/` `at-both.json`, `beatgrid-scale-3.json`, `buffer-too-small.json`, `control-path-wildcard.json`, `deck-5.json`, `export-empty-script.json`, `extra-property.json`, `gain-too-high.json`, `hotcue-index-0.json`, `load-prepare-string.json`, `loop-beats-zero.json`, `missing-client.json`, `missing-seq.json`, `output-configure-empty.json`, `schedule-cancel-empty.json`, `seek-absolute-negative.json`, `seek-relative-false-negative.json`, `stem-unknown.json`, `stems-hash-bad.json`, `stems-model-uppercase.json`, `subscribe-no-id.json`, `subscribe-rate-0.json`, `tag-without-at.json`, `tempo-both.json`, `tempo-ramp-both.json`, `tempo-ramp-zero.json`, `tempo-ratio-range.json`, `unknown-cmd.json`, `unsubscribe-no-id.json`, `version-2.json`
- `schemas/fixtures/engine-command/valid/` `control-set.json`, `deck-load.json`, `export-start.json`, `fx-unit-stems.json`, `hello.json`, `hotcue-trigger.json`, `load-prepare.json`, `output-configure.json`, `record-start-default.json`, `schedule-cancel.json`, `seek-relative-back.json`, `state-subscribe.json`, `stem-gain-scheduled.json`, `subscribe-second.json`, `tempo-bpm.json`, `tempo-ramp.json`, `tempo-tagged.json`, `unsubscribe.json`
- `schemas/fixtures/engine-control-paths/invalid/` `bool-with-range.json`, `enum-no-values.json`, `float-no-range.json`, `relative-no-unit.json`, `ro-trigger.json`, `ro-with-commands.json`, `rw-float-no-default.json`, `rw-without-commands.json`, `trailing-dot-path.json`, `trigger-rw.json`, `unknown-type.json`, `uppercase-path.json`, `wo-with-default.json`
- `schemas/fixtures/engine-control-paths/valid/` `catalog.json`, `minimal.json`
- `schemas/fixtures/engine-event/invalid/` `control-changed-empty.json`, `control-changed-no-subscription.json`, `deck-loaded-bad-hash.json`, `deck-loaded-no-load-ms.json`, `deck-ready-no-prime.json`, `deck-state-no-epoch.json`, `deck-state-step-48.json`, `error-no-message.json`, `error-unknown-code.json`, `export-fraction-2.json`, `meter-mono-peak.json`, `missing-frame.json`, `output-state-no-latency.json`, `output-state-no-lead.json`, `render-ahead-bad-state.json`, `schedule-cancelled-no-seq.json`, `unknown-event.json`, `version-2.json`, `xrun-negative.json`
- `schemas/fixtures/engine-event/valid/` `ack.json`, `calibration-result.json`, `capabilities.json`, `control-changed.json`, `deck-loaded.json`, `deck-ready.json`, `deck-state-bar-of-12.json`, `deck-state.json`, `device-changed.json`, `device-lost.json`, `error-unparsed.json`, `error.json`, `export-done.json`, `export-progress.json`, `hello.json`, `meter.json`, `output-state.json`, `record-progress.json`, `render-ahead.json`, `schedule-cancelled.json`, `xrun.json`
- `spikes/audio/` `Cargo.lock`, `Cargo.toml`, `REPORT.md`, `build.rs`, `results-windows-raw.txt`, `results-windows-soak.txt`, `results.txt`
- `spikes/audio/src/` `main.rs`, `stretch.rs`, `wasapi.rs`
- `spikes/audio/vendor/` `LICENSE-signalsmith-linear.txt`, `LICENSE-signalsmith-stretch.txt`, `shim.cpp`, `signalsmith-stretch.h`
- `spikes/audio/vendor/signalsmith-linear/` `approx.h`, `fft.h`, `linear.h`, `stft.h`
- `spikes/audio/vendor/signalsmith-linear/platform/` `approx-cmsisdsp.h`, `basic-fill-warnings.h`, `fft-accelerate.h`, `fft-cmsisdsp.h`, `fft-ipp.h`, `fft-linear.h`, `fft-pffft-double.h`, `fft-pffft.h`, `linear-accelerate.h`, `linear-cmsisdsp.h`, `linear-xsimd-dispatch.cpp`, `linear-xsimd.h`

### Planned paths (claimed, not yet scaffolded)

- `crates/analysis/**`

### Validate

```bash
cargo test -p mint-studio-engine -p mint-studio-mix -p mint-studio-analysis
```

<!-- agents:generated:end -->
