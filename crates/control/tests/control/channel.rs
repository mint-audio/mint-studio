use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use mint_studio_control::channel::{
    attach, port_file_path, read_port_file, serve_channel, write_port_file, AttachError, AuditEntry, ChannelError, ChannelHandle, CloseReason,
    ConnectedClient, Hello, ServeOptions,
};
use mint_studio_control::mcp::{McpOptions, McpServer};
use mint_studio_control::{
    compile, contract_schema, ChannelEvent, ClientKind, ErrorCode, EventKind, Executor, Mode, Ran, Request, RequestId, Workspace,
};
use serde_json::{json, Value};

use crate::support::{assert_contract, Fake, T1};

struct App {
    fake: Arc<Fake>,
    exec: Arc<Executor>,
    audit: Arc<Mutex<Vec<AuditEntry>>>,
    handle: Option<ChannelHandle>,
    dir: tempfile::TempDir,
}

fn app_with(fake: Fake, tweak: impl FnOnce(&mut ServeOptions)) -> App {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(fake);
    let exec = Arc::new(Executor::new(fake.clone(), Mode::Attached, "0.1.0-test"));
    let audit: Arc<Mutex<Vec<AuditEntry>>> = Arc::default();
    let sink = audit.clone();
    let mut options = ServeOptions::new(dir.path(), Arc::new(move |e: &AuditEntry| sink.lock().unwrap().push(e.clone())));
    tweak(&mut options);
    let handle = serve_channel(exec.clone(), dir.path(), options).unwrap();
    App { fake, exec, audit, handle: Some(handle), dir }
}

fn app() -> App {
    app_with(Fake::new(), |_| {})
}

fn cli() -> Hello {
    Hello { kind: ClientKind::Cli, name: "mint".into(), allow_write: None, allow_live: false, grants: None }
}

fn mcp_hello() -> Hello {
    Hello { kind: ClientKind::Mcp, name: "mint mcp".into(), allow_write: None, allow_live: false, grants: None }
}

/// A raw connection for protocol-level tests.
fn raw(dir: &Path) -> (TcpStream, BufReader<TcpStream>, String) {
    let port_file = read_port_file(&port_file_path(dir)).unwrap().unwrap();
    let stream = TcpStream::connect(("127.0.0.1", port_file.port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let reader = BufReader::new(stream.try_clone().unwrap());
    (stream, reader, port_file.token)
}

fn read_message(reader: &mut BufReader<TcpStream>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
}

fn hello(token: &str, major: u32) -> String {
    format!("{}\n", json!({"type": "hello", "channel": {"major": major, "minor": 0}, "token": token, "client": {"kind": "cli", "name": "raw"}}))
}

#[test]
fn port_file_is_private_valid_and_removed_on_exit() {
    let mut app = app();
    let path = port_file_path(app.dir.path());
    let text: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(compile(contract_schema("control-port-file.schema.json")).unwrap().is_valid(&text), "{text}");
    let port_file = read_port_file(&path).unwrap().unwrap();
    assert_eq!((port_file.pid, port_file.port), (std::process::id(), app.handle.as_ref().unwrap().port()));
    assert_eq!(port_file.token.len(), 43);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let attached = attach(app.dir.path(), &cli()).unwrap();
    drop(app.handle.take());
    assert!(!path.exists());
    let deadline = Instant::now() + Duration::from_secs(5);
    while attached.closed().is_none() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(attached.closed(), Some(CloseReason::AppQuit));
    assert!(matches!(attached.request(Request::new("app.version", json!({}))), Err(ChannelError::Closed(Some(CloseReason::AppQuit))) | Err(ChannelError::Io(_))));
    assert!(matches!(attach(app.dir.path(), &cli()), Err(AttachError::NoApp)));
}

#[test]
fn requests_round_trip_with_ids_and_audit() {
    let app = app();
    let attached = attach(app.dir.path(), &cli()).unwrap();
    assert_eq!((attached.workspace(), attached.app_version(), attached.registry_revision()), (Workspace::Studio, "0.1.0-test", mint_studio_control::Registry::shipped().revision()));
    let request = Request { id: Some(RequestId::Text("rate-1".into())), ..Request::new("track.rate", json!({"uids": [T1], "rating": 4})) };
    let response = attached.request(request).unwrap();
    assert_contract(&response);
    assert_eq!((response.id, response.ran, response.undo), (Some(RequestId::Text("rate-1".into())), Some(Ran::Attached), Some(true)));
    assert_eq!(app.fake.rating(T1), 4);
    let refused = attached.request(Request::new("deck.flip", json!({"secret": "/home/someone/private.wav"}))).unwrap();
    assert_eq!(refused.code(), Some(ErrorCode::UnknownCommand));
    let audit = app.audit.lock().unwrap().clone();
    assert_eq!(
        audit,
        [
            AuditEntry { client: ClientKind::Cli, name: "mint".into(), command: "track.rate".into(), outcome: "ok".into() },
            AuditEntry { client: ClientKind::Cli, name: "mint".into(), command: "deck.flip".into(), outcome: "unknown_command".into() },
        ]
    );
}

#[test]
fn hello_sets_permissions() {
    let app = app_with(Fake::new().with_workspace(Workspace::Booth), |_| {});
    let mcp = attach(app.dir.path(), &mcp_hello()).unwrap();
    assert_eq!(mcp.workspace(), Workspace::Booth);
    let r = mcp.request(Request::new("track.rate", json!({"uids": [T1], "rating": 4}))).unwrap();
    assert_eq!(r.code(), Some(ErrorCode::RefusedReadOnly), "mcp is read-only by default");
    let remote = attach(app.dir.path(), &cli()).unwrap();
    assert_eq!(remote.request(Request::new("deck.play", json!({"deck": 1}))).unwrap().code(), Some(ErrorCode::RefusedLive));
    assert!(remote.request(Request::new("track.rate", json!({"uids": [T1], "rating": 4}))).unwrap().ok);
    let relative = remote.request(Request::new("export.track", json!({"track": T1, "path": "mix.wav"}))).unwrap();
    assert_eq!(relative.code(), Some(ErrorCode::RefusedLive), "heavy work is refused in Booth");
    let live = attach(app.dir.path(), &Hello { allow_live: true, ..cli() }).unwrap();
    assert!(live.request(Request::new("deck.play", json!({"deck": 1}))).unwrap().ok);
    let relative = live.request(Request::new("export.track", json!({"track": T1, "path": "mix.wav"}))).unwrap();
    assert_eq!(relative.code(), Some(ErrorCode::RefusedPath), "relative paths are refused over the channel");
    let grants = tempfile::tempdir().unwrap();
    let granted = attach(app.dir.path(), &Hello { grants: Some(vec![grants.path().to_path_buf()]), allow_live: true, ..cli() }).unwrap();
    let outside = granted.request(Request::new("export.record", json!({"on": true, "path": "/tmp/elsewhere.wav"}))).unwrap();
    assert_eq!(outside.code(), Some(ErrorCode::RefusedPath));
    let inside = grants.path().join("mix.wav");
    assert!(granted.request(Request::new("export.record", json!({"on": true, "path": inside.to_str().unwrap()}))).unwrap().ok);
}

/// Waits until `check` holds, for at most 5 s.
fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn clients_list_authenticated_connections_in_order_and_report_each_change() {
    let seen: Arc<Mutex<Vec<Vec<(String, bool)>>>> = Arc::default();
    let sink = seen.clone();
    let mut app = app_with(Fake::new(), |options| {
        options.clients = Arc::new(move |clients: &[ConnectedClient]| sink.lock().unwrap().push(clients.iter().map(|c| (c.name.clone(), c.allow_live)).collect()));
    });
    let handle = app.handle.take().unwrap();
    assert!(handle.clients().is_empty());
    let (mut refused, mut reader, _) = raw(app.dir.path());
    refused.write_all(hello(&"A".repeat(43), 1).as_bytes()).unwrap();
    assert_eq!(read_message(&mut reader)["reason"], "auth_failed");

    let before = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let cli_conn = attach(app.dir.path(), &cli()).unwrap();
    eventually("the cli joins", || handle.clients().len() == 1);
    let mcp = attach(app.dir.path(), &Hello { allow_write: Some(true), allow_live: true, grants: Some(vec!["/secret/grant".into()]), ..mcp_hello() }).unwrap();
    eventually("the mcp client joins", || handle.clients().len() == 2);
    let clients = handle.clients();
    assert_eq!(
        clients.iter().map(|c| (c.kind, c.name.as_str(), c.allow_write, c.allow_live)).collect::<Vec<_>>(),
        [(ClientKind::Cli, "mint", true, false), (ClientKind::Mcp, "mint mcp", true, true)]
    );
    let json = serde_json::to_value(&clients[1]).unwrap();
    assert_eq!(json.as_object().unwrap().keys().cloned().collect::<Vec<_>>(), ["allow_live", "allow_write", "connected_at", "kind", "name"]);
    assert_eq!(json["kind"], "mcp");
    assert!(!json.to_string().contains("/secret/grant"), "grants are never listed");
    let at = clients[0].connected_at.as_str();
    assert!(at.ends_with('Z') && at.len() == "2026-01-01T00:00:00.000Z".len() && at >= before.as_str(), "{at}");

    drop(cli_conn);
    eventually("the cli leaves", || handle.clients().len() == 1);
    assert_eq!(handle.clients()[0].name, "mint mcp");
    drop(handle);
    drop(mcp);
    let mint = || ("mint".to_owned(), false);
    let mcp_live = || ("mint mcp".to_owned(), true);
    assert_eq!(*seen.lock().unwrap(), [vec![mint()], vec![mint(), mcp_live()], vec![mcp_live()], vec![]]);
}

#[test]
fn handshake_refusals() {
    let app = app();
    let (mut stream, mut reader, token) = raw(app.dir.path());
    stream.write_all(hello(&"A".repeat(43), 1).as_bytes()).unwrap();
    assert_eq!(read_message(&mut reader), json!({"type": "closing", "reason": "auth_failed"}));

    let (mut stream, mut reader, _) = raw(app.dir.path());
    stream.write_all(hello(&token, 2).as_bytes()).unwrap();
    assert_eq!(read_message(&mut reader), json!({"type": "closing", "reason": "version_mismatch"}));

    let (mut stream, mut reader, _) = raw(app.dir.path());
    stream.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    assert_eq!(read_message(&mut reader), json!({"type": "closing", "reason": "bad_message"}));

    let (mut stream, mut reader, token) = raw(app.dir.path());
    stream.write_all(hello(&token, 1).as_bytes()).unwrap();
    let welcome = read_message(&mut reader);
    assert!(compile(contract_schema("control-channel.schema.json")).unwrap().is_valid(&welcome));
    assert_eq!(welcome["type"], json!("welcome"));
    let request = json!({"type": "request", "request": {"command": "app.version"}});
    stream.write_all(format!("{request}\n").as_bytes()).unwrap();
    assert_eq!(read_message(&mut reader), json!({"type": "closing", "reason": "bad_message"}), "channel requests need an id");

    // A wrong token in a copied port file is refused, not mistaken for a missing app.
    let other = tempfile::tempdir().unwrap();
    let mut forged = read_port_file(&port_file_path(app.dir.path())).unwrap().unwrap();
    forged.token = "B".repeat(43);
    write_port_file(&port_file_path(other.path()), &forged).unwrap();
    assert!(matches!(attach(other.path(), &cli()), Err(AttachError::Refused(CloseReason::AuthFailed))));
}

#[test]
fn limits_close_the_connection() {
    let app = app_with(Fake::new(), |o| o.idle_timeout = Duration::from_millis(300));
    let (mut stream, mut reader, token) = raw(app.dir.path());
    stream.write_all(hello(&token, 1).as_bytes()).unwrap();
    read_message(&mut reader);
    let started = Instant::now();
    assert_eq!(read_message(&mut reader), json!({"type": "closing", "reason": "timeout"}));
    assert!(started.elapsed() >= Duration::from_millis(250));

    let app = self::app();
    let (mut stream, mut reader, token) = raw(app.dir.path());
    stream.write_all(hello(&token, 1).as_bytes()).unwrap();
    read_message(&mut reader);
    let huge = vec![b' '; (1 << 20) + 16];
    let _ = stream.write_all(&huge);
    assert_eq!(read_message(&mut reader), json!({"type": "closing", "reason": "message_too_large"}));

    drop((stream, reader));
    // Connections closed above leave their slot as soon as their thread notices.
    let clients: Vec<_> = (0..8).map(|_| attach_eventually(app.dir.path())).collect();
    assert!(matches!(attach(app.dir.path(), &cli()), Err(AttachError::Refused(CloseReason::TooManyClients))));
    drop(clients);
    attach_eventually(app.dir.path());
}

fn attach_eventually(dir: &Path) -> mint_studio_control::channel::Attached {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match attach(dir, &cli()) {
            Ok(attached) => return attached,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Err(e) => panic!("no free slot: {e:?}"),
        }
    }
}

#[test]
fn a_second_app_does_not_start_a_channel_but_a_stale_file_is_replaced() {
    let app = app();
    let exec = app.exec.clone();
    let audit = Arc::new(|_: &AuditEntry| {});
    assert!(matches!(serve_channel(exec.clone(), app.dir.path(), ServeOptions::new(app.dir.path(), audit.clone())), Err(ChannelError::AlreadyRunning)));
    let stale = tempfile::tempdir().unwrap();
    let mut port_file = read_port_file(&port_file_path(app.dir.path())).unwrap().unwrap();
    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    port_file.port = unused.local_addr().unwrap().port();
    drop(unused);
    write_port_file(&port_file_path(stale.path()), &port_file).unwrap();
    assert!(matches!(attach(stale.path(), &cli()), Err(AttachError::NoApp)));
    let fresh = serve_channel(exec, stale.path(), ServeOptions::new(stale.path(), audit)).unwrap();
    assert_ne!(read_port_file(&port_file_path(stale.path())).unwrap().unwrap().token, port_file.token);
    drop(fresh);
}

#[test]
fn events_and_jobs_do_not_block_the_connection() {
    let app = app();
    let attached = Arc::new(attach(app.dir.path(), &cli()).unwrap());
    attached.subscribe(&[EventKind::Jobs, EventKind::Decks]).unwrap();
    // Let the subscription land before events flow.
    assert!(attached.request(Request::new("app.version", json!({}))).unwrap().ok);

    let waiting = {
        let attached = attached.clone();
        thread::spawn(move || attached.request(Request::new("analysis.run", json!({"all": true, "force": true}))).unwrap())
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let job = loop {
        let jobs = attached.request(Request::new("app.jobs", json!({}))).unwrap().result.unwrap();
        if let Some(job) = jobs["jobs"].as_array().unwrap().iter().find(|j| j["state"] == json!("running")) {
            break job["job"].as_str().unwrap().to_owned();
        }
        assert!(Instant::now() < deadline, "the job request blocked the connection");
        thread::sleep(Duration::from_millis(5));
    };
    assert!(attached.request(Request::new("app.job.cancel", json!({"job": job}))).unwrap().ok);
    let cancelled = waiting.join().unwrap();
    assert_eq!(cancelled.code(), Some(ErrorCode::Cancelled));

    let done = loop {
        let event = attached.next_event(Duration::from_secs(5)).expect("a job.done event");
        if event.event == "job.done" {
            break event;
        }
    };
    assert_eq!(done.payload["state"], json!("cancelled"));

    let published: Vec<bool> = (0..20).map(|frame| app.exec.publish(ChannelEvent::new("deck.state", json!({"deck": 1, "frame": frame})))).collect();
    assert!(published[0] && published[1..].iter().all(|sent| !sent), "publish says which deck.state the throttle dropped: {published:?}");
    assert!(app.exec.publish(ChannelEvent::new("library.changed", json!({"revision": 8}))));
    let first = attached.next_event(Duration::from_secs(5)).unwrap();
    assert_eq!((first.event.as_str(), &first.payload), ("deck.state", &json!({"deck": 1, "frame": 0})));
    assert!(attached.next_event(Duration::from_millis(200)).is_none(), "deck.state is throttled and library is not subscribed");
}

#[test]
fn mcp_attaches_through_the_channel() {
    let app = app();
    let attached = attach(app.dir.path(), &mcp_hello()).unwrap();
    let server = McpServer::new(attached, McpOptions { version: "0.1.0-test".into(), allow_write: false, has_grants: false });
    let input = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "inspect", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "execute", "arguments": {"command": "deck.play", "params": {"deck": 1}}}}),
    ]
    .iter()
    .map(|m| format!("{m}\n"))
    .collect::<String>();
    let mut out = Vec::new();
    server.serve(std::io::Cursor::new(input), &mut out).unwrap();
    let replies: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies[0]["result"]["structuredContent"]["ran"], json!("attached"));
    assert_eq!(replies[0]["result"]["structuredContent"]["decks"][0]["deck"], json!(1));
    assert_eq!(replies[1]["result"]["structuredContent"]["error"]["code"], json!("refused_read_only"));
    assert!(app.fake.state.lock().unwrap().engine_log.is_empty());
}

#[test]
fn a_hello_trickled_byte_by_byte_still_meets_the_deadline() {
    let app = app_with(Fake::new(), |o| o.handshake_timeout = Duration::from_millis(400));
    let (mut stream, mut reader, _) = raw(app.dir.path());
    let started = Instant::now();
    let trickle = thread::spawn(move || {
        // One byte every 50 ms never trips a per-read timeout of 400 ms.
        while stream.write_all(b" ").is_ok() && started.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(50));
        }
    });
    assert_eq!(read_message(&mut reader), json!({"type": "closing", "reason": "timeout"}));
    assert!(started.elapsed() < Duration::from_millis(1500), "closed after {:?}", started.elapsed());
    trickle.join().unwrap();
}

#[test]
fn connections_without_a_hello_do_not_take_client_slots() {
    let app = app();
    let waiting: Vec<_> = (0..12).map(|_| raw(app.dir.path())).collect();
    let clients: Vec<_> = (0..8).map(|_| attach(app.dir.path(), &cli()).expect("a slot for a client with the token")).collect();
    assert!(matches!(attach(app.dir.path(), &cli()), Err(AttachError::Refused(CloseReason::TooManyClients))));
    drop((waiting, clients));
}

/// A pid that has exited: a child that ran and was waited for.
fn dead_pid() -> u32 {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

/// A listener on a free port that answers every connection's first line with `closing {auth_failed}` and counts the
/// lines it was sent.
fn imposter() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let heard: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = heard.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_ok() {
                log.lock().unwrap().push(line);
                let _ = (&stream).write_all(b"{\"type\":\"closing\",\"reason\":\"auth_failed\"}\n");
            }
        }
    });
    (port, heard)
}

#[test]
fn a_port_file_of_a_gone_app_is_stale_whoever_holds_its_port() {
    let (port, heard) = imposter();
    let dir = tempfile::tempdir().unwrap();
    let app = app();
    let mut port_file = read_port_file(&port_file_path(app.dir.path())).unwrap().unwrap();
    port_file.port = port;
    port_file.pid = dead_pid();
    write_port_file(&port_file_path(dir.path()), &port_file).unwrap();
    assert!(matches!(attach(dir.path(), &cli()), Err(AttachError::NoApp)));
    assert!(heard.lock().unwrap().is_empty(), "the hello and its token went to a port the gone app no longer holds");
    let audit = Arc::new(|_: &AuditEntry| {});
    let fresh = serve_channel(app.exec.clone(), dir.path(), ServeOptions::new(dir.path(), audit.clone())).expect("a stale port file does not block the channel");
    drop(fresh);

    // A live pid whose port refuses its own token is not that app either.
    port_file.pid = std::process::id();
    write_port_file(&port_file_path(dir.path()), &port_file).unwrap();
    let fresh = serve_channel(app.exec.clone(), dir.path(), ServeOptions::new(dir.path(), audit)).expect("a refusal is not the app that wrote the token");
    drop(fresh);
}

/// An app that welcomes one client, reads one request and exits without answering it, as a quitting app may.
fn app_that_exits_on_request() -> (tempfile::TempDir, thread::JoinHandle<Value>) {
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut port_file = read_port_file(&port_file_path(app().dir.path())).unwrap().unwrap();
    port_file.port = listener.local_addr().unwrap().port();
    write_port_file(&port_file_path(dir.path()), &port_file).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        read_message(&mut reader);
        let welcome = json!({"type": "welcome", "app_version": "0.1.0-test", "channel": {"major": 1, "minor": 0}, "workspace": "studio", "registry_revision": 1});
        stream.write_all(format!("{welcome}\n").as_bytes()).unwrap();
        let request = read_message(&mut reader);
        stream.shutdown(std::net::Shutdown::Both).unwrap();
        request
    });
    (dir, server)
}

#[test]
fn app_quit_answered_by_the_channel_closing_is_success() {
    let (dir, server) = app_that_exits_on_request();
    let app = attach(dir.path(), &cli()).unwrap();
    let response = app.request(Request { id: Some(RequestId::Number(7)), ..Request::new("app.quit", json!({})) }).unwrap();
    assert!(response.ok, "{response:?}");
    assert_eq!((response.command.as_deref(), response.ran, response.id), (Some("app.quit"), Some(Ran::Attached), Some(RequestId::Number(7))));
    assert_eq!(server.join().unwrap()["request"]["command"], "app.quit");

    let (dir, server) = app_that_exits_on_request();
    let app = attach(dir.path(), &cli()).unwrap();
    assert!(matches!(app.request(Request::new("app.version", json!({}))), Err(ChannelError::Closed(_))));
    server.join().unwrap();
}
