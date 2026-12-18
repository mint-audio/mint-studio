//! The channel server the app shell starts.

use std::io::BufReader;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::client::probe;
use super::framing::{read_frame, read_frame_by, write_message, FrameError};
use super::port_file::{new_token, port_file_path, read_port_file, write_port_file, PortFile};
use super::{ChannelError, ChannelVersion, CloseReason, HelloClient, Message, MAX_CLIENTS};
use crate::client::{Client, ClientKind, PathAccess};
use crate::executor::Executor;
use crate::protocol::Workspace;

/// One remote request, as the audit log records it: never params.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    pub client: ClientKind,
    pub name: String,
    pub command: String,
    /// `ok` or the error code.
    pub outcome: String,
}

pub type AuditSink = Arc<dyn Fn(&AuditEntry) + Send + Sync>;

/// One authenticated connection, for the app's "Remote control" indicator (docs/control.md, Clients). Never carries
/// grants or the token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConnectedClient {
    pub kind: ClientKind,
    pub name: String,
    pub allow_write: bool,
    pub allow_live: bool,
    /// RFC 3339 UTC with milliseconds: when its `welcome` was sent.
    pub connected_at: String,
}

/// Called with the whole client list, in connection order, each time a connection joins or leaves. It runs while the
/// list is locked, so calls arrive in order; it must not call [`ChannelHandle::clients`].
pub type ClientsSink = Arc<dyn Fn(&[ConnectedClient]) + Send + Sync>;

/// How the server runs.
#[derive(Clone)]
pub struct ServeOptions {
    /// Folders MCP clients may read besides their grants: the data dir and the Local files folders.
    pub read_roots: Vec<PathBuf>,
    /// The first message must be a `hello` within this (2 s).
    pub handshake_timeout: Duration,
    /// A connection with no message for this long is closed (5 minutes).
    pub idle_timeout: Duration,
    pub audit: AuditSink,
    /// Told of every change to the client list; [`ServeOptions::new`] ignores them.
    pub clients: ClientsSink,
}

impl ServeOptions {
    pub fn new(data_dir: &Path, audit: AuditSink) -> Self {
        ServeOptions {
            read_roots: vec![data_dir.to_path_buf()],
            handshake_timeout: Duration::from_secs(2),
            idle_timeout: Duration::from_secs(300),
            audit,
            clients: Arc::new(|_: &[ConnectedClient]| {}),
        }
    }
}

/// Most connections still waiting for their `hello`; each is closed at the handshake deadline.
const MAX_HANDSHAKES: usize = 32;

type Writer = Arc<Mutex<TcpStream>>;

/// An authenticated connection: where to write and who it is.
struct Connection {
    writer: Writer,
    client: ConnectedClient,
}

/// One taken slot of a connection count, given back on drop.
struct Slot<'a>(&'a AtomicUsize);

impl<'a> Slot<'a> {
    /// A slot of `count` when fewer than `max` are taken.
    fn take(count: &'a AtomicUsize, max: usize) -> Option<Slot<'a>> {
        if count.fetch_add(1, Ordering::SeqCst) < max {
            Some(Slot(count))
        } else {
            count.fetch_sub(1, Ordering::SeqCst);
            None
        }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Shared {
    exec: Arc<Executor>,
    options: ServeOptions,
    token: String,
    /// Connections past their handshake (at most `MAX_CLIENTS`).
    active: AtomicUsize,
    /// Connections still in their handshake (at most `MAX_HANDSHAKES`).
    handshaking: AtomicUsize,
    stopping: AtomicBool,
    connections: Mutex<Vec<Connection>>,
}

impl Shared {
    /// Changes the connection list and tells the clients sink, both under the lock. A change that leaves the list as
    /// it was tells nothing.
    fn change_connections(&self, change: impl FnOnce(&mut Vec<Connection>)) {
        let mut connections = self.connections.lock().expect("connections lock");
        let before = connections.len();
        change(&mut connections);
        if connections.len() != before {
            let clients: Vec<ConnectedClient> = connections.iter().map(|c| c.client.clone()).collect();
            (self.options.clients)(&clients);
        }
    }
}

/// The running server; dropping it says `app_quit` to every client, stops listening and removes the port file.
pub struct ChannelHandle {
    shared: Arc<Shared>,
    port: u16,
    port_file: PathBuf,
    accept: Option<JoinHandle<()>>,
}

impl ChannelHandle {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn port_file(&self) -> &Path {
        &self.port_file
    }

    /// The authenticated connections, in the order they connected.
    pub fn clients(&self) -> Vec<ConnectedClient> {
        self.shared.connections.lock().expect("connections lock").iter().map(|c| c.client.clone()).collect()
    }
}

impl Drop for ChannelHandle {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)), Duration::from_millis(500));
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        let mut connections = Vec::new();
        self.shared.change_connections(|list| connections = std::mem::take(list));
        for Connection { writer, .. } in connections {
            let mut stream = writer.lock().expect("writer lock");
            let _ = write_message(&mut *stream, &Message::Closing { reason: CloseReason::AppQuit });
            let _ = stream.shutdown(Shutdown::Both);
        }
        if read_port_file(&self.port_file).ok().flatten().is_some_and(|p| p.token == self.shared.token) {
            let _ = std::fs::remove_file(&self.port_file);
        }
    }
}

/// Starts the channel on 127.0.0.1 with an OS-chosen port and writes `<data dir>/control/port.json`. Refuses
/// when a live app already serves this data dir.
pub fn serve_channel(exec: Arc<Executor>, data_dir: &Path, options: ServeOptions) -> Result<ChannelHandle, ChannelError> {
    let port_file = port_file_path(data_dir);
    if let Ok(Some(existing)) = read_port_file(&port_file) {
        if probe(&existing, Duration::from_secs(2)) {
            return Err(ChannelError::AlreadyRunning);
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let token = new_token()?;
    write_port_file(
        &port_file,
        &PortFile {
            schema_version: 1,
            pid: std::process::id(),
            port,
            token: token.clone(),
            app_version: exec.version().to_owned(),
            channel: ChannelVersion::CURRENT,
            started_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        },
    )?;
    let shared = Arc::new(Shared {
        exec,
        options,
        token,
        active: AtomicUsize::new(0),
        handshaking: AtomicUsize::new(0),
        stopping: AtomicBool::new(false),
        connections: Mutex::new(Vec::new()),
    });
    let accept_shared = shared.clone();
    let accept = thread::Builder::new().name("control channel".into()).spawn(move || accept_loop(listener, accept_shared))?;
    Ok(ChannelHandle { shared, port, port_file, accept: Some(accept) })
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else { continue };
        let conn_shared = shared.clone();
        let _ = thread::Builder::new().name("control connection".into()).spawn(move || serve_connection(stream, &conn_shared));
    }
}

/// Constant-time token comparison.
fn token_matches(given: &str, expected: &str) -> bool {
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn close(writer: &Writer, reason: CloseReason) {
    let mut stream = writer.lock().expect("writer lock");
    let _ = write_message(&mut *stream, &Message::Closing { reason });
    let _ = stream.shutdown(Shutdown::Both);
}

fn send(writer: &Writer, message: &Message) -> bool {
    write_message(&mut *writer.lock().expect("writer lock"), message).is_ok()
}

/// Only authenticated connections count toward `MAX_CLIENTS`: a peer without the token holds a handshake slot for at
/// most the handshake timeout, however slowly it sends.
fn serve_connection(stream: TcpStream, shared: &Arc<Shared>) {
    let deadline = Instant::now() + shared.options.handshake_timeout;
    let Ok(read_half) = stream.try_clone() else { return };
    let writer: Writer = Arc::new(Mutex::new(stream));
    let Some(handshake) = Slot::take(&shared.handshaking, MAX_HANDSHAKES) else {
        return close(&writer, CloseReason::TooManyClients);
    };
    let mut reader = BufReader::new(read_half);

    let client = match read_frame_by(&mut reader, deadline) {
        Ok(line) => match Message::parse(&line) {
            Ok(Message::Hello { channel, token, client, allow_write, allow_live, grants }) => {
                if !token_matches(&token, &shared.token) {
                    return close(&writer, CloseReason::AuthFailed);
                }
                if channel.major != ChannelVersion::CURRENT.major {
                    return close(&writer, CloseReason::VersionMismatch);
                }
                remote_client(client, allow_write, allow_live, grants, &shared.options.read_roots)
            }
            _ => return close(&writer, CloseReason::BadMessage),
        },
        Err(FrameError::TooLarge) => return close(&writer, CloseReason::MessageTooLarge),
        Err(FrameError::Timeout) => return close(&writer, CloseReason::Timeout),
        Err(FrameError::Eof | FrameError::Io) => return,
    };
    drop(handshake);
    let Some(_active) = Slot::take(&shared.active, MAX_CLIENTS) else {
        return close(&writer, CloseReason::TooManyClients);
    };
    let welcome = Message::Welcome {
        app_version: shared.exec.version().to_owned(),
        channel: ChannelVersion::CURRENT,
        workspace: shared.exec.workspace().unwrap_or(Workspace::Studio),
        registry_revision: shared.exec.registry().revision(),
    };
    if !send(&writer, &welcome) {
        return;
    }
    let connected = ConnectedClient {
        kind: client.kind,
        name: client.name.clone(),
        allow_write: client.allow_write,
        allow_live: client.allow_live,
        connected_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    };
    shared.change_connections(|list| list.push(Connection { writer: writer.clone(), client: connected }));
    let _ = reader.get_ref().set_read_timeout(Some(shared.options.idle_timeout));

    let closed = Arc::new(AtomicBool::new(false));
    let subscription = Arc::new(shared.exec.subscribe(&[]));
    {
        let (subscription, writer, closed) = (subscription.clone(), writer.clone(), closed.clone());
        let _ = thread::Builder::new().name("control events".into()).spawn(move || {
            while !closed.load(Ordering::SeqCst) {
                if let Ok(event) = subscription.recv_timeout(Duration::from_millis(100)) {
                    if !send(&writer, &Message::Event { event: event.event, payload: event.payload }) {
                        return;
                    }
                }
            }
        });
    }

    loop {
        let line = match read_frame(&mut reader) {
            Ok(line) => line,
            Err(FrameError::TooLarge) => {
                close(&writer, CloseReason::MessageTooLarge);
                break;
            }
            Err(FrameError::Timeout) => {
                close(&writer, CloseReason::Timeout);
                break;
            }
            Err(FrameError::Eof | FrameError::Io) => break,
        };
        match Message::parse(&line) {
            Ok(Message::Request { request }) => {
                let is_job = shared.exec.registry().get(&request.command).is_some_and(|spec| spec.job);
                let (shared, writer, client) = (shared.clone(), writer.clone(), client.clone());
                let run = move || {
                    let command = request.command.clone();
                    let response = shared.exec.run(request, &client);
                    let outcome = response.code().map_or_else(|| "ok".to_owned(), |code| code_name(code));
                    (shared.options.audit)(&AuditEntry { client: client.kind, name: client.name.clone(), command, outcome });
                    send(&writer, &Message::Response { response });
                };
                if is_job {
                    let _ = thread::Builder::new().name("control job request".into()).spawn(run);
                } else {
                    run();
                }
            }
            Ok(Message::Subscribe { events }) => subscription.set(&events),
            Ok(Message::Closing { .. }) => break,
            Ok(_) | Err(_) => {
                close(&writer, CloseReason::BadMessage);
                break;
            }
        }
    }
    // The event forwarder stops within 100 ms and job requests still running end on their own; their
    // responses then have nowhere to go.
    closed.store(true, Ordering::SeqCst);
    let _ = writer.lock().expect("writer lock").shutdown(Shutdown::Both);
    shared.change_connections(|list| list.retain(|c| !Arc::ptr_eq(&c.writer, &writer)));
}

fn code_name(code: crate::protocol::ErrorCode) -> String {
    serde_json::to_value(code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// The executor client a `hello` describes. `allow_write` defaults to true for `cli`, false for `mcp`; grants
/// absent means any path for `cli`, only the read roots for `mcp`.
fn remote_client(hello: HelloClient, allow_write: Option<bool>, allow_live: Option<bool>, grants: Option<Vec<String>>, read_roots: &[PathBuf]) -> Client {
    let mcp = hello.kind == ClientKind::Mcp;
    let paths = match (grants, mcp) {
        (None, false) => PathAccess::Any,
        (grants, _) => {
            let grants: Vec<PathBuf> = grants.unwrap_or_default().into_iter().map(PathBuf::from).collect();
            PathAccess::Granted { read: read_roots.to_vec(), write: grants }
        }
    };
    Client {
        kind: hello.kind,
        name: hello.name,
        remote: true,
        allow_write: allow_write.unwrap_or(!mcp),
        allow_live: allow_live.unwrap_or(false),
        paths,
    }
}
