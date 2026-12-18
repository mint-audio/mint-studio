//! Mint Studio's control layer: the command registry every action goes through, the executor (validation,
//! permissions, Booth rules, undo, scripts, jobs), the localhost control channel and the MCP server. See
//! `docs/control.md`.

mod backend;
pub mod channel;
mod client;
mod events;
mod executor;
#[cfg(feature = "headless")]
pub mod headless;
mod jobs;
pub mod mcp;
mod protocol;
mod registry;
mod schemas;

pub use backend::{Backend, BackendError, BackendResult, Call};
pub use client::{Client, ClientKind, PathAccess};
pub use events::{ChannelEvent, EventKind, Subscription};
pub use executor::{Executor, Mode, Refusal};
pub use jobs::{library_job_counts, JobHandle, JobInfo, JobState};
pub use protocol::{is_command_id, Domain, ErrorBody, ErrorCode, Ran, Request, RequestId, Response, Workspace};
pub use registry::{Access, CommandSpec, Effect, Filter, Modifier, PadKey, PadKeymaps, ParamsSchema, PathParam, Registry, RegistryError, Scope, Shortcut, PAD_KEY_COMMAND};
pub use schemas::{bundle, compile, contract_schema, contract_schemas};

/// Control channel protocol version `(major, minor)`.
pub const CHANNEL_VERSION: (u32, u32) = (1, 0);
