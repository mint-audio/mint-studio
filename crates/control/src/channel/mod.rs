//! The localhost control channel (`control-channel`): newline-delimited JSON on 127.0.0.1 with a token from
//! the user-only port file, so the CLI and MCP server can attach to a running app.

mod client;
mod framing;
mod port_file;
mod server;

use std::fmt;
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::ClientKind;
use crate::events::EventKind;
use crate::protocol::{Request, Response, Workspace};
use crate::schemas::{contracts, first_error};

pub use client::{attach, AttachError, Attached, Hello};
pub use port_file::{new_token, port_file_path, read_port_file, write_port_file, PortFile};
pub use server::{serve_channel, AuditEntry, ChannelHandle, ClientsSink, ConnectedClient, ServeOptions};

/// Most bytes in one message, newline excluded.
pub const MESSAGE_MAX: usize = 1 << 20;
/// Most simultaneous connections.
pub const MAX_CLIENTS: usize = 8;

/// `{major, minor}` of the channel protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelVersion {
    pub major: u32,
    pub minor: u32,
}

impl ChannelVersion {
    pub const CURRENT: ChannelVersion = ChannelVersion { major: crate::CHANNEL_VERSION.0, minor: crate::CHANNEL_VERSION.1 };
}

/// Why a side closes the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseReason {
    AuthFailed,
    VersionMismatch,
    TooManyClients,
    MessageTooLarge,
    BadMessage,
    Timeout,
    AppQuit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloClient {
    pub kind: ClientKind,
    pub name: String,
}

/// One message, either direction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Message {
    Hello {
        channel: ChannelVersion,
        token: String,
        client: HelloClient,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allow_write: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allow_live: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grants: Option<Vec<String>>,
    },
    Welcome {
        app_version: String,
        channel: ChannelVersion,
        workspace: Workspace,
        registry_revision: u32,
    },
    Request {
        request: Request,
    },
    Response {
        response: Response,
    },
    Subscribe {
        events: Vec<EventKind>,
    },
    Event {
        event: String,
        payload: Value,
    },
    Closing {
        reason: CloseReason,
    },
}

impl Message {
    /// Parses one line and checks it against `control-channel`.
    pub fn parse(line: &[u8]) -> Result<Message, String> {
        let value: Value = serde_json::from_slice(line).map_err(|e| format!("not JSON: {e}"))?;
        if let Some((pointer, message)) = first_error(&contracts().channel, &value) {
            return Err(format!("not a control-channel message at {pointer}: {message}"));
        }
        serde_json::from_value(value).map_err(|e| e.to_string())
    }

    pub fn to_line(&self) -> Vec<u8> {
        let mut line = serde_json::to_vec(self).expect("a channel message serializes");
        line.push(b'\n');
        line
    }
}

/// A channel failure.
#[derive(Debug)]
pub enum ChannelError {
    Io(io::Error),
    /// The other side closed the connection, with its reason when it gave one.
    Closed(Option<CloseReason>),
    /// A live app already serves a channel for this data dir.
    AlreadyRunning,
}

impl fmt::Display for ChannelError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ChannelError::Io(e) => write!(f, "control channel: {e}"),
            ChannelError::Closed(Some(reason)) => write!(f, "control channel closed: {reason:?}"),
            ChannelError::Closed(None) => f.write_str("control channel closed"),
            ChannelError::AlreadyRunning => f.write_str("another app already serves the control channel for this data dir"),
        }
    }
}

impl std::error::Error for ChannelError {}

impl From<io::Error> for ChannelError {
    fn from(e: io::Error) -> Self {
        ChannelError::Io(e)
    }
}
