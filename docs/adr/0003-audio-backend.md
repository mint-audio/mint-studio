# ADR 0003: Own WASAPI backend, cpal elsewhere

Status: Accepted

## Context

On Windows, cpal's WASAPI host offers shared mode only, ignores the requested buffer (always 480 frames, ~32 ms reported) and has no exclusive mode. The spike's raw WASAPI probe reached 128–160 frame exclusive buffers on real devices ([audio report](../../spikes/audio/REPORT.md)).

## Decision

- Windows: an engine-owned WASAPI backend with exclusive mode, `IAudioClient3` low-latency shared as fallback, and ASIO when a driver is installed. The default buffer is 256 frames; 128 is opt-in. Devices that fail exclusive mode (virtual cables) fall back to shared.
- macOS and Linux: cpal (CoreAudio, JACK/ALSA, PipeWire) behind the same `OutputBackend` trait, measured on those platforms before claiming numbers.
- Time-stretch and stem mixing render ahead on worker threads into lock-free rings; the callback only sums and copies.

## Consequences

The engine protocol's `output.configure` exposes host, exclusive mode and buffer size, and `output.state` reports the achieved buffer and underruns. Acoustic round trip and ASIO remain unmeasured until loopback hardware or an ASIO driver is available.
