//! The MCP server (`mint mcp`): JSON-RPC 2.0 over newline-delimited stdio, tools as views over the registry.

use std::io::{self, BufRead, Write};
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::channel::Attached;
use crate::client::Client;
use crate::executor::Executor;
use crate::protocol::{ErrorBody, ErrorCode, Ran, Request, Response};
use crate::registry::{Effect, Registry};
use crate::schemas::bundle;

/// Protocol revisions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// `limit` cap of `search_tracks`.
const SEARCH_LIMIT: u64 = 100;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Where tool calls run: an in-process executor or a running app over the channel.
pub trait Target: Send + Sync {
    fn run(&self, request: Request) -> Response;
}

/// A headless executor with the MCP session's client (its permissions and grants).
pub struct Local {
    pub exec: Arc<Executor>,
    pub client: Client,
}

impl Target for Local {
    fn run(&self, request: Request) -> Response {
        self.exec.run(request, &self.client)
    }
}

impl Target for Attached {
    fn run(&self, request: Request) -> Response {
        let (id, command) = (request.id.clone(), request.command.clone());
        self.request(request).unwrap_or_else(|e| Response::error(Some(&command), ErrorBody::new(ErrorCode::NoApp, e.to_string())).with_id(id))
    }
}

/// Session settings from the command line.
#[derive(Clone, Debug)]
pub struct McpOptions {
    /// The CLI's version, reported as `serverInfo.version`.
    pub version: String,
    /// `--allow-write`: write tools are listed and `execute` may run writes.
    pub allow_write: bool,
    /// At least one `--grant` folder: `export` has somewhere to write.
    pub has_grants: bool,
}

struct Tool {
    name: &'static str,
    description: &'static str,
    input_schema: Value,
}

pub struct McpServer<T: Target> {
    target: T,
    options: McpOptions,
    registry: &'static Registry,
}

impl<T: Target> McpServer<T> {
    pub fn new(target: T, options: McpOptions) -> Self {
        McpServer { target, options, registry: Registry::shipped() }
    }

    /// Serves until `input` ends. Only protocol goes to `output`.
    pub fn serve(&self, input: impl BufRead, mut output: impl Write) -> io::Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(message) => self.handle(&message),
                Err(e) => Some(rpc_error(Value::Null, PARSE_ERROR, &format!("Parse error: {e}"))),
            };
            if let Some(reply) = reply {
                serde_json::to_writer(&mut output, &reply)?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
        Ok(())
    }

    /// Answers one JSON-RPC message; `None` for notifications.
    pub fn handle(&self, message: &Value) -> Option<Value> {
        if let Some(batch) = message.as_array() {
            let replies: Vec<Value> = batch.iter().filter_map(|m| self.handle(m)).collect();
            return (!replies.is_empty()).then_some(Value::Array(replies));
        }
        let Some(object) = message.as_object() else {
            return Some(rpc_error(Value::Null, INVALID_REQUEST, "A message is a JSON object."));
        };
        let id = object.get("id").cloned();
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            // A response to a request this server never sends, or garbage: only answer when it has an id.
            return id.map(|id| rpc_error(id, INVALID_REQUEST, "No method."));
        };
        let id = id?;
        if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(rpc_error(id, INVALID_REQUEST, "jsonrpc must be \"2.0\"."));
        }
        let params = object.get("params").cloned().unwrap_or_else(|| json!({}));
        let result = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools().into_iter().map(|t| json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.input_schema,
            })).collect::<Vec<_>>()})),
            "tools/call" => self.call(&params),
            other => Err((METHOD_NOT_FOUND, format!("Method not found: {other}"))),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => rpc_error(id, code, &message),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params["protocolVersion"].as_str().unwrap_or_default();
        let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(PROTOCOL_VERSIONS[0]);
        let mode = if self.options.allow_write { "Writes are allowed." } else { "Read-only: write commands are refused." };
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "mint-studio", "version": self.options.version},
            "instructions": format!("Mint Studio's library, analysis, stems and decks. Use `commands` to see what this session may run and `execute` to run any of them. {mode}"),
        })
    }

    fn params_of(&self, id: &str) -> Value {
        bundle(&self.registry.get(id).unwrap_or_else(|| panic!("the registry has {id}")).params.schema)
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools = vec![
            Tool { name: "commands", description: "List the registry commands this session may run.", input_schema: self.params_of("app.commands") },
            Tool {
                name: "inspect",
                description: "Library summary, workspace, decks, clock, mixer, pad grid and jobs (live parts are null without a running app).",
                input_schema: self.params_of("app.inspect"),
            },
            Tool {
                name: "search_tracks",
                description: "Search the library; tracks come back by uid with title, artist, bpm, key and energy (at most 100).",
                input_schema: self.params_of("library.search"),
            },
            Tool { name: "suggest_next", description: "Rank tracks to play next by key, tempo, energy and vocal fit.", input_schema: self.params_of("library.suggest") },
            Tool {
                name: "execute",
                description: "Run any registry command: {command, params, dry_run?}; answers a control-response.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["command"],
                    "properties": {
                        "command": {"type": "string", "description": "A command id from `commands`."},
                        "params": {"type": "object", "description": "The command's params; see `app.describe`."},
                        "dry_run": {"type": "boolean", "description": "Check without running; lists the calls it would make."}
                    }
                }),
            },
        ];
        if self.options.allow_write {
            tools.push(Tool { name: "build_crate", description: "Build a crate from tracks, a query or a suggestion chain.", input_schema: self.params_of("crate.build") });
            tools.push(Tool { name: "analyze", description: "Start analysis; returns {job} at once, poll `inspect` for progress.", input_schema: self.params_of("analysis.run") });
            if self.options.has_grants {
                tools.push(Tool {
                    name: "export",
                    description: "Prepare a folder for rekordbox (club export), export rekordbox XML, or render a track or set into a granted folder; returns {job} at once.",
                    input_schema: json!({
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["kind", "params"],
                        "properties": {
                            "kind": {"enum": ["club", "rekordbox", "track", "set"]},
                            "params": {"type": "object", "description": "Params of export.club, library.export_rekordbox, export.track or export.set."}
                        }
                    }),
                });
            }
        }
        tools
    }

    fn call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params["name"].as_str().ok_or((INVALID_PARAMS, "tools/call needs a name.".to_owned()))?;
        if !self.tools().iter().any(|t| t.name == name) {
            return Err((INVALID_PARAMS, format!("Unknown tool: {name}")));
        }
        let args = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(args @ Value::Object(_)) => args.clone(),
            Some(_) => return Err((INVALID_PARAMS, "arguments must be an object.".to_owned())),
        };
        Ok(match name {
            "commands" => {
                let response = self.target.run(Request::new("app.commands", args));
                self.tool_result(response, |result, ran| self.visible_commands(result, ran))
            }
            "inspect" => self.tool_result(self.target.run(Request::new("app.inspect", args)), |r, _| r),
            "search_tracks" => {
                let mut args = args;
                if let Some(query) = args.get_mut("query").and_then(Value::as_object_mut) {
                    let limit = query.get("limit").and_then(Value::as_u64).map_or(SEARCH_LIMIT, |l| l.min(SEARCH_LIMIT));
                    query.insert("limit".into(), json!(limit));
                }
                self.tool_result(self.target.run(Request::new("library.search", args)), |r, _| summarize_page(r))
            }
            "suggest_next" => self.tool_result(self.target.run(Request::new("library.suggest", args)), |r, _| r),
            "execute" => self.execute(&args),
            "build_crate" => self.tool_result(self.target.run(Request::new("crate.build", args)), |r, _| r),
            "analyze" => self.tool_result(self.target.run(Request { detach: true, ..Request::new("analysis.run", args) }), |r, _| r),
            "export" => {
                let command = match args["kind"].as_str() {
                    Some("club") => "export.club",
                    Some("rekordbox") => "library.export_rekordbox",
                    Some("track") => "export.track",
                    Some("set") => "export.set",
                    _ => return Ok(refusal("export: kind is one of club, rekordbox, track, set.", "/kind")),
                };
                let Some(export_params) = args.get("params").filter(|p| p.is_object()).cloned() else {
                    return Ok(refusal("export: params must be an object.", "/params"));
                };
                self.tool_result(self.target.run(Request { detach: true, ..Request::new(command, export_params) }), |r, _| r)
            }
            _ => unreachable!("listed tools are matched above"),
        })
    }

    fn execute(&self, args: &Value) -> Value {
        let allowed = ["command", "params", "dry_run"];
        if let Some(extra) = args.as_object().and_then(|a| a.keys().find(|k| !allowed.contains(&k.as_str()))) {
            return refusal(&format!("execute: unexpected argument {extra}."), "");
        }
        let Some(command) = args["command"].as_str() else { return refusal("execute: command is required.", "") };
        let params = match args.get("params") {
            None | Some(Value::Null) => None,
            Some(p @ Value::Object(_)) => Some(p.clone()),
            Some(_) => return refusal("execute: params must be an object.", ""),
        };
        let dry_run = match args.get("dry_run") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return refusal("execute: dry_run must be a boolean.", ""),
        };
        let response = self.target.run(Request { command: command.to_owned(), params, dry_run, ..Request::default() });
        let value = response.to_value();
        content(value, !response.ok)
    }

    /// A tool's answer: the result as `structuredContent` and text, or the error response with `isError`.
    fn tool_result(&self, response: Response, shape: impl FnOnce(Value, Ran) -> Value) -> Value {
        match (&response.result, response.ran) {
            (Some(result), Some(ran)) if response.ok => content(shape(result.clone(), ran), false),
            _ => content(response.to_value(), true),
        }
    }

    /// `app.commands` cut to what this session may run: reads only when read-only, headless ones when headless.
    fn visible_commands(&self, mut result: Value, ran: Ran) -> Value {
        if let Some(commands) = result.get_mut("commands").and_then(Value::as_array_mut) {
            commands.retain(|c| {
                let write = c["effect"] == json!(Effect::Write);
                (self.options.allow_write || !write) && (ran == Ran::Attached || c["headless"] == json!(true))
            });
        }
        result
    }
}

fn content(value: Value, is_error: bool) -> Value {
    let structured = if value.is_object() { value } else { json!({"result": value}) };
    let text = serde_json::to_string(&structured).expect("JSON serializes");
    let mut out = Map::new();
    out.insert("content".into(), json!([{"type": "text", "text": text}]));
    out.insert("structuredContent".into(), structured);
    if is_error {
        out.insert("isError".into(), json!(true));
    }
    Value::Object(out)
}

fn refusal(message: &str, pointer: &str) -> Value {
    let response = Response::error(None, ErrorBody::new(ErrorCode::InvalidParams, message).with_param(pointer));
    content(response.to_value(), true)
}

/// A `library-page` with each track cut to uid, title, artist, bpm, key and energy.
fn summarize_page(mut page: Value) -> Value {
    if let Some(tracks) = page.get_mut("tracks").and_then(Value::as_array_mut) {
        for track in tracks.iter_mut() {
            *track = json!({
                "uid": track["uid"],
                "title": track["meta"]["title"],
                "artist": track["meta"]["artist"],
                "bpm": track["meta"]["bpm"],
                "key": track["meta"]["key"],
                "energy": track["analysis"]["energy"],
            });
        }
    }
    page
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}
