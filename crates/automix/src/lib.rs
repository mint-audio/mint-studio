//! Automix: plans a set (or a transition preview) from analysed tracks, ranks what could come next, and compiles a plan
//! into engine commands. Pure: no I/O, no clock, no randomness beyond the request's seed. Contract: `docs/automix.md`.
mod arrange;
mod clock;
mod compile;
mod error;
mod facts;
mod order;
mod pick;
mod plan;
mod preview;
mod rng;
mod suggest;
mod tune;
mod types;
mod validate;

pub use clock::Clock;
pub use compile::{compile, tag_of, At, BeatGrid, CacheRef, Command, CompileOptions, DeckSlot, MixRef, Playback, Position, Ramp, Route, ScheduledCommand, Wire};
pub use error::Error;
pub use plan::plan;
pub use suggest::suggest;
pub use types::*;
pub use validate::validate;
