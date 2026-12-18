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
- **Depended on by:** [`hardware`](hardware.md), [`analysis`](analysis.md), [`control`](control.md), [`ui`](ui.md), [`automix`](automix.md)
- **Read before editing:** [docs/engine-protocol.md](../../docs/engine-protocol.md), [docs/architecture.md](../../docs/architecture.md)
- **Contracts owned:** Engine command and event protocol ([docs/engine-protocol.md](../../docs/engine-protocol.md))

### Owned files (325)

- `crates/engine/` `Cargo.toml`
- `crates/engine/examples/` `engine-demo.rs`
- `crates/engine/src/` `cache.rs`, `clock.rs`, `controls.rs`, `dsp.rs`, `edit.rs`, `engine.rs`, `fx.rs`, `lib.rs`, `mixer.rs`, `pads.rs`, `render.rs`
- `crates/engine/src/backend/` `cpal_out.rs`, `mod.rs`, `null.rs`, `offline.rs`, `wasapi.rs`
- `crates/engine/src/engine/` `capture.rs`, `clock.rs`, `deck.rs`, `edit.rs`, `grid.rs`, `mixing.rs`, `pads.rs`, `schedule.rs`, `session.rs`
- `crates/engine/src/fx/` `tests.rs`, `units.rs`
- `crates/engine/src/protocol/` `command.rs`, `event.rs`, `mod.rs`, `types.rs`
- `crates/engine/tests/` `clock.rs`, `edit.rs`, `engine.rs`, `fixtures.rs`, `fx.rs`, `output.rs`, `pads.rs`, `realtime.rs`
- `crates/mix/` `Cargo.toml`, `PORTING.md`, `build.rs`
- `crates/mix/src/` `analysis.rs`, `audio.rs`, `filter.rs`, `grid.rs`, `lib.rs`, `stretch.rs`, `track.rs`
- `crates/mix/src/analysis/` `frontend.rs`, `key.rs`, `rhythm.rs`, `sections.rs`
- `crates/mix/tests/` `analysis.rs`, `beats.rs`
- `crates/mix/vendor/` `LICENSE-signalsmith-linear.txt`, `LICENSE-signalsmith-stretch.txt`, `shim.cpp`, `signalsmith-stretch.h`
- `crates/mix/vendor/signalsmith-linear/` `approx.h`, `fft.h`, `linear.h`, `stft.h`
- `crates/mix/vendor/signalsmith-linear/platform/` `approx-cmsisdsp.h`, `basic-fill-warnings.h`, `fft-accelerate.h`, `fft-cmsisdsp.h`, `fft-ipp.h`, `fft-linear.h`, `fft-pffft-double.h`, `fft-pffft.h`, `linear-accelerate.h`, `linear-cmsisdsp.h`, `linear-xsimd-dispatch.cpp`, `linear-xsimd.h`
- `docs/` `engine-protocol.md`
- `schemas/` `engine-cache-ref.schema.json`, `engine-clip-ref.schema.json`, `engine-command.schema.json`, `engine-control-paths.schema.json`, `engine-event.schema.json`
- `schemas/fixtures/engine-cache-ref/invalid/` `extra-field.json`, `hash-uppercase.json`, `model-too-long.json`
- `schemas/fixtures/engine-cache-ref/valid/` `entry.json`
- `schemas/fixtures/engine-clip-ref/invalid/` `beats-not-quarter.json`, `extra-field.json`, `gain-too-high.json`, `mp3.json`, `no-beats.json`
- `schemas/fixtures/engine-clip-ref/valid/` `captured.json`, `oneshot-flac.json`
- `schemas/fixtures/engine-command/invalid/` `at-both.json`, `at-clock-beat-and-bar.json`, `at-deck-beat-and-timeline.json`, `beatgrid-scale-3.json`, `buffer-too-small.json`, `capture-bars-3.json`, `capture-flac.json`, `clip-load-bad-mode.json`, `clip-load-mp3.json`, `clip-row-9.json`, `clip-stop-nothing.json`, `clip-stop-row-and-all.json`, `clock-nudge-zero.json`, `clock-ramp-no-bpm.json`, `clock-set-tempo-empty.json`, `clock-source-internal-deck.json`, `control-path-wildcard.json`, `cue-set-no-position.json`, `cue-set-with-action.json`, `deck-5.json`, `deck-load-mix-no-hash.json`, `deck-load-no-audio.json`, `deck-load-stems-and-mix.json`, `edit-empty.json`, `edit-fraction.json`, `export-empty-script.json`, `extra-property.json`, `fx-master-slot-3.json`, `gain-too-high.json`, `grid-quantize-3bars.json`, `hotcue-index-0.json`, `load-hot-cue-bad.json`, `load-prepare-string.json`, `loop-beats-zero.json`, `missing-client.json`, `missing-seq.json`, `output-configure-empty.json`, `output-configure-none-host.json`, `saved-loop-index-9.json`, `schedule-cancel-empty.json`, `seek-absolute-negative.json`, `seek-relative-false-negative.json`, `stem-unknown.json`, `stems-hash-bad.json`, `stems-model-uppercase.json`, `subscribe-no-id.json`, `subscribe-rate-0.json`, `tag-without-at.json`, `tempo-both.json`, `tempo-ramp-both.json`, `tempo-ramp-zero.json`, `tempo-ratio-range.json`, `trim-too-high.json`, `unknown-cmd.json`, `unsubscribe-no-id.json`, `version-2.json`
- `schemas/fixtures/engine-command/valid/` `at-deck-timeline-beat.json`, `beatgrid-set-bpm.json`, `beatjump.json`, `clip-capture.json`, `clip-launch-at-clock-bar.json`, `clip-launch-gate-release.json`, `clip-load.json`, `clip-stop-all.json`, `clip-unload.json`, `clock-bars.json`, `clock-nudge.json`, `clock-set-tempo-ramp.json`, `clock-source-deck.json`, `clock-tap.json`, `column-launch.json`, `control-set.json`, `deck-censor.json`, `deck-cue-set.json`, `deck-edit-clear.json`, `deck-edit-set.json`, `deck-fx-release.json`, `deck-load-mix.json`, `deck-load-no-grid.json`, `deck-load-prepared.json`, `deck-load.json`, `deck-loop-recall.json`, `deck-loop-saved-clear.json`, `deck-loop-saved-set.json`, `deck-quantize.json`, `deck-reverse.json`, `deck-slip.json`, `deck-trim.json`, `export-start.json`, `fx-catalog-query.json`, `fx-master-param.json`, `fx-master-unit.json`, `fx-unit-stems.json`, `grid-quantize.json`, `hello.json`, `hotcue-trigger.json`, `load-prepare.json`, `output-configure-none.json`, `output-configure.json`, `record-start-default.json`, `row-cue.json`, `row-filter-at-clock-beat.json`, `schedule-cancel.json`, `seek-relative-back.json`, `seek-timeline.json`, `state-subscribe.json`, `stem-gain-scheduled.json`, `subscribe-second.json`, `tempo-bpm.json`, `tempo-ramp.json`, `tempo-tagged.json`, `unsubscribe.json`
- `schemas/fixtures/engine-control-paths/invalid/` `bool-with-range.json`, `enum-no-values.json`, `float-no-range.json`, `relative-no-unit.json`, `ro-trigger.json`, `ro-with-commands.json`, `rw-float-no-default.json`, `rw-without-commands.json`, `trailing-dot-path.json`, `trigger-rw.json`, `unknown-type.json`, `uppercase-path.json`, `wo-with-default.json`
- `schemas/fixtures/engine-control-paths/valid/` `catalog.json`, `minimal.json`
- `schemas/fixtures/engine-event/invalid/` `beatgrid-changed-no-grid.json`, `clip-captured-fractional-span.json`, `clip-captured-no-clip.json`, `clip-state-bad-state.json`, `clip-state-empty-with-mode.json`, `clock-state-no-epoch.json`, `control-changed-empty.json`, `control-changed-no-subscription.json`, `deck-loaded-bad-hash.json`, `deck-loaded-no-bpm.json`, `deck-loaded-no-load-ms.json`, `deck-ready-no-prime.json`, `deck-state-edit-no-length.json`, `deck-state-no-epoch.json`, `deck-state-step-48.json`, `error-no-message.json`, `error-pad-row-0.json`, `error-unknown-code.json`, `export-fraction-2.json`, `fx-param-steps-missing.json`, `hello-decks-2.json`, `hello-unknown-feature.json`, `meter-mono-peak.json`, `missing-frame.json`, `output-state-no-latency.json`, `output-state-no-lead.json`, `output-state-none-with-host.json`, `output-state-shared-no-master.json`, `render-ahead-bad-state.json`, `schedule-cancelled-no-seq.json`, `unknown-event.json`, `version-2.json`, `xrun-negative.json`
- `schemas/fixtures/engine-event/valid/` `ack.json`, `calibration-result.json`, `capabilities.json`, `clip-captured-loop.json`, `clip-captured-mix.json`, `clip-captured.json`, `clip-state-empty.json`, `clip-state-playing.json`, `clip-state-queued.json`, `clock-state-internal.json`, `clock-state.json`, `control-changed.json`, `deck-beatgrid-changed-reset-none.json`, `deck-beatgrid-changed.json`, `deck-cues-changed-no-grid.json`, `deck-cues-changed.json`, `deck-loaded-no-grid.json`, `deck-loaded.json`, `deck-ready.json`, `deck-state-bar-of-12.json`, `deck-state-edited.json`, `deck-state-no-grid.json`, `deck-state.json`, `device-changed.json`, `device-lost.json`, `error-pad.json`, `error-unparsed.json`, `error.json`, `export-done.json`, `export-progress.json`, `fx-catalog.json`, `hello-1-2.json`, `hello.json`, `meter-rows.json`, `meter.json`, `output-state-none.json`, `output-state.json`, `record-progress.json`, `render-ahead.json`, `schedule-cancelled.json`, `xrun.json`
- `spikes/audio/` `Cargo.lock`, `Cargo.toml`, `REPORT.md`, `build.rs`, `results-windows-raw.txt`, `results-windows-soak.txt`, `results.txt`
- `spikes/audio/src/` `main.rs`, `stretch.rs`, `wasapi.rs`
- `spikes/audio/vendor/` `LICENSE-signalsmith-linear.txt`, `LICENSE-signalsmith-stretch.txt`, `shim.cpp`, `signalsmith-stretch.h`
- `spikes/audio/vendor/signalsmith-linear/` `approx.h`, `fft.h`, `linear.h`, `stft.h`
- `spikes/audio/vendor/signalsmith-linear/platform/` `approx-cmsisdsp.h`, `basic-fill-warnings.h`, `fft-accelerate.h`, `fft-cmsisdsp.h`, `fft-ipp.h`, `fft-linear.h`, `fft-pffft-double.h`, `fft-pffft.h`, `linear-accelerate.h`, `linear-cmsisdsp.h`, `linear-xsimd-dispatch.cpp`, `linear-xsimd.h`

### Validate

```bash
cargo test -p mint-studio-engine -p mint-studio-mix
```

<!-- agents:generated:end -->
