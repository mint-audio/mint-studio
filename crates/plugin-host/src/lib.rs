//! Plugin runtime for Mint Studio: manifests, permissions, lifecycle supervision and host-brokered network and sign-in.
//! Contract: `docs/plugin-api.md`.

pub mod audio;
pub mod auth;
pub mod fetch;
mod host_api;
pub mod keychain;
pub mod manifest;
pub mod permissions;
pub mod registry;
pub mod rpc;
pub mod runtime;
pub mod settings;
pub mod source;
pub mod state;
mod supervisor;
pub mod transport;

pub use registry::{HostConfig, HostError, LoadFailure, Registry, Scan};
pub use supervisor::{Event, PluginState, PluginStatus, Supervision};
