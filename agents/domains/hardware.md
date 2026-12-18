# DJ hardware (`hardware`)

> MIDI/HID input, the controller mapping format, learn mode, hot-plug, sync devices and shipped mappings.

## Boundaries

- Owns `midir` and HID input and output, the declarative mapping format, mapping loader and validator, learn mode, hot-plug, MIDI clock and Ableton Link, and shipped mappings.
- Sends the engine's stable command names; never touches audio state directly.

## Invariants

- Mappings are plain files; a mapping that fails validation is rejected with the failing path, never half-applied.
- Input handling stays off the audio thread and adds no more than the measured MIDI latency.
- Removing a device never crashes or leaves a stuck control; outputs (LEDs) follow engine state events.

## Entry points and gotchas

- Format is `docs/controller-mapping.md` and `schemas/mapping.schema.json`; ship two or three mappings after the MIDI spike.
- The user's real controller decides the first end-to-end mapping.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** MIDI/HID input, the controller mapping format, learn mode, hot-plug, sync devices and shipped mappings
- **Depends on (their contracts land first):** [`engine`](engine.md)
- **Depended on by:** [`ui`](ui.md)
- **Read before editing:** [docs/controller-mapping.md](../../docs/controller-mapping.md), [docs/engine-protocol.md](../../docs/engine-protocol.md)
- **Contracts owned:** Controller mapping format ([docs/controller-mapping.md](../../docs/controller-mapping.md))

### Owned files (93)

- `crates/hardware/` `Cargo.toml`
- `crates/hardware/src/` `catalog.rs`, `commands.rs`, `curve.rs`, `dispatch.rs`, `engine_link.rs`, `feedback.rs`, `learn.rs`, `lib.rs`, `mapping.rs`, `message.rs`, `mux.rs`, `ports.rs`, `registry.rs`, `runtime.rs`, `sink.rs`, `state.rs`, `value.rs`
- `crates/hardware/src/bin/` `harness.rs`
- `crates/hardware/tests/` `engine.rs`, `hotplug.rs`, `loader.rs`, `traces.rs`
- `docs/` `controller-mapping.md`
- `mappings/` `generic-2ch.json`, `virtual-controller.json`
- `schemas/` `mapping.schema.json`
- `schemas/fixtures/mapping/invalid/` `blink-max-too-high.json`, `cc-decimal-out-of-range.json`, `cc14-number-out-of-range.json`, `center-without-detent-curve.json`, `channel-out-of-range.json`, `clip-view-out-of-range.json`, `color-blink-unknown.json`, `command-not-allowed.json`, `command-unknown-namespace.json`, `command-with-button.json`, `command-with-control.json`, `command-with-deck-key.json`, `control-typo.json`, `delta-without-relative-mode.json`, `detent-without-detent-curve.json`, `duplicate-input.json`, `duplicate-layer.json`, `focus-single-deck.json`, `grid-view-too-large.json`, `hid-match.json`, `id-too-long.json`, `input-to-read-only-mapping-state.json`, `input-to-read-only-path.json`, `layer-modifier-not-note.json`, `long-press-too-short.json`, `missing-match.json`, `native-blink-on-rgb-palette.json`, `note-out-of-range.json`, `otherwise-without-values.json`, `output-color-and-values.json`, `output-from-write-only-mapping-state.json`, `output-from-write-only-path.json`, `output-value-out-of-range.json`, `output-with-two-encodings.json`, `output-without-encoding.json`, `palette-without-off.json`, `param-from-unknown.json`, `params-on-control.json`, `relative-command-without-delta.json`, `release-value-without-value.json`, `rgb-component-out-of-range.json`, `sysex-data-byte-out-of-range.json`, `sysex-unknown-token.json`, `unknown-control-path.json`, `unknown-curve.json`, `unknown-pad-mode.json`, `unknown-relative-mode.json`, `usb-id-not-hex.json`, `v11-input-key-in-v10-file.json`, `v11-key-in-v10-file.json`, `v11-output-key-in-v10-file.json`, `velocity-on-cc.json`, `when-without-pad-mode.json`, `wrong-schema-version.json`
- `schemas/fixtures/mapping/valid/` `example-pads-1-1.json`, `generic-2ch.json`, `launchpad-mini-mk3.json`, `virtual-controller.json`
- `scripts/` `validate-mappings.mjs`
- `spikes/midi/` `Cargo.lock`, `Cargo.toml`, `REPORT.md`, `example-2ch.json`
- `spikes/midi/src/` `lib.rs`, `main.rs`
- `spikes/midi/tools/` `virtual-port.ps1`

### Validate

```bash
cargo test -p mint-studio-hardware
node scripts/validate-mappings.mjs
```

<!-- agents:generated:end -->
