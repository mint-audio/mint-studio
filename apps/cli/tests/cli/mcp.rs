//! `mint mcp` over stdio, headless: initialize, the tool list, a read tool, a write refused without --allow-write and
//! the folders it may read.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde_json::{json, Value};

use crate::support::{command, kicks, mint_json, text};

struct Session {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Session {
    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
    }

    /// A request and its reply (the server answers in order, one line each; notifications get none).
    fn call(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        assert_eq!(reply["id"], json!(id), "{reply}");
        reply["result"].clone()
    }
}

#[test]
fn an_mcp_session_reads_and_is_refused_writes_without_allow_write() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let file = kicks(&dir.path().join("delta.wav"), 122.0, 12.0, 440.0);
    mint_json(&data, &["analyze", text(&file)]).result();

    let mut child = command(&data).arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let mut session = Session { stdin: child.stdin.take().unwrap(), stdout: BufReader::new(child.stdout.take().unwrap()) };

    let init = session.call(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
    assert_eq!(init["serverInfo"]["name"], json!("mint-studio"));
    session.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let tools = session.call(2, "tools/list", json!({}));
    let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"search_tracks") && names.contains(&"execute"), "{names:?}");
    assert!(!names.contains(&"build_crate"), "write tools need --allow-write: {names:?}");

    let found = session.call(3, "tools/call", json!({"name": "search_tracks", "arguments": {"query": {"text": "delta", "limit": 5}}}));
    assert_eq!(found.get("isError"), None, "{found}");
    assert_eq!(found["structuredContent"]["tracks"][0]["title"], json!("delta"), "{found}");

    let refused = session.call(4, "tools/call", json!({"name": "execute", "arguments": {"command": "crate.create", "params": {"name": "Nope", "kind": "crate"}}}));
    assert_eq!(refused["isError"], json!(true), "{refused}");
    assert_eq!(refused["structuredContent"]["error"]["code"], json!("refused_read_only"), "{refused}");

    drop(session);
    assert!(child.wait().unwrap().success());
    assert_eq!(mint_json(&data, &["crate", "list"]).result()["nodes"], json!([]));
}

/// `mint mcp` on `data` with stderr captured, initialized.
fn start(data: &Path) -> (Child, Session) {
    let mut child = command(data).arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut session = Session { stdin: child.stdin.take().unwrap(), stdout: BufReader::new(child.stdout.take().unwrap()) };
    session.call(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
    session.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    (child, session)
}

/// The error code of `track.lookup` on `path` (a read path param), or `None` when the path was allowed.
fn lookup_refusal(session: &mut Session, id: u64, path: &Path) -> Option<String> {
    let reply = session.call(id, "tools/call", json!({"name": "execute", "arguments": {"command": "track.lookup", "params": {"path": text(path)}}}));
    let code = reply["structuredContent"]["error"]["code"].as_str().map(str::to_owned);
    code.filter(|code| code == "refused_path")
}

/// Ends the session and returns what it wrote to stderr.
fn stop(mut child: Child, session: Session) -> String {
    drop(session);
    let mut stderr = String::new();
    child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    assert!(child.wait().unwrap().success());
    stderr
}

#[test]
fn headless_mcp_reads_inside_the_local_files_folders_only() {
    let dir = tempfile::tempdir().unwrap();
    let (data, granted, other) = (dir.path().join("data"), dir.path().join("music"), dir.path().join("private"));
    for folder in [&data, &granted, &other] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let inside = kicks(&granted.join("delta.wav"), 122.0, 4.0, 440.0);
    let outside = kicks(&other.join("secret.wav"), 122.0, 4.0, 440.0);
    let state = json!({"version": 1, "plugins": {"org.mint.source.local-files": {"enabled": true, "folders": [text(&granted)]}}});
    std::fs::write(data.join(mint_studio_plugin_host::state::STATE_FILE_NAME), state.to_string()).unwrap();

    let (child, mut session) = start(&data);
    assert_eq!(lookup_refusal(&mut session, 2, &inside), None, "a Local files folder is readable");
    assert_eq!(lookup_refusal(&mut session, 3, &outside).as_deref(), Some("refused_path"));
    #[cfg(unix)]
    {
        let link = granted.join("escape.wav");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert_eq!(lookup_refusal(&mut session, 4, &link).as_deref(), Some("refused_path"), "a link does not leave the folder");
    }
    assert_eq!(stop(child, session), "");

    std::fs::write(data.join(mint_studio_plugin_host::state::STATE_FILE_NAME), "{not json").unwrap();
    let (child, mut session) = start(&data);
    assert_eq!(lookup_refusal(&mut session, 2, &inside).as_deref(), Some("refused_path"), "no folders when the state cannot be read");
    assert_eq!(lookup_refusal(&mut session, 3, &data.join("library")), None, "the data dir stays readable");
    let stderr = stop(child, session);
    assert!(stderr.contains("the Local files folders are not readable"), "{stderr}");
    assert_eq!(std::fs::read_to_string(data.join(mint_studio_plugin_host::state::STATE_FILE_NAME)).unwrap(), "{not json", "the file is left as it is");
}
