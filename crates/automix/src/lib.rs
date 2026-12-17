//! Automix: plans a set from analysed tracks and compiles it into engine commands. Pure: no I/O, no clock, no randomness
//! beyond the request's seed. Contract: `docs/automix.md`.
mod arrange;
mod clock;
mod compile;
mod error;
mod facts;
mod order;
mod pick;
mod plan;
mod rng;
mod tune;
mod types;
mod validate;

pub use clock::Clock;
pub use compile::{compile, tag_of, At, BeatGrid, CacheRef, Command, CompileOptions, Playback, Position, Ramp, ScheduledCommand, Wire};
pub use error::Error;
pub use plan::plan;
pub use types::*;
pub use validate::validate;
