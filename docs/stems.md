# Stems

Contract owner: `stems`. Status: **Contract v1 (reviewed: no)**. Evidence: [stems spike report](../spikes/stems/REPORT.md), [ADR 0004](adr/0004-stem-providers.md), [ADR 0006](adr/0006-neural-beat-and-key-analysis.md).

Splits a track into four stems (`voice`, `drums`, `bass`, `rest`) once, caches the result by decoded audio, and tells the user what is accelerating. Schemas: [`stem-model`](../schemas/stem-model.schema.json), [`stem-analysis-model`](../schemas/stem-analysis-model.schema.json), [`stem-cache-meta`](../schemas/stem-cache-meta.schema.json), [`stem-benchmark`](../schemas/stem-benchmark.schema.json), [`stem-event`](../schemas/stem-event.schema.json), [`stem-error-code`](../schemas/stem-error-code.schema.json), [`stem-sources`](../schemas/stem-sources.schema.json), [`stem-runtime-pack`](../schemas/stem-runtime-pack.schema.json), [`stem-provision-status`](../schemas/stem-provision-status.schema.json), [`stem-provision-event`](../schemas/stem-provision-event.schema.json), [`stem-first-run`](../schemas/stem-first-run.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`.

## Splitter interface

```rust
trait Splitter {
    fn id(&self) -> &str;   // cache model-id: "htdemucs", "roformer+htdemucs"
    fn split(&self, input: &PcmBuffer, opts: &SplitOptions, ctl: &SplitControl) -> Result<Stems, SplitError>;
}
struct SplitOptions { hop_percent: u8 /* 50 | 75 | 100 */, provider: Option<Provider> /* None = policy */ }
struct SplitControl { progress: Box<dyn Fn(Stage, f32)>, cancel: CancelToken }
struct SplitError { code: ErrorCode, message: String }  // codes below
```

- `Stems` always has the four stems at the model sample rate; the engine sees nothing else. `rest` is `input − voice − drums − bass` when the model does not output it, so the four stems sum to the input exactly.
- Chunk size is fixed by the model; only the hop is tunable: 75 % default, 100 % "fast" (no overlap, seams possible), 50 % "best".
- Session reuse: a batch reuses one loaded session (load takes 2–8 s). One job runs per GPU at a time.

## Models (extension point `stem-model`)

A model plugin ships an ONNX file and metadata validated by `stem-model`: `id`, `version`, `license` (`spdx`, `verified`), produced `stems`, `rest_derived`, `file` (`name`, `sha256`, `size_bytes`, `url`), `sample_rate`, `chunk_samples`, `default_hop_percent`, `providers` (providers verified to run it), `min_vram_mb`, `min_ram_mb`. A **pipeline** model has `pipeline: [model-id, …]` instead of a file (e.g. `roformer+htdemucs`: RoFormer voice, then HT-Demucs on the remainder, about 32 s per 3-minute track on the RTX 3060).

- Model ids are lowercase `[a-z0-9+._-]`, at most 64 chars. A pipeline and a single model are different ids because their stem quality differs, so they never share a cache entry.
- Models download on demand (see [Provisioning](#provisioning)) and are verified by `sha256` before first use (`model_verification_failed` otherwise). A model with `license.verified: false` is never bundled, is shown to the user as unverified, and installs only with the user's consent (`license_unverified` otherwise).
- Built-in models, licenses as declared by the publisher at the pinned revision (`verified: false` until a human reviews them): `htdemucs` from `StemSplitio/htdemucs-onnx`, model card declares MIT ("matching the original HT-Demucs"); `roformer` from `audiojs/mel-roformer`, model card declares MIT with an MIT LICENSE file (Kimberley Jensen), base model `KimberleyJSN/melbandroformer` declares MIT. The training data's terms are not stated by either publisher.
- Measured needs (180 s track, RTX 3060): HT-Demucs 7.3 GB VRAM and 5–7 GB RAM; RoFormer 5.4 GB VRAM and 2 GB RAM. Before a GPU run, free VRAM is compared with `min_vram_mb`; if short, use a smaller hop, RoFormer, or CPU, and say so (`fallback_from` in `stems.started`).
- Default model HT-Demucs; RoFormer (voice only) is the quality option. HT-Demucs fp16 fails on DirectML with the current export; a DirectML-capable 4-stem model is an open gap, so AMD/Intel GPUs on Windows use CPU HT-Demucs (about 2x real time) today.

## Analysis models (extension point `stem-analysis-model`)

The beat and key models of [ADR 0006](adr/0006-neural-beat-and-key-analysis.md) are installed by this provisioner and run on this runtime, so there is one runtime and one install path; the analysis itself lives in `crates/analysis` (engine). Metadata validated by `stem-analysis-model`: `id`, `version`, `name`, `task` (`beats` or `key`), `license`, `file` (as for stem models; `name` is a plain `[A-Za-z0-9._-]` file name ending in `.onnx`), `providers` (at least one), `upstream`.

- Built in: `beat-this-small0` (Beat This! small0, beats and downbeats, about 10 MB) and `keycnn` (MusicalKeyCNN, key, about 2 MB), both MIT as stated by the publisher and `verified: false` until a person reviews them, CPU only. Neither has a default location: they download only when `analysis_models[<id>]` in the sources (or a plugin's `file.url`) names one.
- Plugins are `<models>/analysis/*.json`; a plugin with a built-in id replaces it. Weights sit in `<models>/` beside the stem weights and share the verification memo and downloads directory, so a file name may only be reused for the same `sha256` (`model_incompatible` otherwise, `manifest_invalid` from the provisioner).
- Consumers: `Registry::verify_analysis(id)` returns the ONNX file's path after a size and `sha256` check (hashed once, then remembered); `session::open(&SessionRequest { runtime_dir, bench_path, model, providers })` opens it on the first usable provider of the OS order with a passing child-process benchmark in `bench.json`, else CPU, and reports `provider`, `device`, `ort_version` and `fallback_from`. Without a verified file or any runtime pack, analysis falls back to DSP.

## Execution providers

Order per OS, CPU always last and always available: Windows CUDA → DirectML → CPU; Linux CUDA → CPU; macOS CoreML → CPU (CoreML untested). A provider is skipped, with the reason stored, when it fails to load, errors or times out on the benchmark, is blacklisted, is not in the model's `providers`, or benchmarks slower than CPU. Failures never fall back silently: the `stems.started` event carries `fallback_from` (provider, error code, reason).

Per ADR 0004:

- **Benchmark runs in a child process**, never in the app. Per (provider, device, model) it loads the model and runs one chunk twice (first and steady), with a **120 s timeout** and a watchdog that kills the whole process tree on timeout. `status` is `ok | failed | timeout | crashed`.
- **Per-device blacklist**: any status other than `ok` writes `blacklisted: true` with `error_code` and `reason`. It lasts until the device `driver_version`, `ort_version` or model `sha256` changes; then the entry is re-benchmarked. CPU is never blacklisted. Automated benchmarks never retry a blacklisted device (a TDR reset the display on an AMD 760M).
- Integrated or secondary GPUs are not used unless their benchmark is `ok`; default is the first discrete GPU.
- Results are stored in `<cache>/bench.json` as `{ "schema_version": 1, "results": [stem-benchmark…] }`, beside `<cache>/stems/`, never inside a track directory. A result is also recomputed when a real split runs more than about 2x slower than `projected_rtf` (the GPU is shared with other apps).
- Provider options: CUDA `conv1d_pad_to_nc1d=1`, `cudnn_conv_algo_search=HEURISTIC` (without them convolutions take minutes), graph optimisation all; DirectML `enable_mem_pattern=false`, sequential execution; CPU threads half of the cores (6 of 12 was faster than 12). ORT is loaded dynamically: the CUDA runtime pack on NVIDIA, the DirectML pack otherwise.
- Settings shows "accelerating on <provider/device>, <N>x real time" from the latest `ok` result and per-track `meta.json`.

Measured on the RTX 3060 (180 s track, steady): CUDA HT-Demucs 7.8 s (23x), RoFormer 27 s (6.7x); DirectML RoFormer 48.7 s (3.7x); CPU HT-Demucs 89 s (2x), the tested floor. DirectML HT-Demucs fails; DirectML RoFormer on the Radeon 760M crashed the driver.

## Cache

`<cache>/stems/<track-hash>/<model-id>/` contains:

- `stems.flac|wav`, either four stereo files `voice`, `drums`, `bass`, `rest` (`layout: stereo-per-stem`) or one eight-channel file with the channel pairs in that order (`layout: eight-channel`); FLAC is recommended on disk (four 3-minute stereo stems are about 127 MB as 16-bit WAV).
- `meta.json` (`stem-cache-meta`): `track_hash`, `model_id`, `model_sha256`, `layout`, `format`, `files`, `decode_sample_rate`, `sample_rate`, `duration_seconds`, `provider`, `device`, `ort_version`, `hop_percent`, `split_seconds`, `rtf`, `created_at`.
- `done`, an empty file **written last** after the audio files and `meta.json` are flushed.

Rules:

- `track-hash` is the SHA-256 of the **decoded audio** (interleaved little-endian f32 PCM at `decode_sample_rate`), so renames and different sources of the same audio share an entry. `decode_sample_rate` is the rate of that PCM; `sample_rate` is the rate of the stem files (the model rate) and may differ.
- Readers use an entry only if `done` exists; without it the entry is partial and is ignored. Startup removes entries without `done` that no running job holds.
- A different `model-id` is a different entry; entries of other models are kept. Changing the hop does not change the id; a request for another hop reuses the existing entry unless the user asks to re-split.
- Cancel, failure or crash deletes the entry directory; nothing without `done` survives a clean cancel.
- GPU lock: `<cache>/gpu-<device-index>.lock` held for the whole job so only one split runs per GPU (also across processes). If held, the job queues; the engine and UI never bypass it.

## Jobs, progress, cancel, events

Events validate against `stem-event`; each job has a `job_id` and exactly one terminal event.

| Event | Fields |
| --- | --- |
| `stems.started` | `track_hash`, `model_id`, `provider`, `device`, optional `fallback_from` |
| `stems.progress` | `stage` (`load`, `split`, `encode`), `fraction` 0–1, optional `eta_seconds`; emitted at most 10 times a second and monotonic per job |
| `stems.done` | `track_hash`, `model_id`, `cached` (true when an existing entry was reused), optional `rtf` |
| `stems.failed` | `error_code`, `message` |
| `stems.cancelled` | none |

Cancel is cooperative at chunk boundaries (within about one chunk, under 1.5 s on GPU), stops the session, releases the GPU lock and VRAM, deletes the partial entry, then emits `stems.cancelled`. A cache hit emits `started`, then `done` with `cached: true`, without progress.

## Provisioning

A fresh install has neither weights nor ONNX Runtime; `mint_studio_stems::provision` installs both into the app data dir, so nothing is set up by hand.

```rust
let p = Provisioner::new(DataDirs::under(&app_data) /* models/, runtime/ */, sources)?;
p.status();                       // stem-provision-status: no hashing, no network
p.required("htdemucs")?;          // Vec<Asset> still missing for this model on this machine
p.required_analysis();            // Vec<Asset> still missing for model beat and key analysis
p.install(job_id, &asset, InstallOptions { accept_unverified_license }, &cancel, &mut |e: ProvisionEvent| …)?;
p.discard(&asset)?;               // drop resumable downloads
first_run(&engine, "htdemucs", &cancel)?;  // stem-first-run, see below
```

- **Sources** (`stem-sources`, read with `read_sources`) say where assets come from; nothing private is built in. A model's weights come from `models[<id>].url`, else the model's own `file.url` (built-in models pin public Hugging Face revisions); an analysis model's from `analysis_models[<id>].url`, else its own `file.url`. Runtime packs have no default location: `runtime_packs[<provider>-<os>]` gives the pack's `pack.json` and its `sha256`, and the pack files are fetched from beside it. Locations are `https://`, `http://` on loopback only, `file://` or an absolute path. Integrity never depends on the location: weights must match the model's `sha256`, `pack.json` the source's `sha256`, and each pack file its `pack.json` entry.
- **Runtime pack** (`stem-runtime-pack`): the directory written by `packaging/runtime-packs/build-pack.mjs`, with `pack.json` listing every file (`name`, `sha256`, `size_bytes`). Names are plain file names (`[A-Za-z0-9._+-]`, no leading dot); the ORT library of the OS must be listed. Installed as `<runtime>/<provider>/` with `pack.json` last, so `status` can tell `installed` (manifest and every file present at its size), `unmanaged` (a library without `pack.json`, e.g. dev builds), `invalid`, `partial` (downloads in progress) and `missing`.
- **Status** (`stem-provision-status`) lists every stem model, every analysis model (with its `task`) and the pack of each provider of the OS. Analysis models have the same states as stem models (`installed`, `unchecked`, `partial`, `invalid`, `missing`).
- **`required_analysis`**: every analysis model whose weights are not verified, then the CPU pack unless any pack already provides a library.
- **`required`**: the model unless its weights are verified, then the pack of the first GPU provider in the OS order that the model allows and that has a discrete device, if a source is configured for it; with none installed or configured, the CPU pack unless any pack already provides a library.
- **Downloads** go to `<models>/.downloads/<sha256>.part` and `<runtime>/.downloads/<pack-id>/`, resume from the partial file on the next `install` (HTTP range request; a server that refuses ranges restarts the file), and are hashed before anything is placed. A size or `sha256` mismatch deletes the download (`checksum_mismatch`). Weights placed by hand are hashed in place and not downloaded again.
- **Placement is atomic per file** for weights of stem and analysis models (rename into `<models>/`) and **per pack** for runtimes: the pack is assembled beside the target, the installed pack is renamed aside, the new one renamed in, and the old one restored if that fails. An identical installed `pack.json` with its files in place is `already_installed`. On Windows a pack whose DLLs are loaded cannot be replaced; the app installs packs before the first split or after a restart.
- One install per asset at a time, also across processes (`<…>/.downloads/<key>.lock`); a second one fails with `install_busy`.
- HTTP uses the system `curl` (Windows 10+, macOS and Linux ship it), HTTPS only (redirects too); loopback `http` is for tests and local mirrors. A missing `curl` is `downloader_missing`.

Events validate against `stem-provision-event`; each install job has exactly one terminal event.

| Event | Fields |
| --- | --- |
| `provision.started` | `asset` (`kind`: `model`, `analysis_model` or `runtime_pack`, `id`), `total_bytes`, `resumed_bytes` |
| `provision.progress` | `asset`, `stage` (`download`, `verify`), `done_bytes`, `total_bytes`, `fraction`; at most 10 a second per stage, monotonic |
| `provision.done` | `asset`, `already_installed` |
| `provision.failed` | `asset`, `error_code`, `message` |
| `provision.cancelled` | `asset` |

Cancel is checked between 1 MB chunks (local sources) or every 100 ms (HTTP; `curl` is killed), keeps the partial download for a later resume, and places nothing.

Provision error codes (`ProvisionError`): `source_missing` (no source configured), `source_unreachable` (offline, DNS, refused, timed out, stalled under 1 KB/s for 60 s), `source_failed` (HTTP error or missing file at the source), `downloader_missing`, `checksum_mismatch`, `license_unverified`, `manifest_invalid` (sources file, a model plugin, `pack.json` or a pack for another OS), `install_busy`, `install_io_failed` (disk full, permissions, a loaded DLL), `cancelled` (only as `ProvisionError`, never in `provision.failed`).

**First run**: `engine::first_run(engine, model_id, cancel)` verifies the model, benchmarks every eligible (provider, device) as above (stored results are reused, so a second call is instant), and returns `stem-first-run`: the `selected` provider, device and `projected_rtf` the next split will use, `fallback_from` when a GPU was passed over, all results, and wall-clock `seconds`. The CLI exposes the same flow: `stems-cli --data-dir <dir> --sources <file> status | setup --model <id> [--analysis] [--accept-unverified-license] | first-run --model <id>` (`--analysis` also installs what `required_analysis` lists).

## Errors

`stem-error-code`: `provider_load_failed`, `provider_timeout`, `provider_crashed`, `out_of_memory`, `model_missing`, `model_verification_failed`, `model_incompatible`, `decode_failed`, `gpu_busy`, `cache_io_failed`, `cancelled`. `cancelled` only appears as `SplitError`, never in `stems.failed`. A provider error on a GPU triggers the fallback described above before the job fails; `stems.failed` means no provider worked, including CPU.

## Consumers

- The engine loads only entries with `done`, using `meta.json` for layout, files and sample rate, and never writes into the cache.
- The UI shows provider, device, `rtf` and `fallback_from` from events and `meta.json`, and benchmark status from `bench.json`; it starts a benchmark and cancels jobs only through stems commands.
