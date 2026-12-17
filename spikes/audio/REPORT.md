# Audio output latency spike (engine)

Everything below was measured; commands are in each section. Windows numbers are primary (the user's desktop); WSL numbers are secondary.

## Machine
- Windows 11 Home, AMD Ryzen 5 8600G (12 threads), real audio: USB headset dongle "Fractal Scape" (default output), Oculus Virtual Audio Device, HD Audio S/PDIF, NVIDIA HDA (LG monitor), VB-Audio Virtual Cable. No ASIO driver installed (`HKLM\SOFTWARE\ASIO` and `WOW6432Node\ASIO` absent).
- WSL2 Ubuntu on the same box (kernel 6.18, WSLg PulseAudio `RDP Sink`; `/dev/snd` has no cards, ALSA only sees `null`). Host was shared with other agents (load average 9–14), so WSL numbers are noisy.
- Rust 1.100, cpal 0.18.2, release builds. Windows exe cross-built on WSL (`cargo build --release --target x86_64-pc-windows-gnu`, mingw-w64) and run from `C:\Users\vance\AppData\Local\Temp\mint-studio-spikes\audio\` via powershell.exe.

## Tool
`cargo run --release` (in `spikes/audio`) = `list` + `sweep` on every host + 60 s `soak` + software `loopback` + `stretch`. Subcommands: `list`, `sweep --host H --device N --sweep-secs S`, `soak --host H --buffer N --secs S`, `loopback`, `stretch`, and (Windows only) `wasapi-raw --device N --sweep-secs S`, which uses raw WASAPI for what cpal does not expose: IAudioClient3 minimum shared period and event-driven exclusive mode, with MMCSS "Pro Audio". Output = 440 Hz sine + 2 Hz click + a synthetic WAV loop (`data/test.wav`, generated). Callback timestamps are written into preallocated atomics (no allocation or locks in the callback). Raw logs: `results.txt` (WSL), `results-windows-raw.txt`, `results-windows-soak.txt`.
`dist/mint-audio-spike.exe` is the Windows binary for the user to re-run.

## Windows: output side (primary)
"period" = wall time between callbacks. "late" = period > 2x nominal. No hardware loopback exists (the VB-Cable is virtual, and no loopback capture was wired up), so these are **output-side numbers only**: buffer, callback cadence, jitter, starvation, and the driver's reported latency. They are not acoustic round-trip.

| Host / mode | Device | Buffer (frames @48k) | Period median / sd / p99 / max (ms) | Reported latency | Run | Underruns / late |
|---|---|---|---|---|---|---|
| cpal WASAPI shared | USB dongle (default) | 480 (any requested 32–2048 ignored) | 10.00 / 0.42 / 10.88 / 21.04 | 31.9 ms | 60 s | 0 xrun, 1 late |
| cpal WASAPI shared | HD Audio S/PDIF, NVIDIA HDA, VB-Cable | 480 | 10.0 / 0.2–1.5 / ≤19 / ≤20 | 31.9–41.9 ms | 6 s x 8 sizes | 0 |
| raw WASAPI shared, IAudioClient3 min | USB dongle, NVIDIA HDA, Oculus, VB-Cable | 480 (min = default = 480: driver offers no small period) | 10.00 / 0.4 / 10.9 / 14.8 | – | 60 s (dongle) | 0 |
| raw WASAPI shared, IAudioClient3 min | **HD Audio S/PDIF** | **128 (2.67 ms)**, engine buffer 280 (5.8 ms) | 2.67 / 0.09 / 2.93 / 6.88 | – | 60 s | 0 starved, 1 late |
| raw WASAPI **exclusive**, event | USB dongle | **144 (3.0 ms)** | 3.00 / 0.07 / 3.08 / 7.23 | 3.0 ms | 60 s | 0 starved, 2 late |
| raw WASAPI exclusive | HD Audio S/PDIF | **128 (2.67 ms)** | 2.67 / 0.12 / 2.91 / 11.32 | 2.67 ms | 60 s | 0 starved, 5 late |
| raw WASAPI exclusive | NVIDIA HDA | 160 (3.33 ms) | 3.33 / 0.07 / 3.55 / 3.77 | 3.33 ms | 6 s | 0 |
| raw WASAPI exclusive | Oculus virtual | 144 (3.0 ms) | 3.00 / 0.55 / 4.27 / 5.02 | 3.0 ms | 6 s | 0 |
| raw WASAPI exclusive | VB-Cable (virtual) | 144 | 15.4 – driver delivers 10 ms+ chunks | – | 6 s | 384 late: unusable |

Findings:
- **cpal 0.18 on WASAPI ignores `BufferSize::Fixed`**: always the engine period (480 frames, 10 ms) with 32 ms reported latency in shared mode. It has no exclusive mode and does not use IAudioClient3. Low latency on Windows therefore needs either cpal's `asio` feature (needs an ASIO driver, absent here) or our own WASAPI layer (done in `src/wasapi.rs`, ~150 lines, works).
- **Exclusive mode works on every real device here, at 2.67–3.33 ms (128–160 frames)**, cleanly for 60 s. Stream latency reported = buffer (no extra engine). Rare single late wakes (7–11 ms) appeared in 60 s runs even with MMCSS; a 128–144 buffer has no slack for those, so exclusive wants ≥ 2 periods of headroom (256 frames) in the product.
- IAudioClient3 low-latency **shared** only helps where the driver exposes small periods: the Intel/Realtek-class HD Audio device offers 128 frames (min), fundamental 32. USB, NVIDIA HDA and virtual devices expose only 480.
- Exclusive blocks other apps on that device, and the sample format is device-native (16-bit int worked; shared uses float32). Needs conversion.
- Virtual cables: do not use exclusive.

## WSL2 / PulseAudio (secondary, 8 s per size; soak 60 s)
Via cpal's native `pulseaudio` host. The ALSA host only exposes `null` (no cards; `list` shows it; opening `default` fails). No JACK/PipeWire installed.

| Requested | Callback frames (median) | Period median / sd / p99 / max (ms) | late(>2x) | xrun errors | Reported latency |
|---|---|---|---|---|---|
| default | 53248 (!) | 1090 ms bursts | – | 0 | 2881 ms |
| 32 | 44 | 0.98 / 0.52 / 3.41 / 14.5 | 243 / 7538 | 0 | 31.6 ms |
| 64 | 66 | 1.88 / 0.72 / 4.02 / 11.7 | 112 / 4578 | 0 | 33.8 ms |
| 128 | 132 | 3.02 / 0.68 / 5.19 / 10.9 | 18 / 2514 | 0 | 34.6 ms |
| 256 | 264 | 6.00 / 0.82 / 8.65 / 16.2 | 4 / 1317 | 0 | 51 ms |
| 512 | 528 | 11.83 / 0.81 / 14.8 / 19.6 | 0 / 675 | 0 | 51 ms |
| 1024 | 1036 | 23.4 / 0.9 / 25.5 / 30.5 | 0 / 341 | 0 | 58 ms |
| 2048 | 2068 | 46.7 / 0.7 / 48.7 / 49.4 | 0 / 172 | 0 | 78 ms |
| 256, 60 s soak | 264 | 6.01 / 1.05 / 9.89 / 21.15 | 49 / 9829 | 0 | 97.6 ms |

WSLg adds roughly 30–100 ms of RDP/Pulse transport, and the default buffer is huge. WSL is useful only for functional development, not latency work. The software "loopback" through the sink monitor was unreliable (median 5.7 ms but mean 56 ms, sd 155 ms): the monitor taps before the device buffer and delivers in bursts, so it is **not** a round-trip measurement and is not used.

## Time-stretch cost (mix-rs signalsmith shim, copied to `vendor/`)
`stretch` runs 4 stems x stereo through `mint_stretch_run` per deck, serial, in one callback, 3000 callbacks after 200 warm-up, at 0.9x/1.0x/1.1x. Percent of the callback's time budget (frames/rate). "win4096" = worst average over about 4096 frames, i.e. what a worker thread with that much render-ahead must sustain.

Windows native (`stretch-results` in `results-windows-soak.txt`):

| Deck(s) | Frames | mean % | p99 % | max % | win4096 % | callbacks over budget |
|---|---|---|---|---|---|---|
| 1 | 128 | 3.4–4.0 | 30–43 | 49–54 (64 @48k) | 4.6–6.2 | 0/3000 |
| 1 | 256 | 3.4–3.9 | 18–23 | 26–37 | 5–7 | 0 |
| 1 | 512 | 3.4–3.9 | 10–13 | 14–17 | 5.5–6.8 | 0 |
| 2 | 128 / 256 / 512 | 8.3 / 8.0 / 8.2 | 81 / 40 / 23 | 111 / 58 / 27 | 13 / 11 / 13 | 6 / 0 / 0 |
| 4 | 128 / 256 / 512 | 16.7 | 155 / 80 / 42 | **208** / 107 / 51 | 24.5 / 25 / 24 | 348 / 4 / 0 |

Sample rate (44.1 vs 48 kHz) and speed (0.9–1.1) make no material difference. WSL on the loaded host: mean 8–10 % per deck, max up to 4–9x budget (contention), so Windows is the reference.

Takeaway: the average is cheap (about 4 % of one core per deck of 4 stems; 17 % for four decks), but the cost is **bursty** (signalsmith processes a block every 25 ms hop, a 5–15x spike over the mean). At 128 frames, a single callback hits 50 % of its budget for one deck, and about 2x for four decks serially, so inline stretching in a 128-frame callback is not safe. It is fine at 512 for up to 4 decks (max 51 %), marginal at 256.

## What is NOT measured
- True acoustic / loopback round trip (needs a loopback cable or interface; none available). Numbers are driver-reported and callback cadence only.
- ASIO: no driver installed; the `asio` cargo feature is wired but untested (needs ASIO SDK + LLVM, and ASIO4ALL/FlexASIO or vendor driver). FlexASIO could be tried by the user.
- macOS CoreAudio, Linux ALSA hardware, JACK, PipeWire.
- DSP under load: callbacks do synth only, not full 4-deck mixing/FX; stretch was measured separately, not in the real callback with other threads.
- Reported latency excludes DAC/USB/OS-mixer extras beyond what the driver reports.

## Recommendation
- Own a thin `OutputHost` trait in `crates/engine`: cpal for macOS/Linux, and **own WASAPI backend on Windows** (exclusive + IAudioClient3 shared) built on the `windows` crate, because cpal cannot set buffer size or use exclusive on WASAPI. Keep cpal-WASAPI shared as fallback. Add ASIO (cpal `asio`) as an opt-in when a driver is found.
- Buffer defaults: Windows exclusive 256 frames @48k (5.3 ms) with a "low" option of 128 (2.67 ms; clean over 60 s here but with rare 7–11 ms wake outliers); Windows shared 480 (10 ms, fixed) or IAudioClient3 min where exposed (128); macOS CoreAudio 256 (settable 64–512); Linux ALSA/JACK/PipeWire 256, 128 on JACK/PipeWire with RT priority. Pulse-only is 512+. Never fall back below 256 on virtual devices.
- Use MMCSS "Pro Audio" (or audio_thread_priority) on the callback thread; confirm via the reported `output.state`.
- Real-time design: never run stretch inline for more than 2 decks at <512 frames. Run per-deck stems+stretch on worker threads rendering ahead into SPSC rings (≥ 1 STFT hop + one callback, ≈ 2048–4096 frames, `win4096` ≤ 25 % for 4 decks), and let the audio callback only mix ring data, gains, EQ, and cue routing. Put position/seek changes in the ring as epoch-tagged commands to keep the sample counter authoritative. The measured jitter budget: handle a 7–11 ms scheduling outlier, so ring lead must exceed it.
- Preallocate everything (stretchers, scratch) and create/destroy stretchers off-thread; `mint_stretch_new` allocates.
- Format: process in f32 / 48 kHz stereo pairs; convert at the edge (exclusive devices: i16/i24/i32). Open the device at its native rate and resample the engine to it only if needed.
- Measure per-device at runtime: expose min/default/exclusive periods in `output.state`.

## Suggested changes to `docs/engine-protocol.md` (text only)
- `output.configure`: add `mode: "shared" | "exclusive" | "asio"` (Windows), `bufferFrames` as a request that the engine may round (report the granted value), `sampleRate`, and `sampleFormat?` (exclusive only). Add a `capabilities` query returning, per device, `{ host, modes, minFrames, defaultFrames, supportedRates, exclusiveFormats }`, because cpal-style ranges are wrong on WASAPI (it claims 8000 Hz / 80 frames).
- `output.state` event: add `mode`, `requestedFrames`, `grantedFrames`, `reportedLatencyMs`, `callbackLateCount`, `starvedCount`, `renderAheadFrames`. Say that `measuredRoundTrip` is null unless a loopback was calibrated (we cannot measure it without hardware).
- Add event `output.xrun { count, worstWakeMs }` and command `output.calibrate` (play click, expect loopback input) for user-owned interfaces.
- Rules section: state that time-stretch and stem decode run on worker threads that feed the callback by SPSC ring with a stated render-ahead; the callback performs only mixing.
- Open questions: close the "buffer sizes per host" item with the table above; remaining are ASIO, CoreAudio, JACK, PipeWire.
