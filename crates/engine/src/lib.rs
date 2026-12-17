//! The Mint Studio audio engine: decks of four stems, rendered ahead, mixed in one callback on one clock.
//!
//! `Engine` takes commands and returns events as in `docs/engine-protocol.md`; `backend` owns the output stream.
pub mod backend;
mod cache;
mod controls;
mod dsp;
mod engine;
mod fx;
mod mixer;
pub mod protocol;
mod render;

pub use fx::{Effect, FxContext};
pub use engine::{Engine, EngineConfig, Stats};
