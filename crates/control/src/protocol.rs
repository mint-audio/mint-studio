//! `control-request`, `control-response` and `control-error-code` as Rust types.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::schemas::{contracts, first_error};

/// A client correlation id, echoed in the response.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(u64),
    Text(String),
}

/// One invocation of a registry command (`control-request`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<RequestId>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub detach: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Request {
    pub fn new(command: impl Into<String>, params: Value) -> Self {
        Request { command: command.into(), params: Some(params), ..Request::default() }
    }

    /// Parses and schema-checks a request; the error is an `invalid_params` response body.
    pub fn from_value(value: &Value) -> Result<Request, ErrorBody> {
        if let Some((pointer, message)) = first_error(&contracts().request, value) {
            let at = if pointer.is_empty() { String::new() } else { format!(" at {pointer}") };
            return Err(ErrorBody::new(ErrorCode::InvalidParams, format!("Not a control request{at}: {message}")));
        }
        serde_json::from_value(value.clone()).map_err(|e| ErrorBody::new(ErrorCode::InvalidParams, format!("Not a control request: {e}")))
    }
}

/// `control-error-code`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnknownCommand,
    InvalidParams,
    NotHeadless,
    NoApp,
    AuthFailed,
    VersionMismatch,
    RefusedReadOnly,
    RefusedLive,
    RefusedPath,
    RefusedWorkspace,
    ScriptInvalid,
    ScriptRolledBack,
    NothingToUndo,
    UnknownJob,
    TooManyClients,
    MessageTooLarge,
    Timeout,
    Cancelled,
    Failed,
    Internal,
}

impl ErrorCode {
    /// The CLI exit code for a response with this error: 2 for usage errors, 1 for the rest.
    pub fn exit_code(self) -> i32 {
        match self {
            ErrorCode::UnknownCommand | ErrorCode::InvalidParams | ErrorCode::ScriptInvalid => 2,
            _ => 1,
        }
    }
}

/// The owner domain of a `failed` error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    Engine,
    Library,
    Analysis,
    Stems,
    Automix,
    App,
}

/// Where a command ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ran {
    Headless,
    Attached,
}

/// The app's workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Workspace {
    Studio,
    Booth,
}

const MESSAGE_MAX: usize = 1024;

/// The `error` object of a failed response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<Domain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

impl ErrorBody {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        ErrorBody { code, message: clamp_message(message.into()), domain: None, domain_code: None, param: None, line: None }
    }

    /// An owner's error passed through as `failed`.
    pub fn failed(domain: Domain, domain_code: impl Into<String>, message: impl Into<String>) -> Self {
        ErrorBody { domain: Some(domain), domain_code: Some(domain_code.into()), ..ErrorBody::new(ErrorCode::Failed, message) }
    }

    pub fn with_param(mut self, pointer: impl Into<String>) -> Self {
        self.param = Some(pointer.into());
        self
    }

    pub fn with_line(mut self, line: u32) -> Self {
        self.line = Some(line);
        self
    }
}

fn clamp_message(message: String) -> String {
    let message = if message.is_empty() { "No message.".to_owned() } else { message };
    if message.len() <= MESSAGE_MAX {
        return message;
    }
    let mut end = MESSAGE_MAX - 3;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &message[..end])
}

/// The answer to one request (`control-response`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<RequestId>,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran: Option<Ran>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

/// Keeps `"result": null` as `Some(Value::Null)` so it survives a round trip.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

impl Response {
    pub fn ok(command: &str, result: Value, ran: Ran) -> Self {
        Response { id: None, ok: true, command: Some(command.to_owned()), result: Some(result), undo: None, job: None, ran: Some(ran), error: None }
    }

    /// An error response; `command` is kept only when it is a well-formed command id.
    pub fn error(command: Option<&str>, error: ErrorBody) -> Self {
        let command = command.filter(|c| is_command_id(c)).map(str::to_owned);
        Response { id: None, ok: false, command, result: None, undo: None, job: None, ran: None, error: Some(error) }
    }

    pub fn with_id(mut self, id: Option<RequestId>) -> Self {
        self.id = id;
        self
    }

    pub fn code(&self) -> Option<ErrorCode> {
        self.error.as_ref().map(|e| e.code)
    }

    /// The `control-response` JSON; checked against the schema in debug builds.
    pub fn to_value(&self) -> Value {
        let value = serde_json::to_value(self).expect("a response serializes");
        debug_assert!(first_error(&contracts().response, &value).is_none(), "response breaks control-response: {value}");
        value
    }
}

const NAMESPACES: [&str; 15] =
    ["deck", "mixer", "clock", "grid", "clip", "fx", "library", "crate", "track", "analysis", "stems", "set", "export", "view", "app"];

/// Whether `id` matches the `command_id` pattern of `control-command`.
pub fn is_command_id(id: &str) -> bool {
    if id.len() > 64 {
        return false;
    }
    let mut parts = id.split('.');
    let Some(namespace) = parts.next() else { return false };
    let mut segments = 0;
    for segment in parts {
        let mut chars = segment.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase());
        if !first_ok || !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
            return false;
        }
        segments += 1;
    }
    segments > 0 && NAMESPACES.contains(&namespace)
}
