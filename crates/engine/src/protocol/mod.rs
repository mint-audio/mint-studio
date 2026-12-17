//! The engine command and event protocol, as typed messages that validate like the schemas do.
//!
//! The schemas and fixtures in `schemas/` are the contract; `tests/fixtures.rs` runs every fixture through these types.
mod command;
mod event;
mod types;

pub use command::*;
pub use event::*;
pub use types::*;
