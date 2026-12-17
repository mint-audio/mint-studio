# ADR 0006: Neural beat and key analysis

Status: Accepted

## Context

A DJ app needs a correct tempo, beat grid, downbeat and key for every track. Mint's analysis is plain DSP (`services/analysis-rs/src/v3/rhythm.rs`, `dsp.rs::estimate_key`). Measured on this machine against GiantSteps (EDM, two-minute previews):

| Method | Tempo within ±4% (100 tracks) | Key exact (604 tracks) |
| --- | --- | --- |
| Mint v3 (real binary) | 39 | 30% |
| Studio port of Mint v3 with two tempo fixes | 46 | not re-run on 604 |
| Beat This! `small0` (ONNX Runtime) | 83 | n/a |
| Beat This! `final0` (ONNX Runtime) | 85 | n/a |
| MusicalKeyCNN (ONNX Runtime) | n/a | 67% |

Beat and downbeat positions were not measured: GiantSteps has no beat annotations. The material is EDM only.

## Decision

- Beats, tempo and downbeats come from Beat This! `small0` (CPJKU, MIT code and weights) run through ONNX Runtime. Its beats are fitted to a steady grid with `mix::grid::fit`, which also gives `trust`.
- Key comes from MusicalKeyCNN (MIT), once the Rust constant-Q front end is shown to match the reference within tolerance. Until then key stays on the DSP estimate.
- The ported Mint DSP path stays as the fallback when the model files or runtime are missing, and provides sections and energy.
- The code lives in `crates/analysis` (engine domain). It loads ONNX Runtime through the stems crate's runtime API, and its model files are installed by the stems provisioner, so there is one runtime and one install path.
- Essentia is not adopted (AGPL). Mint's Discogs-EffNet weights are not adopted (CC BY-NC-SA).

## Consequences

Analysis of a four-minute track costs about 4 to 7 s on CPU instead of about 1 s. Two more model files (10 MB and 2 MB) must be hosted and their licenses confirmed by a person before release, like the stem models. Results are cached per track hash, next to the stems.
