//! `mint mcp` over stdio, headless: initialize, the tool list, a read tool and a write refused without --allow-write.

use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Stdio};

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
