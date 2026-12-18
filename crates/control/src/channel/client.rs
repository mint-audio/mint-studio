//! The channel client the CLI and MCP server attach with.

use std::collections::HashMap;
use std::io::BufReader;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::json;

use super::framing::{read_frame, write_message, FrameError};
use super::port_file::{pid_alive, port_file_path, read_port_file, PortFile};
use super::{ChannelError, ChannelVersion, CloseReason, HelloClient, Message};
use crate::client::ClientKind;
use crate::events::{ChannelEvent, EventKind};
use crate::protocol::{ErrorBody, ErrorCode, Ran, Request, RequestId, Response, Workspace};

/// The command whose answer may be the channel closing.
const QUIT: &str = "app.quit";

/// A port file whose app does not answer within this is stale.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// What the client says in `hello`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub kind: ClientKind,
    pub name: String,
    /// `None`: the default for the kind (true for `cli`, false for `mcp`).
    pub allow_write: Option<bool>,
    pub allow_live: bool,
    /// Absolute folders path params may name; `None` for a `cli` means any path.
    pub grants: Option<Vec<PathBuf>>,
}

/// Why attaching failed.
#[derive(Debug)]
pub enum AttachError {
    /// No port file, a stale one, or no answer: run headless or answer `no_app`.
    NoApp,
    /// The app answered and refused (`auth_failed`, `version_mismatch`, `too_many_clients`…).
    Refused(CloseReason),
}

impl AttachError {
    /// The response a command gets when attaching failed.
    pub fn to_error(&self) -> ErrorBody {
        match self {
            AttachError::NoApp => ErrorBody::new(ErrorCode::NoApp, "No running app answered."),
            AttachError::Refused(CloseReason::AuthFailed) => ErrorBody::new(ErrorCode::AuthFailed, "The app refused the token in the port file."),
            AttachError::Refused(CloseReason::VersionMismatch) => {
                ErrorBody::new(ErrorCode::VersionMismatch, "The app speaks another control channel version.")
            }
            AttachError::Refused(CloseReason::TooManyClients) => ErrorBody::new(ErrorCode::TooManyClients, "The app has too many control clients."),
            AttachError::Refused(reason) => ErrorBody::new(ErrorCode::Internal, format!("The app closed the channel: {reason:?}.")),
        }
    }
}

/// Waiting requests by wire id; `None` once the connection is gone.
type Pending = Arc<Mutex<Option<HashMap<u64, Sender<Response>>>>>;

/// A connection to a running app.
pub struct Attached {
    writer: Mutex<TcpStream>,
    pending: Pending,
    events: Mutex<Receiver<ChannelEvent>>,
    closed: Arc<Mutex<Option<CloseReason>>>,
    next_id: AtomicU64,
    app_version: String,
    workspace: Workspace,
    registry_revision: u32,
}

fn connect(port_file: &PortFile, timeout: Duration) -> Option<TcpStream> {
    let stream = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port_file.port)), timeout).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    Some(stream)
}

/// Whether the port file's app still runs and welcomes its token. Any refusal means another process holds the port:
/// the app that wrote the token would accept it.
pub(super) fn probe(port_file: &PortFile, timeout: Duration) -> bool {
    if !pid_alive(port_file.pid) {
        return false;
    }
    let hello = Hello { kind: ClientKind::Cli, name: "mint-studio probe".into(), allow_write: Some(false), allow_live: false, grants: None };
    match handshake(port_file, &hello, timeout) {
        Ok((stream, _)) => {
            let _ = stream.shutdown(Shutdown::Both);
            true
        }
        Err(_) => false,
    }
}

fn handshake(port_file: &PortFile, hello: &Hello, timeout: Duration) -> Result<(TcpStream, Message), AttachError> {
    let mut stream = connect(port_file, timeout).ok_or(AttachError::NoApp)?;
    let message = Message::Hello {
        channel: ChannelVersion::CURRENT,
        token: port_file.token.clone(),
        client: HelloClient { kind: hello.kind, name: hello.name.clone() },
        allow_write: hello.allow_write,
        allow_live: hello.allow_live.then_some(true),
        grants: hello.grants.as_ref().map(|g| g.iter().map(|p| p.to_string_lossy().into_owned()).collect()),
    };
    write_message(&mut stream, &message).map_err(|_| AttachError::NoApp)?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|_| AttachError::NoApp)?);
    let line = read_frame(&mut reader).map_err(|_| AttachError::NoApp)?;
    match Message::parse(&line) {
        Ok(Message::Closing { reason }) => Err(AttachError::Refused(reason)),
        Ok(welcome @ Message::Welcome { .. }) => Ok((stream, welcome)),
        _ => Err(AttachError::NoApp),
    }
}

/// Attaches to the app serving `data_dir`, if one answers within 2 s. A port file whose pid is gone is stale: nothing
/// is sent to its port.
pub fn attach(data_dir: &Path, hello: &Hello) -> Result<Attached, AttachError> {
    let port_file = read_port_file(&port_file_path(data_dir)).ok().flatten().filter(|p| pid_alive(p.pid)).ok_or(AttachError::NoApp)?;
    let (stream, welcome) = handshake(&port_file, hello, ANSWER_TIMEOUT)?;
    let Message::Welcome { app_version, workspace, registry_revision, .. } = welcome else { return Err(AttachError::NoApp) };
    stream.set_read_timeout(None).map_err(|_| AttachError::NoApp)?;
    let read_half = stream.try_clone().map_err(|_| AttachError::NoApp)?;
    let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
    let closed: Arc<Mutex<Option<CloseReason>>> = Arc::default();
    let (events_tx, events_rx) = mpsc::channel();
    {
        let (pending, closed) = (pending.clone(), closed.clone());
        thread::Builder::new()
            .name("control client".into())
            .spawn(move || read_loop(read_half, pending, closed, events_tx))
            .map_err(|_| AttachError::NoApp)?;
    }
    Ok(Attached {
        writer: Mutex::new(stream),
        pending,
        events: Mutex::new(events_rx),
        closed,
        next_id: AtomicU64::new(1),
        app_version,
        workspace,
        registry_revision,
    })
}

fn read_loop(stream: TcpStream, pending: Pending, closed: Arc<Mutex<Option<CloseReason>>>, events: Sender<ChannelEvent>) {
    let mut reader = BufReader::new(stream);
    loop {
        let line = match read_frame(&mut reader) {
            Ok(line) => line,
            Err(FrameError::Timeout) => continue,
            Err(_) => break,
        };
        match Message::parse(&line) {
            Ok(Message::Response { response }) => {
                let id = match &response.id {
                    Some(RequestId::Number(n)) => *n,
                    _ => continue,
                };
                if let Some(tx) = pending.lock().expect("pending lock").as_mut().and_then(|p| p.remove(&id)) {
                    let _ = tx.send(response);
                }
            }
            Ok(Message::Event { event, payload }) => {
                let _ = events.send(ChannelEvent { event, payload });
            }
            Ok(Message::Closing { reason }) => {
                *closed.lock().expect("closed lock") = Some(reason);
                break;
            }
            _ => break,
        }
    }
    *pending.lock().expect("pending lock") = None;
}

impl Attached {
    pub fn app_version(&self) -> &str {
        &self.app_version
    }

    /// The app's workspace at `welcome`.
    pub fn workspace(&self) -> Workspace {
        self.workspace
    }

    pub fn registry_revision(&self) -> u32 {
        self.registry_revision
    }

    /// Why the app closed the connection, once it has.
    pub fn closed(&self) -> Option<CloseReason> {
        *self.closed.lock().expect("closed lock")
    }

    /// Sends one request and waits for its response (a job waits for its end unless `detach`). The caller's id
    /// is kept; the wire carries the client's own. An `app.quit` the app received may close the channel before its
    /// response arrives: that close is its success.
    pub fn request(&self, request: Request) -> Result<Response, ChannelError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let caller_id = request.id.clone();
        let quit = request.command == QUIT && !request.dry_run;
        let (tx, rx) = mpsc::channel();
        match self.pending.lock().expect("pending lock").as_mut() {
            Some(pending) => pending.insert(id, tx),
            None => return Err(ChannelError::Closed(self.closed())),
        };
        let message = Message::Request { request: Request { id: Some(RequestId::Number(id)), ..request } };
        if let Err(e) = write_message(&mut *self.writer.lock().expect("writer lock"), &message) {
            if let Some(pending) = self.pending.lock().expect("pending lock").as_mut() {
                pending.remove(&id);
            }
            return Err(e.into());
        }
        match rx.recv() {
            Ok(response) => Ok(response.with_id(caller_id)),
            Err(_) if quit => Ok(Response::ok(QUIT, json!({}), Ran::Attached).with_id(caller_id)),
            Err(_) => Err(ChannelError::Closed(self.closed())),
        }
    }

    /// Replaces the subscribed event groups; `[]` unsubscribes.
    pub fn subscribe(&self, events: &[EventKind]) -> Result<(), ChannelError> {
        write_message(&mut *self.writer.lock().expect("writer lock"), &Message::Subscribe { events: events.to_vec() })?;
        Ok(())
    }

    /// The next event, waiting at most `timeout`.
    pub fn next_event(&self, timeout: Duration) -> Option<ChannelEvent> {
        match self.events.lock().expect("events lock").recv_timeout(timeout) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        if let Ok(stream) = self.writer.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}
