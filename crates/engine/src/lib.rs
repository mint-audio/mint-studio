//! The Mint Studio audio engine: decks of four stems, rendered ahead, mixed in one callback on one clock.
//!
//! `Engine` takes commands and returns events as in `docs/engine-protocol.md`; `backend` owns the output stream.
pub mod backend;
mod cache;
mod clock;
mod controls;
mod dsp;
mod edit;
mod engine;
mod fx;
mod mixer;
mod pads;
pub mod protocol;
mod render;

pub use fx::{Effect, FxContext};
pub use engine::{Engine, EngineConfig, Stats};
