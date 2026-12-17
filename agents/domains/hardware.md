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

### Owned files (60)

- `crates/hardware/` `Cargo.toml`
- `crates/hardware/src/` `catalog.rs`, `curve.rs`, `dispatch.rs`, `engine_link.rs`, `feedback.rs`, `learn.rs`, `lib.rs`, `mapping.rs`, `message.rs`, `mux.rs`, `ports.rs`, `registry.rs`, `runtime.rs`, `sink.rs`, `value.rs`
- `crates/hardware/src/bin/` `harness.rs`
- `crates/hardware/tests/` `engine.rs`, `hotplug.rs`, `loader.rs`, `traces.rs`
- `docs/` `controller-mapping.md`
- `mappings/` `generic-2ch.json`, `virtual-controller.json`
- `schemas/` `mapping.schema.json`
- `schemas/fixtures/mapping/invalid/` `cc-decimal-out-of-range.json`, `cc14-number-out-of-range.json`, `center-without-detent-curve.json`, `channel-out-of-range.json`, `control-typo.json`, `detent-without-detent-curve.json`, `duplicate-input.json`, `duplicate-layer.json`, `hid-match.json`, `id-too-long.json`, `input-to-read-only-path.json`, `layer-modifier-not-note.json`, `long-press-too-short.json`, `missing-match.json`, `note-out-of-range.json`, `output-from-write-only-path.json`, `output-value-out-of-range.json`, `output-with-two-encodings.json`, `output-without-encoding.json`, `sysex-data-byte-out-of-range.json`, `unknown-control-path.json`, `unknown-curve.json`, `unknown-relative-mode.json`, `usb-id-not-hex.json`, `wrong-schema-version.json`
- `schemas/fixtures/mapping/valid/` `generic-2ch.json`, `virtual-controller.json`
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
