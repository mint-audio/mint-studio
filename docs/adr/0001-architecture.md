# ADR 0001: Tauri 2, Rust core, web UI

Status: Accepted

## Context

Studio needs low-latency audio, GPU inference, MIDI/HID, out-of-process plugins and Mint's look on Windows, macOS and Linux. Mint ships desktop today as Electron around a web build of its Expo app; Studio's audio and DSP are already Rust (`mix-rs`).

## Decision

- Tauri 2 shell with a Rust core and a React/TypeScript webview. Expo and fully native toolkits are rejected unless a spike shows otherwise (evidence goes below).
- Audio via `cpal` (WASAPI, ASIO, CoreAudio, JACK/ALSA) on a dedicated real-time thread; UI talks to it only through the [engine protocol](../engine-protocol.md).
- Stems via ONNX Runtime with CUDA, DirectML, CoreML or CPU chosen at runtime.
- MIDI via `midir`, HID where needed, declarative [mappings](../controller-mapping.md).
- Plugins out of process, JSON-RPC over stdio, host-brokered auth ([plugin API](../plugin-api.md)).
- Reuse Mint's `mix-rs` as a crate by extraction, not rewrite.

## Consequences

- One Rust workspace plus one npm workspace; lockfiles are single-writer.
- WebView differences (WebView2, WKWebView, WebKitGTK) need checking in `ui`; audio never depends on the webview.
- Plugins cost a process each; startup is lazy.

## Evidence

Spikes ran 2026-12-16 on WSL2 (Ubuntu 26.04, 12 cores) and the user's Windows desktop (RTX 3060, AMD Radeon 760M). Details and commands: `spikes/*/REPORT.md`.

| Spike | Result | Consequence |
| --- | --- | --- |
| Audio | Windows WASAPI exclusive: 128–160 frame buffers (2.7–3.3 ms) clean for 60 s on real devices, with 7–11 ms late wakes. cpal shared mode ignores buffer size (480 frames, ~32 ms). Four decks × four stems of stretch: ~17% mean but up to 208% of a 128-frame budget in bursts. WSL audio adds 30–100 ms. | Rust engine confirmed. Own WASAPI backend (see [ADR 0003](0003-audio-backend.md)); stretch runs on render-ahead workers. |
| Stems | RTX 3060, 180 s track: CUDA HT-Demucs 7.8 s (23×), RoFormer 27 s (6.7×); DirectML RoFormer 48.7 s; CPU HT-Demucs 89 s (2×). HT-Demucs fails on DirectML; RoFormer crashed the Radeon driver. Output matches across providers. | ONNX Runtime confirmed; see [ADR 0004](0004-stem-providers.md). |
| MIDI | WSL has no ALSA sequencer; Windows has no ports or virtual driver. Synthetic dispatch p99 66–575 µs. Real backend latency unmeasured. | midir plus mapping dispatcher confirmed in design only. Needs a virtual MIDI driver or hardware for a real number. |
| OIDC | Passed against a mock Mint. Mint's source allows public loopback clients and dynamic registration; no device code; no bearer-token audio endpoint. | Auth design confirmed. Mint source needs an upstream change for audio (see milestones). |

No spike showed Expo or a fully native toolkit to be better. Tauri 2 stays; the webview is not on the audio path.
