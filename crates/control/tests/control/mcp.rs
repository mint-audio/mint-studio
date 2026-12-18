use std::io::Cursor;
use std::sync::Arc;

use mint_studio_control::mcp::{Local, McpOptions, McpServer, PROTOCOL_VERSIONS};
use mint_studio_control::{Client, Executor, Mode, Refusal};
use serde_json::{json, Value};

use crate::support::{Fake, T1};

fn server(allow_write: bool, grants: Vec<std::path::PathBuf>) -> (Arc<Fake>, McpServer<Local>) {
    let fake = Arc::new(Fake::new());
    let exec = Arc::new(Executor::new(fake.clone(), Mode::Headless { refusal: Refusal::NoApp, long_lived: true }, "0.1.0-test"));
    let has_grants = !grants.is_empty();
    let client = Client::mcp(allow_write, false, vec![], grants);
    let server = McpServer::new(Local { exec, client }, McpOptions { version: "0.1.0-test".into(), allow_write, has_grants });
    (fake, server)
}

/// Runs a whole stdio session: the messages in, every line out.
fn session(server: &McpServer<Local>, messages: &[Value]) -> Vec<Value> {
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let mut output = Vec::new();
    server.serve(Cursor::new(input), &mut output).unwrap();
    String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).expect("stdout carries only JSON-RPC")).collect()
}

fn call(id: u64, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

fn tool_names(reply: &Value) -> Vec<String> {
    reply["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn handshake_and_listing() {
    let (_, server) = server(false, vec![]);
    let replies = session(
        &server,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "resources/list"}),
        ],
    );
    assert_eq!(replies.len(), 4, "the notification gets no reply");
    assert_eq!(replies[0]["result"]["protocolVersion"], json!("2025-03-26"));
    assert_eq!(replies[0]["result"]["serverInfo"], json!({"name": "mint-studio", "version": "0.1.0-test"}));
    assert_eq!(tool_names(&replies[1]), ["commands", "inspect", "search_tracks", "suggest_next", "execute"]);
    assert_eq!(replies[2]["result"], json!({}));
    assert_eq!(replies[3]["error"]["code"], json!(-32601));
    let unknown = session(&server, &[json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}})]);
    assert_eq!(unknown[0]["result"]["protocolVersion"], json!(PROTOCOL_VERSIONS[0]));
    let garbage = session(&server, &[json!("not an object")]);
    assert_eq!(garbage[0]["error"]["code"], json!(-32600));
    let mut out = Vec::new();
    server.serve(Cursor::new("{not json\n"), &mut out).unwrap();
    let parse: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(parse["error"]["code"], json!(-32700));
}

#[test]
fn write_tools_need_allow_write_and_export_a_grant() {
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let (_, writer) = server(true, vec![]);
    let names = tool_names(&session(&writer, &[list.clone()])[0]);
    assert!(names.contains(&"build_crate".to_owned()) && names.contains(&"analyze".to_owned()) && !names.contains(&"export".to_owned()));
    let dir = tempfile::tempdir().unwrap();
    let (_, exporter) = server(true, vec![dir.path().to_path_buf()]);
    assert!(tool_names(&session(&exporter, &[list])[0]).contains(&"export".to_owned()));
    let (_, reader) = server(false, vec![]);
    let reply = &session(&reader, &[call(1, "analyze", json!({"all": true}))])[0];
    assert_eq!(reply["error"]["code"], json!(-32602));
}

#[test]
fn every_input_schema_compiles_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (_, server) = server(true, vec![dir.path().to_path_buf()]);
    let reply = &session(&server, &[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})])[0];
    for tool in reply["result"]["tools"].as_array().unwrap() {
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .build(&tool["inputSchema"])
            .unwrap_or_else(|e| panic!("{} inputSchema: {e}", tool["name"]));
    }
}

#[test]
fn read_only_execute_refuses_writes() {
    let (fake, server) = server(false, vec![]);
    let replies = session(
        &server,
        &[
            call(1, "execute", json!({"command": "track.rate", "params": {"uids": [T1], "rating": 5}})),
            call(2, "execute", json!({"command": "track.show", "params": {"uids": [T1]}})),
            call(3, "execute", json!({"command": "track.rate", "params": {"uids": [T1], "rating": 5}, "dry_run": true})),
            call(4, "execute", json!({"command": "track.show", "bogus": 1})),
        ],
    );
    assert_eq!(replies[0]["result"]["isError"], json!(true));
    assert_eq!(replies[0]["result"]["structuredContent"]["error"]["code"], json!("refused_read_only"));
    assert_eq!(fake.rating(T1), 0);
    let ok = &replies[1]["result"];
    assert!(ok.get("isError").is_none());
    assert_eq!(ok["structuredContent"]["ok"], json!(true));
    let text: Value = serde_json::from_str(ok["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, ok["structuredContent"]);
    assert_eq!(replies[2]["result"]["structuredContent"]["error"]["code"], json!("refused_read_only"));
    assert_eq!(replies[3]["result"]["structuredContent"]["error"]["code"], json!("invalid_params"));
}

#[test]
fn commands_lists_what_the_session_may_run() {
    let (_, reader) = server(false, vec![]);
    let reply = &session(&reader, &[call(1, "commands", json!({}))])[0];
    let commands = reply["result"]["structuredContent"]["commands"].as_array().unwrap();
    assert!(!commands.is_empty());
    assert!(commands.iter().all(|c| c["effect"] == json!("read") && c["headless"] == json!(true)));
    let (_, writer) = server(true, vec![]);
    let reply = &session(&writer, &[call(1, "commands", json!({"namespace": "crate"}))])[0];
    let commands = reply["result"]["structuredContent"]["commands"].as_array().unwrap();
    assert!(commands.iter().any(|c| c["id"] == json!("crate.create")));
}

#[test]
fn search_caps_and_summarizes_tracks() {
    let (fake, server) = server(false, vec![]);
    let replies = session(&server, &[call(1, "search_tracks", json!({"query": {"text": "fictional", "limit": 400}})), call(2, "search_tracks", json!({"query": {}}))]);
    let page = &replies[0]["result"]["structuredContent"];
    assert_eq!(page["total"], json!(3));
    assert_eq!(
        page["tracks"][0],
        json!({"uid": T1, "title": "Fictional tune 0", "artist": "Test Artist", "bpm": 120.0, "key": {"tonic": 0, "mode": "minor"}, "energy": 0.5})
    );
    assert_eq!(fake.state.lock().unwrap().last_search_limit, Some(100));
    assert!(replies[1]["result"].get("isError").is_none());
    assert_eq!(fake.state.lock().unwrap().last_search_limit, Some(100));
}

#[test]
fn write_tools_run_and_jobs_detach() {
    let dir = tempfile::tempdir().unwrap();
    let (_, server) = server(true, vec![dir.path().to_path_buf()]);
    let target = dir.path().join("set.wav");
    let replies = session(
        &server,
        &[
            call(1, "build_crate", json!({"name": "Chain", "chain": {"seed": T1, "length": 4}})),
            call(2, "analyze", json!({"all": true})),
            call(3, "export", json!({"kind": "track", "params": {"track": T1, "path": target.to_str().unwrap()}})),
            call(4, "export", json!({"kind": "track", "params": {"track": T1, "path": "/elsewhere/set.wav"}})),
            call(5, "export", json!({"kind": "tape", "params": {}})),
            call(6, "inspect", json!({"parts": ["jobs"]})),
            call(7, "suggest_next", json!({"track": T1})),
        ],
    );
    assert_eq!(replies[0]["result"]["structuredContent"]["tracks"], json!(2));
    let job = replies[1]["result"]["structuredContent"]["job"].as_str().unwrap();
    assert!(job.starts_with("analysis-"));
    assert!(replies[2]["result"]["structuredContent"]["job"].as_str().unwrap().starts_with("export-"));
    assert_eq!(replies[3]["result"]["structuredContent"]["error"]["code"], json!("refused_path"));
    assert_eq!(replies[4]["result"]["structuredContent"]["error"]["param"], json!("/kind"));
    let jobs = replies[5]["result"]["structuredContent"]["jobs"].as_array().unwrap();
    assert!(jobs.iter().any(|j| j["job"] == json!(job)));
    assert_eq!(replies[6]["result"]["structuredContent"]["suggestions"][0]["track"], json!(crate::support::T2));
}
