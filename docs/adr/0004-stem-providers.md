# ADR 0004: Stem model and provider policy

Status: Accepted

## Context

[Stems report](../../spikes/stems/REPORT.md), 180 s track on the RTX 3060: CUDA HT-Demucs 7.8 s, RoFormer 27 s; DirectML RoFormer 48.7 s; CPU HT-Demucs 89 s. HT-Demucs fails on DirectML; RoFormer on DirectML crashed the AMD Radeon 760M's driver; a failed run left a process holding the GPU.

## Decision

- Default model HT-Demucs on CUDA; RoFormer as the quality option. DirectML is allowed only for models that pass the first-run benchmark. CPU is the fallback and the tested floor (HT-Demucs, 2× real time).
- The first-run benchmark runs each provider in a **child process with a timeout and watchdog**, never in the app process, and records the result per device. A provider that crashes, times out or fails is blacklisted for that device until the driver changes.
- Integrated or secondary GPUs are not used unless the benchmark passes for them.
- Model licenses are verified before bundling; models download on demand.

## Consequences

`docs/stems.md` gains the benchmark, blacklist and child-process rules. Stem splitting needs ~7 GB VRAM for HT-Demucs; lower-VRAM GPUs get chunked or CPU runs. DirectML and CoreML are untested for HT-Demucs; CoreML needs a Mac.
