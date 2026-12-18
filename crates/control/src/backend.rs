//! The seam between the executor and the owners: one method per scope plus what undo and scripts need.
//! The app shell implements it with the live engine, library and queues; the CLI with in-process owners;
//! tests with fakes.

use serde_json::Value;

use crate::jobs::JobHandle;
use crate::protocol::{Domain, ErrorBody, ErrorCode, Workspace};
use crate::registry::CommandSpec;

/// One validated, permitted command on its way to its owner.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub spec: &'a CommandSpec,
    pub params: &'a Value,
}

/// How an owner call failed.
#[derive(Clone, Debug, PartialEq)]
pub enum BackendError {
    /// The owner refused or failed with its own code (`deck_empty`, `grid_locked`, `model_missing`…).
    Owner { domain: Domain, code: String, message: String },
    /// No answer in time (an engine command without `ack` in 2 s).
    Timeout(String),
    /// The job was cancelled.
    Cancelled,
    /// A bug; the message says where.
    Internal(String),
}

impl BackendError {
    pub fn owner(domain: Domain, code: impl Into<String>, message: impl Into<String>) -> Self {
        BackendError::Owner { domain, code: code.into(), message: message.into() }
    }

    pub fn to_error(&self) -> ErrorBody {
        match self {
            BackendError::Owner { domain, code, message } => ErrorBody::failed(*domain, code.clone(), message.clone()),
            BackendError::Timeout(message) => ErrorBody::new(ErrorCode::Timeout, message.clone()),
            BackendError::Cancelled => ErrorBody::new(ErrorCode::Cancelled, "The job was cancelled."),
            BackendError::Internal(message) => ErrorBody::new(ErrorCode::Internal, message.clone()),
        }
    }
}

pub type BackendResult<T> = Result<T, BackendError>;

/// What the executor drives. Every method gets a command that has passed validation, permissions and Booth
/// rules; `call.spec.calls` names the owner functions it should run.
pub trait Backend: Send + Sync {
    /// An `engine` scope command: sends the engine command(s) and answers at `ack` (`{applied_frame, late?}`).
    fn engine(&self, call: &Call) -> BackendResult<Value>;

    /// A `library` scope command that is not a job: library functions, analysis and stem reads, automix
    /// planning. Runs in-process.
    fn library(&self, call: &Call) -> BackendResult<Value>;

    /// An `app` scope command the executor does not answer itself (view state, output devices, quit). For
    /// `app.inspect` it returns the `library`, `workspace`, `decks`, `clock`, `mixer` and `grid` parts.
    fn app(&self, call: &Call) -> BackendResult<Value>;

    /// A `job` command (library scans and imports, analysis, stem setup and splits, exports, offline renders).
    /// Blocks until the job's terminal state, reporting progress and watching cancellation through `job`.
    fn job(&self, call: &Call, job: &JobHandle) -> BackendResult<Value>;

    /// Before an undoable command applies: the state its inverse needs (previous fields, membership, cues…).
    fn snapshot(&self, call: &Call) -> BackendResult<Value>;

    /// Reverts an applied undoable command from its `snapshot` and the `result` it produced (creates are
    /// inverted by deleting the uid in `result`).
    fn revert(&self, call: &Call, snapshot: &Value, result: &Value) -> BackendResult<()>;

    /// Runs `body` inside one library write transaction. `body` gets the backend to use for every call in the
    /// transaction and returns whether to commit; the answer is whether it committed.
    fn transaction(&self, body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool>;

    /// The app's workspace: the live one when attached; headless, the `welcome` of an app that runs, if any.
    fn workspace(&self) -> Option<Workspace>;
}
