//! MIDI controllers for Mint Studio: declarative mappings, dispatch to engine control paths,
//! LED and meter feedback, learn mode and hot-plug. Engine-agnostic: it talks to the engine through
//! [`ControlSink`] and [`StateSource`].

pub mod catalog;
pub mod commands;
pub mod curve;
pub mod dispatch;
pub mod engine_link;
pub mod feedback;
pub mod learn;
pub mod mapping;
pub mod message;
pub mod mux;
pub mod ports;
pub mod registry;
pub mod runtime;
pub mod sink;
pub mod state;
pub mod value;

pub use catalog::Catalog;
pub use commands::Commands;
pub use dispatch::{CommandFire, Dispatcher};
pub use feedback::OutputEngine;
pub use mapping::{LoadError, Mapping};
pub use runtime::{Command, Hardware, Notice, Runtime, Settings};
pub use sink::{ControlSink, Rejection, StateChange, StateSource};
pub use value::ControlValue;
