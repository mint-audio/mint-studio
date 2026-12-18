# Stem splitting (`stems`)

> GPU/CPU stem splitting, model management and the per-track stem cache.

## Boundaries

- Owns the splitter interface, ONNX Runtime provider selection (CUDA, DirectML, CoreML, CPU), model download and verification, first-run benchmark, and the stem cache.
- Reference: Mint `services/media-rs/src/stems/{mod,models}.rs` (Demucs, RoFormer via `ort`; CUDA used when the provider library exists; the GPU is shared with other jobs).

## Invariants

- A partial split is never read (`done` marker written last).
- CPU always works; a failing provider falls back and says why.
- The UI can always show which provider and device are used and the real-time factor.
- One split per GPU at a time; cancellation leaves no cache entry.

## Entry points and gotchas

- Cache layout and interface are in `docs/stems.md`; the engine consumes them.
- Models are an extension point; check licenses before bundling any model.
- `provision.rs` installs weights and runtime packs (no new crates: HTTP goes through the system `curl`); `pack.json` is the format `packaging/runtime-packs/build-pack.mjs` writes, so pack changes need the release owner.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** GPU/CPU stem splitting, model management and the per-track stem cache
- **Depends on (their contracts land first):** none
- **Depended on by:** [`engine`](engine.md), [`analysis`](analysis.md), [`control`](control.md), [`ui`](ui.md)
- **Read before editing:** [docs/stems.md](../../docs/stems.md), [docs/architecture.md](../../docs/architecture.md)
- **Contracts owned:** Stem cache layout and splitter interface ([docs/stems.md](../../docs/stems.md))

### Owned files (135)

- `crates/stems/` `Cargo.toml`
- `crates/stems/models/` `htdemucs.json`, `roformer+htdemucs.json`, `roformer.json`
- `crates/stems/models/analysis/` `beat-this-small0.json`, `keycnn.json`
- `crates/stems/sources/` `default.json`
- `crates/stems/src/` `audio.rs`, `bench.rs`, `cache.rs`, `device.rs`, `engine.rs`, `error.rs`, `fetch.rs`, `infer.rs`, `lib.rs`, `policy.rs`, `provision.rs`, `queue.rs`, `registry.rs`, `runtime.rs`, `session.rs`, `splitter.rs`, `types.rs`, `worker.rs`
- `crates/stems/src/bin/` `stems-cli.rs`
- `crates/stems/tests/` `behavior.rs`, `contract.rs`, `provision.rs`
- `docs/` `stems.md`
- `schemas/` `stem-analysis-model.schema.json`, `stem-batch-event.schema.json`, `stem-batch-request.schema.json`, `stem-benchmark.schema.json`, `stem-cache-meta.schema.json`, `stem-consent.schema.json`, `stem-error-code.schema.json`, `stem-event.schema.json`, `stem-first-run.schema.json`, `stem-model.schema.json`, `stem-provision-event.schema.json`, `stem-provision-status.schema.json`, `stem-runtime-pack.schema.json`, `stem-setup-plan.schema.json`, `stem-sources.schema.json`
- `schemas/fixtures/stem-analysis-model/invalid/` `missing-file.json`, `no-providers.json`, `unknown-task.json`
- `schemas/fixtures/stem-analysis-model/valid/` `beat-this-small0.json`
- `schemas/fixtures/stem-batch-event/invalid/` `done-missing-counts.json`, `failed-with-cancelled-code.json`, `progress-without-item.json`
- `schemas/fixtures/stem-batch-event/valid/` `cancelled.json`, `done.json`, `failed-model-missing.json`, `progress.json`, `started.json`
- `schemas/fixtures/stem-batch-request/invalid/` `bad-hop.json`, `colon-in-batch-id.json`, `no-items.json`
- `schemas/fixtures/stem-batch-request/valid/` `crate.json`
- `schemas/fixtures/stem-benchmark/invalid/` `cpu-blacklisted.json`, `failure-without-reason.json`, `ok-without-timings.json`, `timeout-not-blacklisted.json`, `unknown-status.json`
- `schemas/fixtures/stem-benchmark/valid/` `cuda-ok.json`, `directml-crashed.json`
- `schemas/fixtures/stem-cache-meta/invalid/` `eight-channel-two-files.json`, `missing-decode-sample-rate.json`, `missing-provider.json`, `short-hash.json`, `unknown-provider.json`
- `schemas/fixtures/stem-cache-meta/valid/` `eight-channel.json`, `stereo-flac.json`
- `schemas/fixtures/stem-consent/invalid/` `bad-pack-id.json`, `license-without-sha256.json`
- `schemas/fixtures/stem-consent/valid/` `empty.json`, `htdemucs-and-local-pack.json`
- `schemas/fixtures/stem-error-code/invalid/` `unknown-code.json`
- `schemas/fixtures/stem-error-code/valid/` `out-of-memory.json`
- `schemas/fixtures/stem-event/invalid/` `done-missing-cached.json`, `failed-with-cancelled-code.json`, `fraction-over-one.json`, `suspended-unknown-reason.json`, `unknown-type.json`
- `schemas/fixtures/stem-event/valid/` `cancelled.json`, `done.json`, `progress.json`, `resumed.json`, `started-fallback.json`, `suspended.json`
- `schemas/fixtures/stem-first-run/invalid/` `missing-selected.json`
- `schemas/fixtures/stem-first-run/valid/` `cpu-after-cuda-failure.json`, `cuda-selected.json`
- `schemas/fixtures/stem-model/invalid/` `bad-hop.json`, `bad-stem-name.json`, `pipeline-with-file.json`, `single-missing-file.json`
- `schemas/fixtures/stem-model/valid/` `htdemucs.json`, `pipeline.json`
- `schemas/fixtures/stem-provision-event/invalid/` `failed-with-cancelled-code.json`, `fraction-over-one.json`, `unknown-asset-kind.json`
- `schemas/fixtures/stem-provision-event/valid/` `analysis-done.json`, `cancelled.json`, `done.json`, `failed-offline.json`, `failed-pack-unconfirmed.json`, `progress-verify.json`, `started-resumed.json`
- `schemas/fixtures/stem-provision-status/invalid/` `missing-analysis-models.json`, `unknown-model-state.json`
- `schemas/fixtures/stem-provision-status/valid/` `windows-first-run.json`
- `schemas/fixtures/stem-runtime-pack/invalid/` `missing-ort-version.json`, `path-traversal-name.json`
- `schemas/fixtures/stem-runtime-pack/valid/` `directml-windows.json`
- `schemas/fixtures/stem-setup-plan/invalid/` `blocked-without-code.json`, `blocked-without-reason.json`, `consent-without-license.json`, `ready-with-blocked-code.json`
- `schemas/fixtures/stem-setup-plan/valid/` `linux-cpu-ready.json`, `windows-nvidia.json`
- `schemas/fixtures/stem-sources/invalid/` `pack-without-sha256.json`, `unknown-pack-id.json`
- `schemas/fixtures/stem-sources/valid/` `empty.json`, `mirror-and-packs.json`
- `spikes/stems/` `.gitignore`, `Cargo.lock`, `Cargo.toml`, `REPORT.md`
- `spikes/stems/src/` `main.rs`
- `spikes/stems/win/` `split.js`, `split.py`, `vram.sh`

### Validate

```bash
cargo test -p mint-studio-stems
```

<!-- agents:generated:end -->
