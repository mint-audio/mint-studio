# Track analysis

Contract owner: `analysis`. Status: **Contract v1 (reviewed: no)**. Plan: [ADR 0007](adr/0007-studio-and-booth-hybrid.md) item 7. Evidence: [ADR 0006](adr/0006-neural-beat-and-key-analysis.md). Schemas: [`analysis-result`](../schemas/analysis-result.schema.json), [`analysis-event`](../schemas/analysis-event.schema.json), [`analysis-override`](../schemas/analysis-override.schema.json); fixtures in `schemas/fixtures/<schema-name>/{valid,invalid}/`. Validate with `npm run contracts`.

`crates/analysis` (`mint-studio-analysis`) turns a track's decoded PCM into a beat grid, key, sections, energy, loudness and waveform data, caches them per track hash beside the stems, and runs a batch queue. It replaces `apps/studio/src-tauri/src/analysis.rs` and `waveform.rs`. It depends on `crates/mix` (engine: `mix::analysis::analyse`, `mix::grid::{fit, Onsets}`) and `crates/stems` (`audio::decode_track`, `DecodedTrack`, the analysis model registry and `session::open`). It never sends engine commands, never writes the stems cache and never stores user edits.

## Result (`analysis-result`)

| Field | Meaning |
| --- | --- |
| `schema_version` | `1`. Another value is not read; the track is re-analysed. |
| `analysis_version` | Integer, the crate's `ANALYSIS_VERSION` when written (`3` today). Bumped whenever any output for the same PCM and models changes. |
| `track_hash` | The stems cache hash: SHA-256 of the decoded interleaved f32 PCM, exactly `DecodedTrack.track_hash` from `audio::decode_track`. |
| `decode_sample_rate`, `duration_seconds` | Of the decoded PCM. |
| `analysed_at` | RFC 3339 UTC. |
| `bpm` | Tempo of the grid, 20–400; `null` exactly when `grid` is `null`. Steady grid (`trust ≥ SURE`): `60 / period`. Otherwise: 60 / median beat interval. |
| `grid` | `null` or `{beats[], downbeat_index, beats_per_bar, trust, source}`. `beats` are seconds from the start of the PCM, strictly ascending, ≥ 2 entries (the engine's `beat_grid.beats`). `downbeat_index < beats.length`. `beats_per_bar` 3 or 4 from analysis (see [Metre](#metre)), 2–12 from the user. `trust` 0–1 from `mix::grid::fit`; at `SURE` (0.55) or above `beats` is that steady grid, below it is the tracker's beats (follow drift, may be wrong). `source`: `dsp`, `neural`, `user`. |
| `key` | `null` or `{tonic 0–11 (0 = C), mode major\|minor, confidence 0–1, source}`. From analysis `source` is always `dsp` (the neural key is not built) and confidence is at most 0.85; `user` comes from an override. |
| `energy` | 0–1: `0.7 × loudness + 0.3 × tempo` as in `mix::analysis` (tempo term 0 without a grid). |
| `sections[]` | `{start_beat, beats, kind, energy, has_voice?}`, see below. Empty when `grid` is `null`. |
| `loudness` | `{integrated_lufs, true_peak_db, target_lufs, gain_db}`, see below. |
| `models` | `{beats, key}`: `{id, sha256}` of the neural model that produced that part, else `null`. A `neural` source requires its model. `key` is always `null`: the neural key is not built. The schema keeps its shape for when it is. |
| `voice_model_id` | Stem model whose voice stem set `has_voice`; absent when no stems entry was available, and then no section has `has_voice`. |

### Metre

`mix::analysis` decides 3 or 4 beats per bar and is not reliable on its own: it calls generated 4/4 drums at 90 bpm (every fourth kick louder) 3/4, and the same drums with every third kick louder 4/4. For a steady DSP grid (`trust ≥ SURE`) this crate checks the metre against the beats' own accents, the RMS level of the 50 ms after each beat:

- The bar is **3** when the loudest of the three beat positions averages at least 15 % of the mean beat level above the three positions' mean, and stands out more than 1.5 times as much as the loudest of four positions does (the waltz rule of `mix::analysis`). The bar then starts on `mix::analysis`'s downbeat if it also said 3, else on that loud position.
- Otherwise the bar is **4**. If `mix::analysis` said 4, its downbeat stays (it weighs the bass and chord changes too); if it said 3, the bar starts on the loudest of four positions when that clears the same 15 %, else on `mix::analysis`'s downbeat.

A grid below `SURE` keeps `mix::analysis`'s metre. The neural grid takes its bar length from the model's downbeats (3 when more bars are 3 beats long than 4, else 4). Once `mix::analysis` no longer reports 3 for 4/4 material the 3-to-4 correction no longer changes any grid and can be removed; the waltz rule stays.

### Sections

- `start_beat` is an index into `grid.beats` and a downbeat: `(start_beat − downbeat_index) mod beats_per_bar = 0`. `beats` is the length; every section but the last is whole bars; the last may end at `beats.length`. Sections are contiguous from the first downbeat to the last beat; pickup beats before `downbeat_index` belong to none. Automix's `end_beat` is `start_beat + beats`.
- Snapping: each `mix::analysis` section start (fractional track beats) moves to the nearest downbeat; sections that collapse to zero bars merge into the previous one.
- `kind` (`intro`, `verse`, `build`, `chorus`, `drop`, `break`, `bridge`, `outro`, `other`), from `mix::analysis` kinds: `Intro`, `Verse`, `Break`, `Outro`, `Other` keep their names. `Chorus` (the hook) is `chorus` when `has_voice` is true and `drop` otherwise. A section labelled `other` or `verse` directly before a `chorus` or `drop`, at most 16 bars long and with lower energy, is `build`. DSP never emits `bridge`; it exists for later models.
- `energy` 0–1 is `(dB + 45) / 40` of the section's mean power. `has_voice` is true when the voice stem carries at least 2 % of the mix's power there.

### Loudness

- `integrated_lufs`: ITU-R BS.1770-4 gated integrated loudness of the stereo PCM; `null` when no 400 ms block passes the −70 LUFS absolute gate (silence, or under 400 ms).
- `true_peak_db`: dBTP, 4× oversampled (BS.1770-4 Annex 2); −200 for digital silence.
- `target_lufs`: the target used, −30…−5, default **−10**. `gain_db` = `loudness::gain_db(integrated_lufs, true_peak_db, target_lufs)`: `d = target − integrated`; if `d > 0`, `d = min(d, max(0, −1 − true_peak_db))` (a boost never pushes peaks over −1 dBTP); clamp to −24…+12; `null` when `integrated_lufs` is `null`. Changing the target recomputes `gain_db` with that function; it never re-analyses. The engine's auto-gain applies `gain_db` (engine contract).

### No grid is not a failure

A track gets `grid: null`, `bpm: null`, `sections: []` when it is shorter than 8 s, when no onsets are found, or when the tracker yields fewer than two beats. `key` is `null` under 8 s or when no key stands out. Loudness, energy and the mix waveform are always produced. Consumers:

| Consumer | With `grid: null` |
| --- | --- |
| engine | `deck.load` without `beat_grid`: plays, no sync, no quantize, no beat jump or loop in beats; beat-based commands refused. |
| pad grid / capture | The track cannot be captured into a clip. |
| automix | The track is excluded from ordering and arrangement and reported. |
| library / UI | Shows "no grid"; the user can set one (an override). Waveform has no beat lines. |

`analyse` fails only for `invalid_input`, `decode_failed`, `empty_audio` (zero frames), `cache_io_failed` and `cancelled`.

## Overrides (`analysis-override`)

The library stores the user's grid and key per track hash; analysis never writes them. `effective(&result, &override) -> Result<AnalysisResult, AnalysisError>` (pure) applies one; an override whose `track_hash` differs is `invalid_input`:

| Override | Effect |
| --- | --- |
| `grid.kind: steady` `{bpm, anchor_seconds, beats_per_bar}` | Beats at `anchor + k × 60/bpm` for every `k` with time in `[0, duration)`; `downbeat_index` the smallest `i` with `i ≡ anchor's index (mod beats_per_bar)`; `trust 1`, `source user`. |
| `grid.kind: beats` | Used as given; beats not strictly ascending, or `downbeat_index` past the end, are `invalid_input`; `bpm` = 60 / median interval; `trust 1`, `source user`. |
| `grid.kind: none` | `grid`, `bpm` null, `sections` empty. |
| `key` object / `null` | `{tonic, mode, confidence 1, source user}` / `null`. |

Sections are re-snapped to the user grid by time: each start's time in the analysed grid moves to the nearest downbeat of the user grid. Energy and loudness are untouched. A user override always wins over a newer analysis; re-analysis never clears it. `effective` output is never written to `result.json`, so a cached file never has `source: user`.

## Waveform data v2

Two binary files share one layout: **mix** (written straight after decode, before any other stage, then `analysis.waveform`) and **stems** (per stem model, once a stems entry with `done` exists). All integers little-endian.

| Offset | Type | Field |
| --- | --- | --- |
| 0 | 4 bytes | magic `MSWF` (`4D 53 57 46`) |
| 4 | u16 | version, `2` |
| 6 | u8 | kind: `0` mix, `1` stems |
| 7 | u8 | lanes: `5` mix, `8` stems |
| 8 | u32 | `detail_bins` = ⌈frames × 100 / sample_rate⌉ |
| 12 | f32 | bins per second, `100.0` |
| 16 | u32 | `overview_bins` = min(`detail_bins`, 1024) |
| 20 | u32 | sample rate of the summarised audio (mix: decode rate; stems: stem file rate) |
| 24 | u64 | frames summarised |
| 32 | lanes × `detail_bins` bytes | detail, lane after lane |
| 32 + lanes × `detail_bins` | lanes × `overview_bins` bytes | overview, lane after lane |

Total size `32 + lanes × (detail_bins + overview_bins)`; a file of another size is invalid and rebuilt.

- Lanes, mix: `peak`, `rms` (full band), `low_peak` (< 200 Hz), `mid_peak` (200–2000 Hz), `high_peak` (> 2000 Hz). Bands are 4th-order Linkwitz–Riley crossovers on the mono sum `(L + R) / 2`. Lanes, stems (as v1): `voice_peak`, `voice_rms`, `drums_peak`, `drums_rms`, `bass_peak`, `bass_rms`, `rest_peak`, `rest_rms`.
- Frame `f` belongs to bin `⌊f × 100 / sample_rate⌋`. A byte is `round(clamp(level, 0, 1) × 255)` of the linear level: peak is max |x|, rms is √(mean x²) of the bin.
- Overview bin `i` covers detail bins `[⌊i × D / O⌋, ⌊(i + 1) × D / O⌋)`: peak lanes take the max, rms lanes √(mean of squares), both from the unquantised values.
- v1 (the shell's per-stem file, version `u32 1` with no magic) is not read; the shell's old `waveforms` store is obsolete.

## Cache

```
<cache>/analysis/<track-hash>/
  result.json                         analysis-result
  waveform-mix.v2.bin                 kind 0
  waveform-stems.<model-id>.v2.bin    kind 1, one per stem model
  .lock
```

- `<cache>` is the stems cache root and `<track-hash>` the same hash, so one track has `<cache>/stems/<h>/…` and `<cache>/analysis/<h>/…`. Analysis reads `<cache>/stems/<h>/<model>/` only when `done` exists and never writes there. Removing a stems entry leaves the analysis entry; a stems waveform is valid only while its entry's `done` exists and is not newer than the waveform file, else it is rebuilt.
- **Atomic writes:** each file is written to `<name>.<random>.tmp` in the same directory, flushed and fsynced, then renamed over the target. Readers ignore `*.tmp`; `Cache::sweep()` (startup) deletes `*.tmp` in entries whose `.lock` is free. Order: mix waveform, then `result.json`. A file is complete or absent; there is no `done` marker.
- **Lock:** a job holds `<cache>/analysis/<h>/.lock` (advisory, across processes: app and CLI) from the cache check to the last write. A job that finds it held waits, then re-reads the cache. A queue job gives the lock up while it is suspended, takes it again when it resumes and re-reads the cache: a current result written meanwhile is its result (`cached: true`).
- **Freshness** (`Cache::result(h, &Installed) -> Option<Cached { result, stale }>`, with `Installed` from `Analyzer::installed()`): a readable result is `stale` when `analysis_version < ANALYSIS_VERSION`; or `models.beats` is null (or has another `sha256`) while a verified beats model and a runtime are installed; or `models.key` differs from `Installed.key`, which is always `None` because the neural key is not built; or `voice_model_id` is absent while a stems entry with `done` exists. Stale results are served by `Cache::result` and used until a re-run (queued at `batch` priority by the caller) replaces them; `analyse`, and so every queue job, re-runs a stale entry rather than returning it. A changed `target_lufs` is not staleness.
- Entries are a few hundred KB, never evicted automatically; `Cache::purge(h)` removes one.

## Rust API

```rust
pub const ANALYSIS_VERSION: u32;                  // 3
pub enum Input { Path { path: PathBuf, track_hash: Option<String> }, Decoded(Arc<DecodedTrack /* stems: { pcm: PcmBuffer, track_hash } */>) }
pub struct Options { target_lufs: f64 /* -10 */, voice: Option<StemsRef /* {model_id} */>, force: bool }
pub struct Control { progress: Box<dyn Fn(Stage, f32) + Send + Sync>, waveform_ready: Box<dyn Fn(&str) + Send + Sync>, cancel: CancelToken }
pub enum Stage { Decode, Waveform, Loudness, Grid, Key, Sections, Write }   // Stage::done_fraction()
pub struct AnalysisError { code: ErrorCode, message: String }
pub struct Model { pub model: ModelRef /* {id, sha256} */, .. }   // Model::new(model, opener), Model::net() opens once
pub struct ModelSet { pub beats: Option<Model> }
impl ModelSet {
    pub fn none() -> Self;                                        // DSP only
    pub fn installed(registry: &Registry, runtime_dir: &Path, bench_path: &Path) -> Self;
    pub fn wanted(&self) -> Installed;
}
pub struct Installed { pub beats: Option<ModelRef>, pub key: Option<ModelRef> /* always None */ }
impl Analyzer {
    pub fn new(cache_dir: &Path, models: ModelSet) -> Self;
    pub fn cache(&self) -> &Cache;
    pub fn installed(&self) -> Installed;                         // the models a current result must have used
    pub fn analyse(&self, input: Input, opts: &Options, ctl: &Control) -> Result<AnalysisResult, AnalysisError>;
}
pub fn effective(result: &AnalysisResult, ov: &Override) -> Result<AnalysisResult, AnalysisError>;
pub enum GridOverride { Steady { bpm, anchor_seconds, beats_per_bar }, Beats { beats, downbeat_index, beats_per_bar }, None {} }
pub fn beat_grid(result: &AnalysisResult) -> Option<BeatGrid>;   // engine deck.load beat_grid shape
pub mod loudness { pub fn gain_db(integrated: Option<f64>, true_peak_db: f64, target: f64) -> Option<f64>; }
impl Cache { result, waveform_mix(h) -> Option<Vec<u8>>, waveform_stems(h, model_id) -> Result<Vec<u8>, AnalysisError>, purge, sweep }
```

- `ModelSet::installed` holds the beats model when `Registry::verify_analysis("beat-this-small0")` succeeds and `runtime_dir` has a runtime pack with the CPU provider; otherwise it is `ModelSet::none()`. `bench_path` is the stems engine's `bench.json`, passed to `session::open`. `GridOverride::None {}` serialises as `{"kind": "none"}`.
- `Input::Path` with a `track_hash` checks the cache before decoding; it decodes through `mint_studio_stems::audio::decode_track` (analysis has no decoder of its own, so the hash is identical to the stems cache's), and the real hash is used (and reported) if it differs. `Input::Decoded` takes the stems crate's `Arc<DecodedTrack>` unchanged (from `decode_track` or a batch's `on_decoded`) and skips decode and hashing: a track is **decoded once** and the same `Arc` goes to `Splitter::split` (`Input::Decoded`) and `analyse`, with no PCM copy. Analysis resamples a private 44.1 kHz copy for `mix::analysis` (its `RATE`); waveform and loudness run at the decode rate.
- A current cached result is returned without work unless `force`. `voice` names a stems entry whose voice stem sets `has_voice`; without it the newest `done` entry of the track is used if any. A voice stem that cannot be read is treated as no entry (no `voice_model_id`, no `has_voice`); it does not fail the job.
- Stages and their share of `fraction`: `decode` 0.10, `waveform` 0.05, `loudness` 0.05, `grid` 0.55, `key` 0.10, `sections` 0.10, `write` 0.05. `Control.progress` is called with the job's fraction when each stage ends, and inside `grid` too when a beats model runs: once when the DSP tracker is done (35 % of the stage) and after each model chunk. It is monotonic. Checkpoints (cancel, suspend) are between stages and between model chunks.
- A cache hit (a current result, without `force`) calls neither `progress` nor `waveform_ready`, not even for `decode`: an `Input::Path` hit with a known hash is not decoded at all, and an `Input::Decoded` hit reports nothing.
- `Cache::waveform_stems` builds the stems file on first call from the entry (`stems_not_ready` without `done`, `invalid_input` for a hash or model id outside their patterns).

### DSP now, neural when installed

| Part | Now | With ADR 0006 models |
| --- | --- | --- |
| Beats, downbeats, tempo | `mix::analysis::analyse` (port of Mint v3 with Studio's tempo fixes), with this crate's double-time check (a steady grid at or below 100 bpm whose half-beats hit onsets at least 0.7 as strong as its beats is refitted at double tempo and kept if still `SURE`) and [metre](#metre) check | `beat-this-small0` beat and downbeat activations → peak picking → `mix::grid::fit` with the first downbeat; same `trust`, `SURE` and output shape; `source: neural` |
| Key | This crate's HPCP (`key.rs`, about 0.19 s frames, 50 Hz–5 kHz) against Krumhansl–Kessler profiles; not `mix::analysis`'s chroma, whose key estimate is private and missing when it finds no beat | **Not built.** `keycnn` needs a constant-Q front end that matches its reference, and the crate has none. The key is always `dsp`, `models.key` always `null`, and `Installed.key` always `None` |
| Sections, energy, loudness, waveform | DSP | DSP |

Models come from `Registry::verify_analysis(id)` and run through `session::open` (CPU, per `stem-analysis-model`). Each session opens lazily once per process and is shared by workers. A missing model or runtime means DSP with no event; a model that fails to open or run falls back to DSP for that part, listed in `analysis.done.fallback_from`; neither fails the job.

### Queue (`analysis-event`)

```rust
let q = Queue::start(analyzer: Arc<Analyzer>, workers: usize /* default max(1, min(4, cores / 4)) */);
q.submit(Job { job_id, input, priority: Priority::Deck | Priority::Batch, options }) -> Result<(), AnalysisError>; // queue_closed after shutdown
q.submit(Job { job_id, input, priority, options, on_decoded: Some(Box::new(|track: Arc<DecodedTrack>| …)) });   // optional
q.set_priority(&job_id, priority) -> bool; q.cancel(&job_id) -> bool;   // false: the job is not in the queue
q.events() -> Receiver<AnalysisEvent>; q.shutdown();
```

- `events()` gives each caller its own receiver with every event from that moment on; events sent before it was called are not replayed, so subscribe before submitting. Dropped receivers are forgotten.
- `on_decoded` is called once with the job's `Arc<DecodedTrack>`, so a split can take it (`Input::Decoded`) without decoding again. A job with it decodes even when its result is cached.

- `deck` (a deck load, or the user asking for one track) runs before every `batch` job, FIFO within a priority. With no idle worker, the most recently started running `batch` job is **suspended** at its next checkpoint, keeps its state and resumes first among batch jobs; at most `workers` jobs are suspended.
- A submit whose known `track_hash` matches a queued or running job joins it: the priority becomes the higher one and every joined `job_id` gets its own terminal event. Only a verified hash is joined (an `Input::Decoded` job's, or a `Path` job's once decoded, when the real hash replaces the caller's), and only with compatible options: the same `voice`, and `force` only when the running job is forced too. `target_lufs` may differ, since it only sets `gain_db`, which each read recomputes for its target. A job with `on_decoded` joins only a job that has decoded the track and is called with its `Arc`.
- Cancel is cooperative at checkpoints; files already renamed into place stay (each is complete).

| Event | Fields |
| --- | --- |
| `analysis.started` | `priority`; when a worker first takes the job |
| `analysis.progress` | `stage`, `fraction` of the job, monotonic, at most 10 a second |
| `analysis.waveform` | `track_hash`; `waveform-mix.v2.bin` is in place |
| `analysis.done` | `track_hash`, `cached`, `seconds` (excluding suspension), optional `fallback_from[] {part, model_id, reason}` |
| `analysis.failed` | `error_code`, `message` |
| `analysis.cancelled` | none |

A cache hit emits `started` then `done` with `cached: true`, and no `progress` or `waveform`. Error codes: `invalid_input`, `decode_failed`, `empty_audio`, `stems_not_ready` (only from `waveform_stems`), `cache_io_failed`, `queue_closed`, `cancelled` (only as `AnalysisError`, never in `analysis.failed`).

## Accuracy

Measured in ADR 0006 on GiantSteps (EDM only, two-minute previews): tempo within ±4 % for 46 of 100 tracks with the DSP path, 83 with `beat-this-small0`; key exact for 30 % of 604 tracks with Mint's DSP, 67 % with MusicalKeyCNN. Beat and downbeat positions, sections, and anything outside EDM were not measured. So: without models, expect about half of tempos and a third of keys to need correcting; with the beats model, about one in six tempos. Low `trust` grids and DSP keys are shown as unsure, and user overrides always take precedence. The 4–7 s CPU cost of a four-minute track with models is ADR 0006's figure; the crate reports measured `seconds` per job.
