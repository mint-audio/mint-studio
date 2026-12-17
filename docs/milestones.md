# Milestone plan

Status: **Approved by user**. Evidence: [ADR 0001](adr/0001-architecture.md), spike reports in `spikes/`.

Build order follows `dependsOn` in the manifest: contracts first, reviewed, then consumers. Windows is the primary test platform. The user has no controller, so MIDI is tested with a virtual controller until a driver or hardware exists.

## M0 Contracts (contract owners finish and are reviewed first)

| Order | Contract | Owner | Needs from spikes |
| --- | --- | --- | --- |
| 1 | Stem cache layout, provider and benchmark rules | stems | stems report, ADR 0004 |
| 2 | Plugin manifest, SourcePlugin, auth | plugin-host | OIDC report |
| 3 | Engine command and event protocol, output config | engine | audio report, ADR 0003 |
| 4 | Mapping format | hardware | MIDI report |
| 5 | Automix plan | automix | engine protocol |
| 6 | Theme tokens | ui | none |

Each lands as a document plus JSON schema, with one reviewer pass on a narrow question (for example, real-time safety of the command queue). Contracts 1, 2 and 6 are independent and run in parallel.

## M1 Foundations (parallel)

- **engine:** extract `crates/mix` from Mint's mix-rs; WASAPI exclusive backend and cpal elsewhere; one deck playing stems with render-ahead stretch. Done: 60 s clean on Windows at 256 frames, with evidence from the spike harness.
- **stems:** `crates/stems` with `ort`, CUDA/DirectML/CPU, child-process benchmark and cache. Done: 180 s split in 10 s or less on the 3060 through the Rust crate, and a cache hit on second load.
- **plugin-host:** stdio JSON-RPC host, manifest validation, permissions, supervision, host-brokered OIDC. Done: a test plugin crashes and is restarted without affecting the host.
- **hardware:** mapping loader, dispatcher, learn mode, virtual controller harness, DDJ-400 mapping. Done: scripted traces drive engine commands.
- **ui:** Tauri app, Mint theme, dock workspace, settings, plugin manager. Needs the Rust MSVC toolchain on Windows (ask the user first).
- **release:** CI matrix (Windows, macOS, Linux) building and testing the workspace.

## M2 Features

Sources (Local files first, then Mint), library browser, two decks with grid, sync, key, tempo, stem faders and kills, loops, cues and effects, master and cue routing, MIDI learn, automix with manual editing, record and export.

## M3 Hardening

Four decks, Ableton Link and MIDI clock, ASIO, macOS and Linux validation, signing and updates (with the user's authorization), plugin SDK docs and examples.

## Risks and open decisions

1. **Mint audio access:** `/api/v1` has no bearer-token audio endpoint, so the Mint source can browse but cannot play real Mint audio until Mint accepts bearer tokens on its audio route. That is an upstream change the user must request, since Mint is not modified here.
2. **MIDI latency** is unmeasured on real backends; it needs a virtual MIDI driver (for example loopMIDI) or a controller.
3. **macOS, ASIO, CoreML and acoustic round trip** are untested; no hardware is available.
4. **Model licenses** for HT-Demucs and RoFormer are unverified.
5. **Mint license terms** for porting mix-rs code need confirming in an ADR before the first port.
6. **Windows toolchain:** native Windows builds need Rust and Visual Studio Build Tools on the user's PC.
