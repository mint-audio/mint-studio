# Stems spike: ONNX stem split on the RTX 3060

Measured 2026-12-16 on the user's machine: Windows 11 desktop (primary) and its WSL2 Ubuntu (same RTX 3060 12 GB, driver 610.88, 12 cores, 15 GB RAM in WSL). The 3060 also drives the desktop, so idle GPU utilisation is 6–30 %. An earlier set of Windows numbers was taken while another GPU-heavy app ran (about 2.6x slower) and was discarded; all numbers below were re-measured with the GPU at baseline.

## Test input and models

- Track: generated, 180.0 s, 44.1 kHz stereo: synthetic bass, drums, pad, plus a looped eSpeak-NG speech clip standing in for the voice. No third-party music. Ground-truth stems are kept for correlation. Generator: `stems-spike gen` (the speech mix was done with ffmpeg; see Reproduce).
- Models and runtimes are exactly Mint's pins from `~/mint/services/mint-launcher/src/sing.rs` (sha256 verified identical):

| Item | Source | License |
| --- | --- | --- |
| HT-Demucs fp16 weights (166 MB), 4 stems | `huggingface.co/StemSplitio/htdemucs-onnx` @ `d54ed9eb`, `htdemucs_fp16weights.onnx` | not stated on the file page; upstream HT-Demucs is MIT. **Verify before bundling.** |
| Mel-Band RoFormer fp16 (464 MB), voice only | `huggingface.co/audiojs/mel-roformer` @ `c1aba02c`, `mel-roformer.fp16.onnx` | verify before bundling (upstream training-code and weights licenses differ) |
| ONNX Runtime 1.32.0 `linux-x64-gpu_cuda13` | github.com/microsoft/onnxruntime releases | MIT |
| CUDA 13 libs: cublas 13.11, cudnn 9.29, cudart 13.5, curand 10.4, nvrtc 13.5 | PyPI `nvidia-*` wheels (Linux and win_amd64) | NVIDIA redistribution EULA; check before shipping |

Mint installs the same via `mint doctor` into a pack folder `<pack>/{demucs,roformer}.onnx` + `<pack>/lib/*.so`, then loads `lib/libonnxruntime.so` with `ort::init_from` (`load-dynamic`) and requires `libonnxruntime_providers_cuda.so` to exist to use CUDA. `LD_LIBRARY_PATH` must contain `<pack>/lib` and `/usr/lib/wsl/lib` (libcuda under WSL); Mint re-execs itself to set it.

## How it was run

- **WSL/Linux, Rust `ort =2.0.0-rc.15`** (`src/main.rs`, a port of Mint's `stems/{mod,models}.rs`: same chunk sizes, fades, FFT layout, CUDA options `conv1d_pad_to_nc1d` + `Heuristic` conv search, Level3 graph opt). Providers: CUDA, CPU.
- **Windows (native, run from `C:\Users\vance\AppData\Local\Temp\mint-studio-spikes\stems`, now deleted):** Rust was not installed on Windows and no Windows cross-compile was attempted, so:
  - CUDA and CPU: Python 3.12 venv with `onnxruntime-gpu 1.32.0` (`win/split.py`, same algorithm, NumPy FFT) plus the Windows CUDA 13 DLLs from the wheels above.
  - DirectML: Node 24 with `onnxruntime-node 1.31.1` (`win/split.js`, same algorithm, JS FFT). **onnxruntime-node on Windows cannot use CUDA** (backend list is compiled in: cpu, dml).
- TensorRT: not tested (needs libnvinfer, not part of Mint's pack; ORT lists `TensorrtExecutionProvider` but no TensorRT libs were installed). CoreML: cannot be tested here (no Mac).
- Split = overlapping chunks with fades, 75 % hop (Mint's Demucs setting; 8 s RoFormer chunk, 343 980-sample Demucs chunk, both fixed by the model). "Steady" = second full split in the same session.

## Numbers (180 s track)

Real-time factor (RTF) = 180 s / steady split time. Peak RAM is process peak working set. Peak VRAM is the increase of whole-GPU `memory.used` (nvidia-smi) over idle, so it includes the CUDA/DML context.

| Platform | Provider / device | Model | Load | First chunk | Steady chunk | Steady split | RTF | Peak RAM | Peak VRAM |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Windows** | CUDA 13 / RTX 3060 (ORT 1.32 Python) | HT-Demucs | 4.4 s | 0.71 s | 0.35 s | **7.8 s** | **23x** | 4.9 GB | 7.3 GB |
| **Windows** | CUDA 13 / RTX 3060 | RoFormer | 2.3 s | 1.0 s | 0.91 s | **27.0 s** | **6.7x** | 1.8 GB | 5.4 GB |
| **Windows** | DirectML / RTX 3060 (ORT 1.31 Node) | RoFormer | 3.8 s | 1.7 s | 1.56 s | **48.7 s** | **3.7x** | 1.6 GB | 5.9 GB |
| **Windows** | DirectML / RTX 3060 | HT-Demucs | n/a | n/a | n/a | **fails** | n/a | n/a | n/a |
| **Windows** | DirectML / Radeon 760M | RoFormer | n/a | n/a | n/a | **fails** (device removed / TDR) | n/a | n/a | n/a |
| **Windows** | CPU, 6 threads (Python) | HT-Demucs | 5.5 s | 2.7 s | 2.8 s | 89 s | 2.0x | 5.5 GB | n/a |
| WSL | CUDA 13 / RTX 3060 (Rust ort) | HT-Demucs | 7.7–15.5 s | 0.7–1.1 s | 0.36 s | 7.9 s | 22.8x | 6.7 GB | 7.3 GB |
| WSL | CUDA 13 / RTX 3060 | RoFormer | 2.3–3.3 s | 0.9 s | 0.84 s | 24.3 s | 7.4x | 1.9 GB | 5.4 GB |
| WSL | CPU, 6 threads | HT-Demucs | 6.7 s | 2.7 s | 3.1 s | 87 s | 2.1x | 8.3 GB | n/a |
| WSL | CPU, 12 threads | HT-Demucs | 7.1 s | 3.5 s | 3.7 s | 98 s | 1.8x | 6.3 GB | n/a |
| WSL | CPU, 6 threads | RoFormer | 2.5 s | 12.7 s | 12.5 s | 357 s | 0.5x | 5.5 GB | n/a |

WSL CUDA with different hops (Demucs): 100 % hop 6.0 s (30x), 75 % 8.0 s (22x), 50 % 11.9 s (15x). Mint's `parts` pipeline (RoFormer for voice, then Demucs on the remainder) costs about 24 + 8 = 32 s per 3-minute track on this GPU (about 5.6x), plus decode/encode.

DirectML device index: 0 = RTX 3060 (confirmed by GPU utilisation and VRAM), 1 = Radeon 760M. DirectML failures:

- Demucs fp16 on DML, both devices, every optimisation level: `DmlFusedNode_0_1 ... 8007000E Not enough memory resources` while the 3060 has 10 GB free. With optimisation disabled it hangs. The export is not DirectML-usable as is; it needs a different export (fp32 or a DML-friendly graph) or only RoFormer on DML.
- RoFormer on the Radeon 760M (0.5 GB dedicated, shared memory): `887A0007` device hung/removed (TDR) in two separate attempts. Do not retry in automated benchmarks without a watchdog; the display driver reset.
- A node process hung from a failed run held the GPU at 100 % until killed; the benchmark runner must run each provider in a child process with a timeout that kills the whole process.

## Correctness

Synthetic mix of voice (speech), drums, bass and pad. Identical on every platform and provider (differences below the third decimal):

- HT-Demucs: sum of the 4 raw model stems vs input: SNR 31.9–32.1 dB (the model is not exactly additive; Mint's `rest = input − voice − drums − bass` makes the 4 stems sum to the input exactly, max abs error 1.2e-7 measured). Correlation with ground truth: voice 0.994, drums 0.968, bass 0.977, rest 0.945. Energy: voice −24.9, drums −24.6, bass −25.0, rest −35.5 dB RMS (input −19.5 dB); the pad is correctly the quiet stem.
- RoFormer: voice correlation 0.998 and level −24.9 dB (equal to the true voice); output identical on CUDA, DirectML and CPU.
- Stems written to `data/*.wav` (git-ignored) for listening.

## How the GPU is chosen and shared in Mint

- `mint-media split <demucs|roformer|parts> <pack> <song> <out>` is a short-lived process per song, so VRAM and RAM return to the OS when it ends (Demucs takes several GB). One split per process; the launcher/server queues songs.
- First graphics card only (`nvidia-smi --query-gpu=name,driver_version,memory.total` first line); needs driver >= 580 (CUDA 13) and >= 5500 MB; otherwise RoFormer is refused and the user is told to choose `demucs` or `basic`. CUDA is used if `libonnxruntime_providers_cuda.so` exists in the pack and fails with a message otherwise (`error_on_failure`), there is no silent per-op fallback to CPU.
- Threads: `available_parallelism / 2` (half the machine stays free for playback). `--check` runs one silent chunk twice and extrapolates seconds per typical 210 s song. That is the existing first-run benchmark.
- The GPU is shared with other apps: here the desktop alone keeps it at 6–30 %, and a heavy app made the same split 2.6x slower. Studio runs on the same GPU as the UI and any visualiser, so the benchmark result must be re-measured, not trusted forever.

## What Studio needs

1. **Provider list** per OS, tried in order, each probed in a **child process** with a timeout (a DML failure here hung a process, and TDR can reset the display): Windows CUDA → DirectML → CPU; Linux CUDA → CPU; macOS CoreML → CPU (untested). CPU is always last. A provider that fails to load, errors on the first chunk, or whose benchmarked RTF is below CPU RTF is skipped and the reason stored.
2. **First-run benchmark**: per (provider, device, model) run one chunk twice (as `--check`), store `{provider, device name, driver, ort version, model sha, first_chunk, steady_chunk, projected_rtf, date}` in the cache dir; recompute when driver, ORT version or model changes, or when a split runs more than about 2x slower than predicted. Show "accelerating on <provider/device>, <N>x real time" in settings.
3. **Model per provider**: Demucs (voice/drums/bass/rest) works on CUDA and CPU only with the current export; RoFormer works on CUDA, DML (3060) and CPU but is voice-only and 3x slower than Demucs on CUDA. A DML-capable 4-stem model is a gap. For AMD/Intel GPUs on Windows the fallback today is CPU Demucs at about 2x real time.
4. **One split per GPU at a time**, a GPU lock file in the cache dir (Studio and Mint-launcher style), cancel leaves no `done`.
5. **Memory**: Demucs needs about 7.3 GB VRAM and 5–7 GB RAM; RoFormer 5.4 GB VRAM and 2 GB RAM. On a 12 GB card with a desktop using 1–2 GB that fits, but not 8 GB cards with Demucs; check free VRAM before choosing the model and fall back to RoFormer + CPU or to smaller overlap.

## Recommended settings

- Chunk: model-fixed (Demucs 343 980 samples = 7.8 s, RoFormer 8 s). Do not change; tune only the hop.
- Hop (overlap): 75 % of the chunk by default (22x on CUDA). Offer 100 % ("fast", 30x, no overlap; seams possible) and 50 % ("best", 15x). RoFormer in Mint's `parts` uses 75 %.
- CUDA options: `conv1d_pad_to_nc1d=1`, `cudnn_conv_algo_search=HEURISTIC` (without them the 4096-wide convolutions take minutes), graph optimisation Level3/ENABLE_ALL.
- Threads: 6 on a 12-core machine for CPU (12 threads was slower: 98 s vs 87 s). On GPU the thread count is irrelevant.
- DirectML: `enable_mem_pattern=false`, sequential execution (ORT requirement).
- Keep the original single-shot process model: load ≈ 2–8 s (15 s on a cold WSL file cache), so a batch of songs should reuse one session (the first chunk is about 1 s of warm-up).

## Cache layout: confirmation of `docs/stems.md` and suggested text changes

The layout `<cache>/stems/<track-hash>/<model-id>/{stems.flac|wav, meta.json, done}` holds up. Suggested changes (not applied; `docs/stems.md` is owned elsewhere):

- `meta.json`: add `provider`, `device`, `ort_version`, `model_sha256`, `hop_percent`, `split_seconds`, `rtf`, so the UI can show provider and RTF per track.
- State that Mint's `parts` output (RoFormer then Demucs) and Demucs-only output are different `model-id`s (`roformer+htdemucs`, `htdemucs`), because the stem quality differs.
- Four stereo stems of 3 minutes are about 127 MB as 16-bit wav (32 MB per stem); flac is recommended on disk and Mint uses one 8-channel Opus at 640 kbit/s for streaming.
- Add a `bench.json` (provider benchmark results) beside `<cache>/stems/`, not inside a track directory.
- Add `Splitter` error kinds `ProviderLoadFailed{provider, reason}`, `ProviderTimeout`, `OutOfMemory` so fallback is explicit.
- The note "DirectML" in the doc should say: Demucs fp16 fails, RoFormer works on NVIDIA only (AMD 760M TDR) in this spike.

## Windows DirectML / user-run plan

Done on the user's machine (no admin, no installs outside the temp dir, which was deleted afterwards, and no driver or system changes): CUDA, DirectML and CPU as above. Remaining for the user, in a Studio build rather than this spike:

1. Ship the benchmark as `mint-studio stems bench` writing `bench.json`, run each provider as a child process with a 120 s timeout.
2. Ask the user to run it on: the AMD 760M alone (disable nothing, just select device 1) with a DML-friendly model; an Intel GPU if available; and a machine with a smaller NVIDIA card (8 GB) to confirm the VRAM fallback.
3. macOS CoreML is untested: needs a Mac user to run the same bench.
4. Open item: an ORT build with both CUDA and DirectML (`onnxruntime-node` cannot do CUDA; the Rust `ort` crate can load either DLL with `load-dynamic`, so Studio should do what Mint does: ship the CUDA runtime pack on NVIDIA and the DirectML pack otherwise).

## Reproduce

```bash
cd spikes/stems
# 1. fetch models + runtime (URLs and sha256 in ~/mint/services/mint-launcher/src/sing.rs); put them in pack/:
#    pack/demucs.onnx, pack/roformer.onnx, pack/lib/{libonnxruntime*.so*, libonnxruntime_providers_{shared,cuda}.so,
#    libcublas*.so.13 libcudnn*.so.9 libcudart.so.13 libcurand.so.10 libnvrtc*.so.13}
cargo build --release
export LD_LIBRARY_PATH=$PWD/pack/lib:/usr/lib/wsl/lib
B=target/release/stems-spike
$B gen x pack data/track.wav data                  # synthetic 180 s mix + truth_*.wav (voice is replaced by espeak-ng speech, see below)
$B demucs cuda pack data/track.wav data 6 75       # model provider pack track out-dir threads hop%
$B roformer cuda pack data/track.wav data
$B demucs cpu pack data/track.wav data 6 75
```

Voice stand-in used for the numbers above: `espeak-ng -v en-us+f3 -s 120 -p 60 -w data/speech.wav "..."`, looped to 180 s with ffmpeg, scaled by 0.8 as `truth_voice.wav`, then `amix=normalize=0` of the four truth stems into `track.wav`.

Windows: copy `win/split.py` (needs `uv venv --python 3.12`, `uv pip install onnxruntime-gpu numpy`, and the win_amd64 NVIDIA wheels' DLLs in one folder passed as the last argument) or `win/split.js` (`npm i onnxruntime-node`; DirectML only) with the models and track to a native Windows directory and run `python split.py <demucs|roformer> <cuda|dml|cpu> <device> track.wav models 6 75 <dll-dir>` or `node split.js <model> dml <device> track.wav models 6 75`.

## Blockers and caveats

- Model licenses are unverified (see table); check before bundling or redistributing.
- Windows numbers come from Python/Node harnesses with the same algorithm, not the Rust binary; the WSL Rust and Windows Python CUDA numbers agree within 5 %, which suggests the harness overhead is small.
- Demucs on DirectML and anything on the AMD 760M failed; no Intel GPU, TensorRT, ASIO or CoreML measurements.
- Synthetic mixes validate additivity and separation of simple sources only, not quality on real music.
- The audio and MIDI items in the lead's message belong to other spike agents; only stems was done here.
