# MIDI input spike (midir 0.10.4)

Owner: `hardware`. Standalone cargo project; nothing outside `spikes/midi/` changed.

## Commands

```bash
cd spikes/midi
cargo test                                            # 9 tests: parse, 7/14-bit, relative modes, shift, learn, validation path, hot-plug diff, 24ppqn BPM
cargo run --release                                   # enumerate, midir loopback attempt, synthetic bench, scripted hot-plug
cargo run --release -- ports | listen [map.json] | learn [map.json] | watch [secs]
rustup target add x86_64-pc-windows-gnu && sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu  # -> target/x86_64-pc-windows-gnu/release/midi-spike.exe (4.5 MB, builds clean, WinMM backend)
```

## Environment finding: real ALSA backend is NOT available in this WSL2

- Kernel `6.18.58.1-microsoft-standard-WSL2`: `/proc/config.gz` has `# CONFIG_SND_SEQUENCER is not set`, `CONFIG_SND=m` only; `/dev/snd` contains just `timer`; no `/proc/asound`.
- `modprobe snd-seq` fails: module not found. So there is no `/dev/snd/seq`, hence no `snd-virmidi`, no ALSA virtual ports.
- midir result: `ALSA lib seq_hw.c: open /dev/snd/seq failed` then `MIDI support could not be initialized` for both `MidiInput::new` and `MidiOutput::new`. Fixing needs a custom WSL kernel with `CONFIG_SND_SEQUENCER` (+ `SND_VIRMIDI`) or usbipd passthrough of a real device; out of scope.
- Installed for build only: `libasound2-dev`, `pkg-config`, `alsa-utils`, `gcc-mingw-w64-x86-64`.

## Numbers (this machine, release build)

**Real midir backend latency: NOT MEASURED** (see above). The `midir_bench` code (virtual input port + connected output, 10 000 note-ons, timestamp at send vs. in callback) is implemented and runs automatically wherever ALSA seq exists (native Linux, or a custom WSL kernel).

Fallback, synthetic stream (20 000 mixed messages: note on/off, 7-bit CC, 14-bit MSB/LSB pair, relative encoder, pitch bend, clock; 50 µs pacing; sender stamps → bounded channel → receiver thread decodes + dispatches against the example mapping):

| min | median | p99 | p99.9 | max |
| --- | --- | --- | --- | --- |
| 0.2 µs | 24.5 µs | 66.1 µs | 914 µs | 1461 µs |

This covers only thread handoff + decode + dispatch (12 500 commands produced). It does **not** include the kernel/driver/USB path, ALSA/WinMM callback scheduling, or controller firmware latency. The p99.9/max tail is WSL2/OS scheduler jitter in a non-realtime thread. Conclusion: the software we own is negligible (tens of µs); budget is dominated by the OS backend, which must be measured on the user's Windows box and native Linux/macOS.

## What was implemented (`src/lib.rs`)

- `Decoder`: bytes → `Msg` (note on/off with vel-0 = off, CC, **14-bit pairing** CC n (0–31) + n+32 → `Cc14`, pitch bend 14-bit, clock/start/stop/continue). `ClockTracker`: 24 ppqn → BPM (test: 120.0 ±0.1).
- `Mapping` parses the exact example in docs/controller-mapping.md (extended in `example-2ch.json` with cc14, relative modes, pitch bend). `Dispatcher::new` validates everything first and rejects with the failing path (e.g. `inputs[3].on: bad channel…`), never half-applied.
- Dispatch: `on` → `{name, args, value}`; `scale.range` + `linear|log|detent`; `mode` `relative-twos|binary|signed` (→ signed deltas); `shift` alternate command when `Dispatcher.shift` is set.
- Learn: `start_learn()`, next non-clock, non-note-off message is captured and rendered as an `on` string (`midi:cc:ch3:0x10`).
- Hot-plug: midir has **no** port-change notification on any backend; `PortWatcher` polls `ports()` (250 ms in `watch`) and diffs. Scripted demo shows add → mapping loaded, remove → mapping disabled/state dropped, re-add → reloaded. Real add/remove was not exercised (no device/ALSA). Open `MidiInputConnection`s must be dropped on removal; on WinMM a vanished device can otherwise keep a handle open.

## Windows results (primary platform; run natively from `C:\Users\vance\AppData\Local\Temp\mint-studio-spikes\midi\` via WSL interop)

- `midi-spike.exe ports` (WinMM): **0 input ports**. No controller, no virtual MIDI driver (no loopMIDI/rtpMIDI process or ports), so **real WinMM latency could not be measured**. Nothing was installed. WinMM via midir cannot create virtual ports anyway; a loopback needs loopMIDI or similar, which needs a driver install (not done).
- `watch 2` saw no events (no ports). Scripted hot-plug demo identical to Linux.
- Synthetic dispatch on Windows (20 000 messages, same harness): min 0.3 µs, **median 9.9 µs**, p99 574.7 µs, p99.9 1816 µs, max 2581 µs. Median is better than WSL (24.5 µs) but the tail is worse (Windows ~15 ms default timer/scheduler jitter on a non-realtime thread). Still excludes WinMM callback and USB path.
- To measure for real later: someone installs loopMIDI (user decision), then add a Windows send-to-port mode; or run with any physical controller: `.\midi-spike.exe listen`.

## Recommendation: no controller owned

- Ship the **Pioneer DDJ-400** mapping first (class-compliant, official MIDI message list, widely owned), validated against the schema and the spike's decoder/dispatcher.
- Software **virtual controller test harness**: a small tool/UI (or JSON script) that emits the same byte streams a mapping expects (play, jog ticks, 14-bit faders, shift, clock) into the dispatcher directly (as in the synthetic bench) and, where a virtual port exists (ALSA seq on Linux, IAC on macOS, loopMIDI on Windows), through the real midir path. CI can then replay recorded message traces per mapping and assert the resulting engine commands, with no hardware.

## Gaps vs. docs/controller-mapping.md (recommended changes, as text)

1. Define `on` precisely: kinds `note-on|note-off|cc|cc14|pitch-bend|aftertouch|program|clock|sysex`; channel `ch1–16` or `any`; hex/decimal number; pitch bend has no number. `cc14` (MSB number 0–31, LSB = +32) is needed; MSB-first vs LSB-first ordering and NRPN should be stated.
2. Note-off: a button release is note-on vel 0 or real note-off; specify that both normalise to one `note-off` key, plus a `press`/`release` trigger (and hold/toggle) so one entry can bind both.
3. `shift`/`layers`: define the modifier input (`"shiftInput": "midi:note-on:ch1:0x20"`, per-deck vs global, hold vs latch). The spec says "while a modifier input is held" but names none.
4. `value` semantics: say what the command receives (normalised 0–1 then scaled; relative modes → signed integer step; add `scale.invert`, `deadzone`, jog `sensitivity`). Define `relative-binary`/`signed` unambiguously (sign-magnitude vs offset-64 variants differ per vendor) and add `relative-offset` (64 = zero).
5. Soft takeover/pickup for absolute faders after layer/deck change; document or leave to engine.
6. `match`: add `priority`, multiple ports per device (many controllers expose 2+ MIDI ports; separate in/out names on WinMM vs ALSA differ, e.g. `MIDIIN2 (…)` on Windows), and a `portIndex`.
7. Outputs: LED values need `channel`, plus `blink`/RGB palette; out port selection; init SysEx/"send on connect".
8. Hot-plug: state that detection is polling (midir has no events), the interval, that removal must release held buttons/cancel shifts and jogs, and that the reconnect re-sends LED state.
9. Validation errors should use JSON-pointer paths (our spike reports `inputs[3].on`).

## HID feasibility (not built)

- `hidapi` crate (or `hid`-rs/`nusb` for raw) works on all three OSes; Windows needs no driver for class HID, but vendor-driver/WinUSB-claimed devices (NI Traktor Kontrol S-series in "native" mode) can't be opened concurrently with NI's driver. Linux needs udev rules for `/dev/hidraw*` access; macOS may prompt for Input Monitoring.
- Controllers needing HID/handshake (not plain MIDI): NI Traktor Kontrol S2/S3/S4 (HID + USB bulk for displays/jog LEDs), Kontrol F1/X1 (HID), Pioneer DDJ-1000/FLX10/SZ (MIDI works, but jog displays and some LEDs need vendor SysEx init), Pioneer XDJ-RX/CDJ (HID/Pro DJ Link), Denon Prime (network/StageLinQ), Serato-only hardware (SysEx handshake, e.g. Rane/older Numark "Serato" mode). Plain class-compliant MIDI: Pioneer DDJ-400/200/FLX4/SB3, Numark Mixtrack/Party Mix, Hercules Inpulse, Akai APC/LPD8, Korg nanoKONTROL.
- Hence the `script` entry (handshake/init bytes) is needed for these; for first release, support the plain MIDI list and treat HID as a later `transport: hid` input kind (`hid:report:<id>:<byte>:<mask>`).

## Controllers whose published maps could ship first

(Licensing of Mixxx maps is GPL-2.0+; re-derive from the manufacturer's published MIDI implementation charts instead, or confirm licence in an ADR.)

1. **Pioneer DDJ-400** — hugely popular, class-compliant, official MIDI message list published by Pioneer DJ; also exists in Mixxx.
2. **Hercules DJControl Inpulse 200/300** — class-compliant, MIDI chart published by Hercules.
3. **Numark Mixtrack Platinum FX / Party Mix** — MIDI, simple; published by Numark (confirm with the user's actual model first).

## Not proven / next steps

- Real midir latency (needs ALSA seq kernel, native Linux or Windows run).
- Real hot-plug event (only scripted + polling code).
- Windows WinMM with a real controller or virtual port (exe runs; no ports exist on the desktop).
- Output (LED) path and SysEx.
