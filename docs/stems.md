# Stems

Contract owner: `stems`. Status: **Contract v1.1 (reviewed: no)**; v1.1 adds [App setup](#app-setup) and [Batches](#batches-shared-decode-and-session-reuse) for [ADR 0007](adr/0007-studio-and-booth-hybrid.md); everything below is in `crates/stems`. Evidence: [stems spike report](../spikes/stems/REPORT.md), [ADR 0004](adr/0004-stem-providers.md), [ADR 0006](adr/0006-neural-beat-and-key-analysis.md).

Splits a track into four stems (`voice`, `drums`, `bass`, `rest`) once, caches the result by decoded audio, and tells the user what is accelerating. Schemas: [`stem-model`](../schemas/stem-model.schema.json), [`stem-analysis-model`](../schemas/stem-analysis-model.schema.json), [`stem-cache-meta`](../schemas/stem-cache-meta.schema.json), [`stem-benchmark`](../schemas/stem-benchmark.schema.json), [`stem-event`](../schemas/stem-event.schema.json), [`stem-error-code`](../schemas/stem-error-code.schema.json), [`stem-sources`](../schemas/stem-sources.schema.json), [`stem-runtime-pack`](../schemas/stem-runtime-pack.schema.json), [`stem-provision-status`](../schemas/stem-provision-status.schema.json), [`stem-provision-event`](../schemas/stem-provision-event.schema.json), [`stem-first-run`](../schemas/stem-first-run.schema.json), [`stem-setup-plan`](../schemas/stem-setup-plan.schema.json), [`stem-consent`](../schemas/stem-consent.schema.json), [`stem-batch-request`](../schemas/stem-batch-request.schema.json), [`stem-batch-event`](../schemas/stem-batch-event.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`.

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
- Engine: `Engine::new(EngineConfig)` uses the real device probe and the ONNX Runtime session loader; `Engine::with_backend(config, Box<dyn Probe>, Arc<dyn Loader>)` takes both from the caller (tests run with fake devices and a fake loader). Everything else about a job is the same.
- Session reuse: a single job loads its sessions afresh (load takes 2–8 s, reported as `load_seconds`); a batch reuses one loaded session per stage (see [Batches](#batches-shared-decode-and-session-reuse)). One job runs per GPU at a time.

## Models (extension point `stem-model`)

A model plugin ships an ONNX file and metadata validated by `stem-model`: `id`, `version`, `license` (`spdx`, `verified`), produced `stems`, `rest_derived`, `file` (`name`, `sha256`, `size_bytes`, `url`), `sample_rate`, `chunk_samples`, `default_hop_percent`, `providers` (providers verified to run it), `min_vram_mb`, `min_ram_mb`. A **pipeline** model has `pipeline: [model-id, …]` instead of a file (e.g. `roformer+htdemucs`: RoFormer voice, then HT-Demucs on the remainder, about 32 s per 3-minute track on the RTX 3060).

- Model ids are lowercase `[a-z0-9+._-]`, at most 64 chars. A pipeline and a single model are different ids because their stem quality differs, so they never share a cache entry.
- Models download on demand (see [Provisioning](#provisioning)) and are verified by `sha256` before first use (`model_verification_failed` otherwise). A model with `license.verified: false` is never bundled, is shown to the user as unverified, and installs only with the user's consent (`license_unverified` otherwise).
- Built-in models, licenses as declared by the publisher at the pinned revision (`verified: false` until a human reviews them): `htdemucs` from `StemSplitio/htdemucs-onnx`, model card declares MIT ("matching the original HT-Demucs"); `roformer` from `audiojs/mel-roformer`, model card declares MIT with an MIT LICENSE file (Kimberley Jensen), base model `KimberleyJSN/melbandroformer` declares MIT. The training data's terms are not stated by either publisher.
- Measured needs (180 s track, RTX 3060): HT-Demucs 7.3 GB VRAM and 5–7 GB RAM; RoFormer 5.4 GB VRAM and 2 GB RAM. Before a GPU run, free VRAM is compared with `min_vram_mb`; if short, use a smaller hop, RoFormer, or CPU, and say so (`fallback_from` in `stems.started`).
- Default model HT-Demucs; RoFormer (voice only) is the quality option. HT-Demucs fp16 fails on DirectML with the current export; a DirectML-capable 4-stem model is an open gap, so AMD/Intel GPUs on Windows use CPU HT-Demucs (about 2x real time) today.

## Analysis models (extension point `stem-analysis-model`)

The beat and key models of [ADR 0006](adr/0006-neural-beat-and-key-analysis.md) are installed by this provisioner and run on this runtime, so there is one runtime and one install path; the analysis itself lives in `crates/analysis` (analysis domain, ADR 0007). Metadata validated by `stem-analysis-model`: `id`, `version`, `name`, `task` (`beats` or `key`), `license`, `file` (as for stem models; `name` is a plain `[A-Za-z0-9._-]` file name ending in `.onnx`), `providers` (at least one), `upstream`.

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
- Sessions a caller keeps loaded (the batch session pool) are reported to the policy through `policy::Holding` (`held_mb(device)`, `release(device)`; `Policy::plan_holding`): VRAM they hold counts as free for that caller's next job, and they are released before a benchmark child process runs on that device. `Policy::plan` holds nothing.
- Settings shows "accelerating on <provider/device>, <N>x real time" from the latest `ok` result and per-track `meta.json`.

Measured on the RTX 3060 (180 s track, steady): CUDA HT-Demucs 7.8 s (23x), RoFormer 27 s (6.7x); DirectML RoFormer 48.7 s (3.7x); CPU HT-Demucs 89 s (2x), the tested floor. DirectML HT-Demucs fails; DirectML RoFormer on the Radeon 760M crashed the driver.

## Cache

`<cache>/stems/<track-hash>/<model-id>/` contains:

- `stems.flac|wav`, either four stereo files `voice`, `drums`, `bass`, `rest` (`layout: stereo-per-stem`) or one eight-channel file with the channel pairs in that order (`layout: eight-channel`); FLAC is recommended on disk (four 3-minute stereo stems are about 127 MB as 16-bit WAV). Files are 16-bit and decode to exactly the frames written: a FLAC file has fixed-size blocks of at most 4096 frames, no padded last block, and STREAMINFO minimum block size equal to the maximum (RFC 9639: the shorter last block is excluded), total samples and MD5 of the written samples. FLAC needs at least 64 frames; fewer is `cache_io_failed`.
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
| `stems.suspended` | `reason` (`deck_load`), `session_kept`; batch jobs only |
| `stems.resumed` | none; batch jobs only (*to add*) |

Cancel is cooperative at chunk boundaries (within about one chunk, under 1.5 s on GPU), stops the session, releases the GPU lock and VRAM, deletes the partial entry, then emits `stems.cancelled`. A cache hit emits `started`, then `done` with `cached: true`, without progress.

## Provisioning

A fresh install has neither weights nor ONNX Runtime; `mint_studio_stems::provision` installs both into the app data dir, so nothing is set up by hand.

```rust
let p = Provisioner::new(DataDirs::under(&app_data) /* models/, runtime/, cache/, consent.json */, sources)?;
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

Provision error codes (`ProvisionError`): `source_missing` (no source configured), `source_unreachable` (offline, DNS, refused, timed out, stalled under 1 KB/s for 60 s), `source_failed` (HTTP error or missing file at the source), `downloader_missing`, `checksum_mismatch`, `license_unverified`, `manifest_invalid` (sources file, a model plugin, `pack.json` or a pack for another OS), `install_busy`, `install_io_failed` (disk full, permissions, a loaded DLL), `pack_unconfirmed` (a dropped pack folder whose `pack.json` hash the user did not confirm), `cancelled` (only as `ProvisionError`, never in `provision.failed`).

**First run**: `engine::first_run(engine, model_id, cancel)` verifies the model, benchmarks every eligible (provider, device) as above (stored results are reused, so a second call is instant), and returns `stem-first-run`: the `selected` provider, device and `projected_rtf` the next split will use, `fallback_from` when a GPU was passed over, all results, and wall-clock `seconds`. The CLI exposes the same flow: `stems-cli --data-dir <dir> --sources <file> status | setup --model <id> [--analysis] [--accept-unverified-license] | first-run --model <id>` (`--analysis` also installs what `required_analysis` lists).

## App setup

First-run setup runs inside the app: the app shell (ui, through Tauri commands) calls the Rust API below on a worker thread and forwards events; nothing needs the CLI. One provisioner per process, opened on `<app_data>`.

| Call | Returns | State |
| --- | --- | --- |
| `Provisioner::new(DataDirs::under(&app_data), Sources::effective(user_file)?)` | provisioner; `DataDirs { models, runtime, cache, consent }` are `<app_data>/models`, `runtime`, `cache` and `consent.json` (`cache` is the `<cache>` of [Cache](#cache), where `plan` reads `bench.json`) | existing |
| `p.status()` | `stem-provision-status` (models, analysis models, packs of this OS, devices) | existing |
| `ProvisionStatus::summary()` | the lines a person reads first: whether a stem model and a runtime are installed ("No stem model installed. Decks play the full mix. Run `mint stems setup` to install HT-Demucs (fp16 weights) (166 MB)."), and a GPU found whose pack is not published; CLIs print it above or instead of the JSON | new |
| `p.plan(&PlanRequest { model_id: Option<&str>, analysis: bool })` | `stem-setup-plan` | existing |
| `p.install(job_id, &asset, InstallOptions { accept_unverified_license }, &cancel, &mut emit)` | `provision.*` events, one terminal | existing |
| `p.consent(&asset)` / `p.record_consent(&asset)` | `Vec<LicenseConsent>`: the stored entries matching the asset's current `sha256` (none for a runtime pack), or records them in `consent.json` (`stem-consent`) | existing |
| `p.import_file(job_id, &asset, path, &cancel, &mut emit)` | manual drop of weights; `provision.*` events | existing |
| `p.read_pack(pack_id, dir)` | `(PackManifest, String)`: the folder's `pack.json` and its sha256, for the UI to show and confirm | existing |
| `p.import_pack(job_id, pack_id, dir, confirmed_manifest_sha256: Option<&str>, &cancel, &mut emit)` | manual drop of a runtime pack folder | existing |
| `p.discard(&asset)` | drops resumable downloads | existing |
| `first_run(&engine, model_id, &cancel)` | `stem-first-run`; benchmark in a child process | existing |
| `benchmark_all(&engine, model_id, provider, force, &cancelled)` | re-benchmark from Settings (`force` re-runs, never a blacklisted GPU unless the user picks that provider) | existing |

**Flow** the UI follows: `status` → `plan` → for each step in order: `needs_consent` shows the licence (`spdx`, `url`, "not verified by Mint Studio") and on accept calls `record_consent` then `install`; `ready` calls `install`; `blocked` offers "choose a sources file" (`read_sources`, then a new provisioner and `plan` again) or "choose the file/folder" (`import_file` / `import_pack`). After the last step, `first_run` with `plan.model_id`; then `status` again. A failure stops at that step and shows `error_code`; retrying `install` resumes the download. The app never splits before `first_run` returned once (it writes `bench.json`).

**`plan`**, no hashing, no network:

- Model: `model_id` if given, else `htdemucs` (the default). The recommendation never picks an unverified-licence model silently: it is a `needs_consent` step.
- `expected`: the first provider of the OS order that the model allows, has a discrete device with `vram_total_mb ≥ min_vram_mb` (CUDA, DirectML) or is CoreML, has a runtime pack that is installed (or unmanaged) or has an effective source (the rule `required` uses), and is not blacklisted in `bench.json` for that device; else CPU. `projected_rtf` from an `ok` result in `bench.json`. `reason` says why in one sentence (e.g. "Radeon 760M is integrated; HT-Demucs runs on the CPU", "No CUDA runtime pack is available; HT-Demucs runs on the CPU").
- `steps`: `required(model_id)` in order, then `required_analysis()` when `analysis` (assets listed once). Each step is `blocked` with `blocked_code: source_missing` and a plain `blocked_reason` (e.g. "No download is published for the CPU runtime pack (cpu-linux) yet; choose a sources file or a runtime pack folder.") when no effective source exists, `needs_consent` when `license.verified` is false and `consent.json` has no entry for the same `sha256`, else `ready`. `remaining_bytes` is `size_bytes − downloaded_bytes` (packs: 0 until `pack.json` is fetched). `download_bytes` sums non-blocked steps. `benchmark_needed` when `bench.json` has no current result for `expected`.

**Consent**: `install` succeeds for an unverified licence when `accept_unverified_license` is true **or** `consent.json` holds that asset with the same `sha256` (stem models: the weights' `sha256`; pipelines record each stage). A changed `sha256` asks again. Consent is never inferred from a plugin or a sources file. Writing `consent.json` is atomic (temp file, rename).

**Manual drop**: `import_file` requires consent as `install` does: an asset with an unverified licence and no stored consent for its `sha256` fails with `license_unverified` (and its plan step stays `needs_consent`; the UI records consent first). It hashes the chosen file against the asset's pinned `sha256` and `size_bytes`, then places it like a download (copy into `<models>/.downloads/`, verify, rename); a mismatch is `checksum_mismatch` and places nothing. `import_pack` reads `<dir>/pack.json` (`stem-runtime-pack`), refuses another pack id or OS (`manifest_invalid`), returns `pack_unconfirmed` unless `confirmed_manifest_sha256` is `Some` of that `pack.json`'s sha256 (the UI gets both from `read_pack`, shows the hash and the file list and asks; `None` always returns `pack_unconfirmed`), then verifies every file against `pack.json` and places the pack atomically as for downloads, and records it under `local_packs` in `consent.json`. Both emit `provision.*` events with `stage: verify` only.

### Default sources

`Sources::effective(user_file: Option<&Path>)` merges, per key, the user's sources file over the built-in defaults compiled from `crates/stems/sources/default.json` (validated by `stem-sources`). The user file wins per id. Built-in defaults only ever contain locations whose `sha256` is pinned in this repository:

| Asset | Default location | sha256 | State |
| --- | --- | --- | --- |
| `htdemucs` weights | `https://huggingface.co/StemSplitio/htdemucs-onnx/resolve/d54ed9eb60e258ea82131c6ee14578628816456a/htdemucs_fp16weights.onnx` (model `file.url`) | `d05c269d…5db70a`, 165 612 636 bytes | existing |
| `roformer` weights | `https://huggingface.co/audiojs/mel-roformer/resolve/c1aba02c00a0bee852d6754fe6ede8164f90a4b3/mel-roformer.fp16.onnx` (model `file.url`) | `adcbbb82…eba91ef`, 464 050 097 bytes | existing |
| `beat-this-small0`, `keycnn` | none: these ONNX files are our exports, not published upstream | pinned in model metadata | release publishes them; URL recorded at first packaging |
| runtime packs (`<provider>-<os>`) | none: packs are assembled by `build-pack.mjs` from ONNX Runtime 1.32.0 release archives (`github.com/microsoft/onnxruntime` releases, MIT) plus NVIDIA libraries | not yet known | release publishes each pack; its `pack.json` URL and sha256 are recorded in `default.json` at first packaging |

Until a location and hash are recorded, that asset is `source_configured: false` and its plan step is `blocked` (`source_missing`): the app asks for a sources file or a manual drop. It never downloads bytes it cannot verify against a pinned hash: no "latest" URLs, no hash fetched from the same server as the file, no fallback to an unpinned mirror.

## Batches, shared decode and session reuse

A **batch** splits many tracks without loading a deck (Studio: "Prepare stems" on a crate or a selection).

```rust
let q = Queue::new(Arc<Engine>);                             // one per process; owns the GPU scheduling
q.submit(job_id, JobRequest { input: Input::Path(p) | Input::Decoded(Arc<DecodedTrack>), .. }, Priority::Deck, emit)?;
q.submit_batch(&BatchRequest /* stem-batch-request */, on_decoded: Option<Box<dyn Fn(&str /* item_id */, Arc<DecodedTrack>)>>, emit_batch, emit_job)?;
q.cancel(id) -> bool;                                        // a job_id, <batch_id>:<item_id> or a batch_id; false when nothing matched
audio::decode_track(path) -> Result<Arc<DecodedTrack>, SplitError>; // DecodedTrack { pcm: PcmBuffer, track_hash }
```

- **Priority**: two classes, `Deck` above `Batch`. A deck load never waits behind a batch beyond one chunk, or beyond the CPU step the batch job is in when it arrives (decoding the next item, or encoding a finished item's stems after the GPU lock is released; a batch job also pauses between splitting and encoding): at the next chunk boundary the running batch job emits `stems.suspended` (`reason: deck_load`), keeps its partial chunk output in memory, releases the GPU lock, and keeps its sessions only if the deck job uses the same model and provider (`session_kept`); otherwise they are dropped and reloaded on `stems.resumed`. Deck jobs run FIFO; batches run FIFO after them, one item at a time.
- **Items** run as split jobs with `job_id` `<batch_id>:<item_id>` and normal `stem-event` streams; cached items finish with `cached: true`. Per-item errors (`decode_failed`, `out_of_memory`, `cache_io_failed`) count as `failed` and the batch continues. Errors no item can avoid (`model_missing`, `model_verification_failed`, `model_incompatible`, every provider including CPU failing) end the batch with `batch.failed`. Events (`stem-batch-event`): `batch.started` (`model_id`, `total`), `batch.progress` after each item (`item_id`, `total`, `split`, `cached`, `failed`), exactly one of `batch.done`, `batch.failed`, `batch.cancelled` with the counts.
- **Refused** at submit (returned, no events): duplicate `item_id` or a `batch_id` already queued (`BatchError::Invalid`), more than 10 000 items (schema), an unknown `model_id` (`model_missing`). Cancelling a batch cancels its running item (entry deleted as for any cancel) and drops the rest; the terminal `batch.cancelled` carries the counts so far, the cancelled item not counted. Cancelling one item (`<batch_id>:<item_id>`) cancels only that item: it emits `stems.cancelled`, counts as `failed`, and the batch continues.
- **Decode once**: `decode_track` decodes and hashes once; `Input::Decoded` skips both in the job. In a batch, `on_decoded` hands the same `Arc<DecodedTrack>` (stereo f32 at the file's own rate, `track_hash` as in [Cache](#cache)) to the caller, so the analysis queue analyses it without decoding again. The PCM is released when the split and every holder of the `Arc` are done. Decoding stays in `crates/stems` (symphonia); other crates use `decode_track` rather than their own decoder so the `track_hash` is identical.
- **Session reuse**: a `SessionPool` keeps one loaded session per (stage model, provider, device) across the items of a batch. It is dropped when the batch ends, when a deck job needs that device for another model, or after 60 s idle. A pool session is never shared by two jobs at once; the GPU lock still holds for each item. `load_seconds` is 0 for items that reused a session.
- One batch runs at a time per process; a second `submit_batch` queues behind it.

## Errors

`stem-error-code`: `provider_load_failed`, `provider_timeout`, `provider_crashed`, `out_of_memory`, `model_missing`, `model_verification_failed`, `model_incompatible`, `decode_failed`, `gpu_busy`, `cache_io_failed`, `cancelled`. `cancelled` only appears as `SplitError`, never in `stems.failed`. A `model_missing` for weights that are not in place reads "<model name> is not installed; run `mint stems setup` to install it", never a file path. A provider error on a GPU triggers the fallback described above before the job fails; `stems.failed` means no provider worked, including CPU.

## Consumers

- The engine loads only entries with `done`, using `meta.json` for layout, files and sample rate, and never writes into the cache.
- Stems are time-aligned with the track they were split from (frame 0 of every stem is frame 0 of the decoded track, at the same rate after resampling), which is what lets the engine attach a finished split under a deck that is already playing the track's mix ([Mix-only decks](engine-protocol.md#mix-only-decks)): when a split finishes, the app loads its entry onto that deck at once, playing or not.
- The UI shows provider, device, `rtf` and `fallback_from` from events and `meta.json`, and benchmark status from `bench.json`; it starts a benchmark, runs setup and cancels jobs only through the stems API above, via the app shell.
- The analysis crate decodes through `audio::decode_track` and takes `Arc<DecodedTrack>` from `on_decoded` in a batch; the control CLI submits `stem-batch-request` through `Queue::submit_batch`.
