//! Stem splitting: model registry, ONNX Runtime provider policy with child-process benchmarks, chunked splitting and the stem cache.
//! Contract: `docs/stems.md`.

pub mod audio;
pub mod bench;
pub mod cache;
pub mod device;
pub mod engine;
pub mod error;
pub mod fetch;
mod infer;
pub mod policy;
pub mod provision;
pub mod queue;
pub mod registry;
pub mod runtime;
pub mod session;
pub mod splitter;
pub mod types;
pub mod worker;

pub use error::{ProvisionError, SplitError};
/// The `ort` crate this runtime is built with; sessions from [`session::open`] are `ort::session::Session`.
pub use ort;
