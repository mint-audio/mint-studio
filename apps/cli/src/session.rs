//! Where commands run (docs/control.md, Attach or headless): in the app over the control channel when one answers,
//! else in this process; how responses are printed; and Ctrl-C on a waiting job.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use mint_studio_control::channel::{attach, AttachError, Attached, Hello};
use mint_studio_control::headless::HeadlessBackend;
use mint_studio_control::mcp::{Local, McpOptions, McpServer};
use mint_studio_control::{Client, ClientKind, ErrorBody, ErrorCode, EventKind, Executor, Mode, Refusal, Registry, Request, Response, Workspace};
use mint_studio_plugin_host::state::granted_roots;
use serde_json::{json, Value};

use crate::human;

/// Set by Ctrl-C; a waiting job command cancels its job when it sees it.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static HANDLER: OnceLock<()> = OnceLock::new();

/// How a waiting command looks at Ctrl-C and progress.
const TICK: Duration = Duration::from_millis(100);

/// The data dir: `--data-dir`, else `MINT_STUDIO_DATA_DIR`, else the app's (docs/library.md, Storage).
pub fn data_dir(flag: Option<&Path>) -> PathBuf {
    if let Some(dir) = flag {
        return dir.to_path_buf();
    }
    if let Some(dir) = std::env::var_os("MINT_STUDIO_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default()
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Application Support")
    } else {
        std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".local").join("share"))
    };
    base.join("app.mint.studio")
}

enum Target {
    Attached(Attached),
    Local { exec: Arc<Executor>, client: Client },
    /// Nothing can run: the app refused this client, or the library would not open.
    Unavailable(ErrorBody),
}

pub struct Session {
    target: Target,
    json: bool,
    pub detach: bool,
    exit: u8,
}

fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

fn headless(data_dir: &Path, workspace: Option<Workspace>, refusal: Refusal, long_lived: bool) -> Result<Arc<Executor>, ErrorBody> {
    let backend = Arc::new(HeadlessBackend::open(data_dir, workspace).map_err(|e| e.to_error())?);
    Ok(Arc::new(Executor::new(backend, Mode::Headless { refusal, long_lived }, version())))
}

/// The workspace of an app that runs, read from its `welcome` (`--headless` still honours Booth rules). An app that
/// answers but refuses the hello (`too_many_clients`, `auth_failed`…) may be performing: it counts as Booth.
fn running_workspace(data_dir: &Path, kind: ClientKind) -> Option<Workspace> {
    let hello = Hello { kind, name: "mint".into(), allow_write: Some(false), allow_live: false, grants: None };
    match attach(data_dir, &hello) {
        Ok(app) => Some(app.workspace()),
        Err(AttachError::NoApp) => None,
        Err(AttachError::Refused(_)) => Some(Workspace::Booth),
    }
}

impl Session {
    pub fn open(data_dir: PathBuf, json: bool, no_attach: bool, allow_live: bool, detach: bool) -> Session {
        HANDLER.get_or_init(|| {
            let _ = ctrlc::set_handler(|| INTERRUPTED.store(true, Ordering::SeqCst));
        });
        let local = |workspace, refusal| match headless(&data_dir, workspace, refusal, false) {
            Ok(exec) => Target::Local { exec, client: Client::cli(allow_live) },
            Err(error) => Target::Unavailable(error),
        };
        let target = if no_attach {
            local(running_workspace(&data_dir, ClientKind::Cli), Refusal::NotHeadless)
        } else {
            match attach(&data_dir, &Hello { kind: ClientKind::Cli, name: "mint".into(), allow_write: None, allow_live, grants: None }) {
                Ok(app) => Target::Attached(app),
                Err(AttachError::NoApp) => local(None, Refusal::NoApp),
                Err(refused) => Target::Unavailable(refused.to_error()),
            }
        };
        Session { target, json, detach, exit: 0 }
    }

    pub fn exit_code(&self) -> u8 {
        self.exit
    }

    /// Runs one request and answers its response, cancelling a waiting job on Ctrl-C.
    pub fn send(&self, request: Request) -> Response {
        let job = Registry::shipped().get(&request.command).is_some_and(|spec| spec.job) && !request.detach && !request.dry_run;
        match &self.target {
            Target::Unavailable(error) => Response::error(Some(&request.command), error.clone()),
            Target::Local { exec, client } if job => {
                let progress = exec.subscribe(&[EventKind::Jobs]);
                std::thread::scope(|scope| {
                    let (tx, rx) = mpsc::channel();
                    let command = request.command.clone();
                    scope.spawn(move || {
                        let _ = tx.send(exec.run(request, client));
                    });
                    loop {
                        if let Ok(response) = rx.recv_timeout(TICK) {
                            return response;
                        }
                        while let Some(event) = progress.try_recv() {
                            self.progress(&event.payload);
                        }
                        if INTERRUPTED.swap(false, Ordering::SeqCst) {
                            for running in exec.jobs().into_iter().filter(|j| j.command == command && !j.state.is_terminal()) {
                                exec.run(Request::new("app.job.cancel", json!({"job": running.job})), client);
                            }
                        }
                    }
                })
            }
            Target::Local { exec, client } => exec.run(request, client),
            Target::Attached(app) => {
                let command = request.command.clone();
                if job {
                    let _ = app.subscribe(&[EventKind::Jobs]);
                }
                std::thread::scope(|scope| {
                    let (tx, rx) = mpsc::channel();
                    scope.spawn(move || {
                        let response = app.request(request.clone());
                        let _ = tx.send(response.unwrap_or_else(|e| Response::error(Some(&request.command), ErrorBody::new(ErrorCode::NoApp, e.to_string())).with_id(request.id)));
                    });
                    let mut ours: Vec<String> = Vec::new();
                    loop {
                        if let Ok(response) = rx.recv_timeout(TICK) {
                            return response;
                        }
                        while let Some(event) = app.next_event(Duration::ZERO) {
                            if event.payload["command"] == json!(command) {
                                if let Some(id) = event.payload["job"].as_str().filter(|id| !ours.iter().any(|o| o == id)) {
                                    ours.push(id.to_owned());
                                }
                                self.progress(&event.payload);
                            }
                        }
                        if INTERRUPTED.swap(false, Ordering::SeqCst) {
                            for id in &ours {
                                let _ = app.request(Request::new("app.job.cancel", json!({"job": id})));
                            }
                        }
                    }
                })
            }
        }
    }

    fn progress(&self, payload: &Value) {
        if self.json {
            return;
        }
        if let (Some(command), Some(done)) = (payload["command"].as_str(), payload["done"].as_u64()) {
            match payload["total"].as_u64() {
                Some(total) => eprintln!("{command}: {done}/{total}"),
                None => eprintln!("{command}: {done}"),
            }
        }
    }

    /// Prints a response (one JSON line, or the human form) and records the exit code of an error.
    pub fn emit(&mut self, response: &Response) {
        if self.json {
            println!("{}", serde_json::to_string(&response.to_value()).expect("a response serializes"));
        } else if let Some(error) = &response.error {
            eprintln!("{}", human::error(error));
        } else if let Some(result) = &response.result {
            let text = human::result(response.command.as_deref().unwrap_or_default(), result, response.job.as_deref());
            if !text.is_empty() {
                println!("{text}");
            }
        }
        if let Some(code) = response.code() {
            self.fail(code.exit_code() as u8);
        }
    }

    /// Records a failure the subcommand found without a response of its own (exit code `code` at least).
    pub fn fail(&mut self, code: u8) {
        self.exit = self.exit.max(code);
    }

    /// A message for the person at the terminal, on stderr; `--json` keeps stderr silent.
    pub fn note(&self, text: &str) {
        if !self.json {
            eprintln!("{text}");
        }
    }

    /// Runs and prints one registry command; its result, or `None` after printing its error.
    pub fn call(&mut self, command: &str, params: Value) -> Option<Value> {
        let request = Request { detach: self.detach && Registry::shipped().get(command).is_some_and(|s| s.job), ..Request::new(command, params) };
        let response = self.send(request);
        self.emit(&response);
        response.ok.then(|| response.result.unwrap_or(Value::Null))
    }

    /// Runs a read the subcommand `command` needs for itself (resolving names); only its failure is printed, as
    /// `command`'s.
    pub fn read(&mut self, command: &str, read: &str, params: Value) -> Option<Value> {
        let response = self.send(Request::new(read, params));
        match response.error {
            None => response.result,
            Some(error) => {
                self.refuse(command, error);
                None
            }
        }
    }

    /// Prints an error the CLI found itself (an argument that does not resolve, a malformed script line…).
    pub fn refuse(&mut self, command: &str, error: ErrorBody) {
        let response = Response::error(Some(command), error);
        self.emit(&response);
    }

    /// `mint mcp`: serves MCP on stdio until stdin ends.
    pub fn serve_mcp(data_dir: PathBuf, no_attach: bool, allow_write: bool, allow_live: bool, grants: Vec<PathBuf>) -> u8 {
        let grants: Vec<PathBuf> = grants.into_iter().map(|g| std::path::absolute(&g).unwrap_or(g)).collect();
        let options = McpOptions { version: version(), allow_write, has_grants: !grants.is_empty() };
        let (stdin, stdout) = (std::io::stdin().lock(), std::io::stdout().lock());
        if !no_attach {
            let hello = Hello { kind: ClientKind::Mcp, name: "mint mcp".into(), allow_write: Some(allow_write), allow_live, grants: Some(grants.clone()) };
            match attach(&data_dir, &hello) {
                Ok(app) => return finish(McpServer::new(app, options).serve(stdin, stdout)),
                Err(AttachError::NoApp) => {}
                Err(refused) => {
                    eprintln!("mint mcp: {}", refused.to_error().message);
                    return 1;
                }
            }
        }
        let workspace = if no_attach { running_workspace(&data_dir, ClientKind::Mcp) } else { None };
        let refusal = if no_attach { Refusal::NotHeadless } else { Refusal::NoApp };
        match headless(&data_dir, workspace, refusal, true) {
            Ok(exec) => {
                let client = Client::mcp(allow_write, allow_live, read_roots(&data_dir), grants);
                finish(McpServer::new(Local { exec, client }, options).serve(stdin, stdout))
            }
            Err(error) => {
                eprintln!("mint mcp: {}", error.message);
                1
            }
        }
    }
}

/// The Local files source (plugins/local-files/manifest.json).
const LOCAL_FILES: &str = "org.mint.source.local-files";

/// What headless MCP may read besides its grants: the data dir and the folders granted to the Local files source,
/// from the plugin state file. When that file cannot be read, says so on stderr and goes on without those folders.
fn read_roots(data_dir: &Path) -> Vec<PathBuf> {
    let mut roots = vec![data_dir.to_path_buf()];
    match granted_roots(data_dir, LOCAL_FILES) {
        Ok(folders) => roots.extend(folders),
        Err(e) => eprintln!("mint mcp: the Local files folders are not readable: {e}"),
    }
    roots
}

fn finish(served: std::io::Result<()>) -> u8 {
    match served {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("mint mcp: {e}");
            1
        }
    }
}
