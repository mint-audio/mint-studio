//! Track analysis (`docs/analysis.md`): beat grid with trust, key, energy, bar-snapped sections, loudness and waveform data
//! v2 of a decoded track, cached per track hash beside the stems cache, and a queue that runs it in the background.
//!
//! The grid comes from the Beat This! model of ADR 0006 when its verified weights and an ONNX Runtime pack are installed
//! (`ModelSet::installed`), else from `mint_studio_mix::analysis` (DSP); sections from `mint_studio_mix::analysis`; the key
//! from this crate's HPCP and Krumhansl–Kessler profiles; loudness from ITU-R BS.1770-4.
pub mod analyzer;
pub mod beatnet;
pub mod cache;
pub mod error;
pub mod grid;
pub mod key;
pub mod loudness;
pub mod models;
pub mod overrides;
pub mod queue;
pub mod stems;
pub mod types;
pub mod waveform;

pub use analyzer::{Analyzer, CancelToken, Control, Input, OnDecoded, Options, Stage, StemsRef, ANALYSIS_VERSION};
pub use cache::{Cache, Cached, Installed};
pub use error::{AnalysisError, ErrorCode};
pub use models::{Model, ModelSet};
pub use overrides::{beat_grid, effective, BeatGrid, GridOverride, KeyOverride, Override};
pub use queue::{AnalysisEvent, Job, Priority, Queue};
pub use types::AnalysisResult;
