# Architecture

Status: **Proposed** ([ADR 0001](adr/0001-architecture.md)); spikes confirm or overturn it. Terms are in the [glossary](glossary.md).

## Shape

```
┌────────────────────────── Tauri 2 app (ui) ──────────────────────────┐
│  Webview: React + TypeScript (panels, docking, themes)                 │
│        ▲ events                  │ commands (typed IPC)                │
│  Rust core ───────────────────────────────────────────────────────────│
│   plugin-host ── supervises ──▶ plugins (separate processes)           │
│   hardware (midir, HID, mappings)     stems (ONNX Runtime + providers) │
│   automix        ▼ commands / events (lock-free rings)                 │
│   engine: audio thread (cpal) – decks, clock, stretch, mixer, cue, rec │
└────────────────────────────────────────────────────────────────────────┘
```

| Domain | Crate / package (planned) |
| --- | --- |
| engine | `crates/engine`, `crates/mix` (extracted from Mint's `mix-rs`: track, grid, stretch, filter, audio, words, song) |
| stems | `crates/stems` |
| hardware | `crates/hardware`, `mappings/` |
| plugin-host | `crates/plugin-host`, `packages/plugin-sdk` |
| sources | `plugins/mint`, `plugins/local-files` |
| automix | `crates/automix` (Mint's `order.rs`, `arrange.rs`, `mash.rs`) |
| ui | `apps/studio` (Tauri + React), `packages/theme`, `packages/ui` |

## Principles

1. **Extension surface before features.** Built-in sources, mappings and themes are plugins using the public contracts.
2. **Message passing only.** The audio thread is isolated; UI, hardware, automix and recorder talk to it through the [protocol](engine-protocol.md).
3. **One clock.** Sample counter in the engine; everything else renders it.
4. **Failure isolation.** Plugins and models run out of process or behind fallbacks; errors are named, never silent.
5. **Hardware acceleration with a floor.** GPU stems and DSP when available, CPU always works, and the app says which it is using.
6. **Cross-platform by trait.** Audio hosts, GPU providers and device APIs sit behind traits with tested fallbacks.

## Reuse from Mint (reference only)

| Mint | Studio |
| --- | --- |
| `services/mix-rs/src/{track,grid,stretch,filter,audio,words,song}.rs`, `vendor/signalsmith-*` | `crates/mix` (engine) |
| `mix-rs/src/{order,arrange,mash}.rs` | `crates/automix` |
| `services/media-rs/src/stems/{mod,models}.rs` | `crates/stems` (adds DirectML, CoreML, CPU fallback) |
| `apps/web/src/browser/mix/*`, `lib/slip*.ts` | UX reference for `apps/studio` panels |
| `packages/client/src/theme.ts`, `DESIGN.md` | theme tokens |
| `docs/plugins.md`, `sign-in-with-mint.md`, `developer-api.md` | source plugin model and the Mint source |
| `apps/desktop` (Electron) | learned from, not inherited |

Licensing: `mix-rs` vendors signalsmith-stretch (MIT); preserve license files. Confirm Mint's own license terms for ported code in an ADR before the first port.

## Spikes that gate the ADR

1. Lowest-latency output across hosts; measured round-trip on this machine.
2. ONNX stem split on GPU with real split times per provider.
3. MIDI input and hot-plug latency.
4. OIDC with PKCE against a Mint server from a desktop loopback client.
