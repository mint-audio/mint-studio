//! The executor every action runs through: validation, permissions, Booth rules, undo, scripts and jobs.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;

use serde_json::{json, Map, Value};

use crate::backend::{Backend, BackendError, Call};
use crate::client::{Client, ClientKind};
use crate::events::{Bus, ChannelEvent, EventKind, Subscription};
use crate::jobs::{JobInfo, JobState, Jobs};
use crate::protocol::{ErrorBody, ErrorCode, Ran, Request, Response, Workspace};
use crate::registry::{CommandSpec, Effect, Filter, Registry, Scope};
use crate::schemas::{contracts, first_error};
use crate::CHANNEL_VERSION;

/// Undo stack depth.
const UNDO_DEPTH: usize = 100;
/// Most lines in one script.
const SCRIPT_MAX: usize = 1000;

/// Why a headless executor refuses commands that need the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The client asked for `--headless`.
    NotHeadless,
    /// No app answered.
    NoApp,
}

/// Where the executor runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Inside the app: every command, undo recorded.
    Attached,
    /// In the CLI or MCP process with no app. `long_lived` (`mint mcp`) allows `detach`, because the process
    /// outlives the request and `app.jobs` can be polled.
    Headless { refusal: Refusal, long_lived: bool },
}

/// One applied undoable command and what reverts it.
struct Step {
    spec: &'static CommandSpec,
    params: Value,
    snapshot: Value,
    result: Value,
}

#[derive(Default)]
struct History {
    undo: Vec<Vec<Step>>,
    redo: Vec<Vec<Step>>,
}

impl History {
    fn push(&mut self, entry: Vec<Step>) {
        self.undo.push(entry);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
}

/// The command executor.
pub struct Executor {
    registry: &'static Registry,
    backend: Arc<dyn Backend>,
    mode: Mode,
    version: String,
    run_lock: Mutex<()>,
    history: Mutex<History>,
    jobs: Jobs,
    bus: Bus,
}

impl Executor {
    /// An executor over the shipped registry. `version` is the app's or the CLI's version.
    pub fn new(backend: Arc<dyn Backend>, mode: Mode, version: impl Into<String>) -> Self {
        Executor {
            registry: Registry::shipped(),
            backend,
            mode,
            version: version.into(),
            run_lock: Mutex::new(()),
            history: Mutex::new(History::default()),
            jobs: Jobs::default(),
            bus: Bus::default(),
        }
    }

    pub fn registry(&self) -> &'static Registry {
        self.registry
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn ran(&self) -> Ran {
        match self.mode {
            Mode::Attached => Ran::Attached,
            Mode::Headless { .. } => Ran::Headless,
        }
    }

    pub fn workspace(&self) -> Option<Workspace> {
        self.backend.workspace()
    }

    /// Events for the channel's subscribers; the app shell forwards engine, library and workspace events here.
    pub fn subscribe(&self, events: &[EventKind]) -> Subscription {
        self.bus.subscribe(events)
    }

    pub fn publish(&self, event: ChannelEvent) {
        self.bus.publish(event);
    }

    pub fn jobs(&self) -> Vec<JobInfo> {
        self.jobs.list()
    }

    /// Runs one request for `who`; the response echoes the request id.
    pub fn run(&self, request: Request, who: &Client) -> Response {
        let id = request.id.clone();
        self.run_request(&request, who).with_id(id)
    }

    fn run_request(&self, request: &Request, who: &Client) -> Response {
        let spec = match self.check(request, who) {
            Ok(spec) => spec,
            Err(error) => return Response::error(Some(&request.command), error),
        };
        let params = request.params.clone().unwrap_or_else(|| json!({}));
        if request.dry_run {
            let calls: Vec<Value> = spec.calls.iter().map(|c| json!({"call": c, "params": params})).collect();
            return Response::ok(&spec.id, json!({"dry_run": true, "calls": calls}), self.ran());
        }
        if spec.job {
            return self.run_job(spec, params, request.detach);
        }
        let _serial = lock(&self.run_lock);
        let outcome = match spec.id.as_str() {
            "app.undo" => self.undo().map(|r| (r, false)),
            "app.redo" => self.redo().map(|r| (r, false)),
            "app.script" => self.script(&params, who),
            _ => self.apply(spec, &params),
        };
        match outcome {
            Ok((result, undo)) => {
                let mut response = Response::ok(&spec.id, result, self.ran());
                response.undo = undo.then_some(true);
                response
            }
            Err(error) => Response::error(Some(&spec.id), error),
        }
    }

    /// Everything a request must pass before it runs: known command, valid params, availability, permissions,
    /// Booth rules and path grants.
    fn check(&self, request: &Request, who: &Client) -> Result<&'static CommandSpec, ErrorBody> {
        if request.v.is_some_and(|v| v != 1) {
            return Err(ErrorBody::new(ErrorCode::InvalidParams, "Only request version 1 is understood.").with_param(""));
        }
        let Some(spec) = self.registry.get(&request.command) else {
            return Err(ErrorBody::new(ErrorCode::UnknownCommand, format!("Unknown command {}.", request.command)));
        };
        let empty = json!({});
        let params = request.params.as_ref().unwrap_or(&empty);
        self.registry.validate_params(&spec.id, params)?;
        if request.detach {
            if !spec.job {
                return Err(ErrorBody::new(ErrorCode::InvalidParams, format!("{} is not a job; detach applies to jobs only.", spec.id)));
            }
            if matches!(self.mode, Mode::Headless { long_lived: false, .. }) {
                return Err(ErrorBody::new(ErrorCode::InvalidParams, "detach needs a running app; without one the job runs to the end."));
            }
        }
        if let Mode::Headless { refusal, .. } = self.mode {
            if !spec.headless {
                return Err(match refusal {
                    Refusal::NotHeadless => ErrorBody::new(ErrorCode::NotHeadless, format!("{} needs the app; run without --headless.", spec.id)),
                    Refusal::NoApp => ErrorBody::new(ErrorCode::NoApp, format!("{} needs the app, and no app is running.", spec.id)),
                });
            }
        }
        if spec.effect == Effect::Write && !who.allow_write {
            return Err(ErrorBody::new(ErrorCode::RefusedReadOnly, format!("{} changes state; this client is read-only (--allow-write).", spec.id)));
        }
        if self.backend.workspace() == Some(Workspace::Booth) {
            self.check_booth(spec, who)?;
        }
        for path in &spec.paths {
            if let Some(raw) = params.get(&path.param).and_then(Value::as_str) {
                who.check_path(raw, path.access, &format!("/{}", path.param))?;
            }
        }
        Ok(spec)
    }

    fn check_booth(&self, spec: &CommandSpec, who: &Client) -> Result<(), ErrorBody> {
        if who.kind == ClientKind::Ui {
            if !spec.workspaces.contains(&Workspace::Booth) {
                return Err(ErrorBody::new(ErrorCode::RefusedWorkspace, format!("{} is not offered in Booth.", spec.id)));
            }
            return Ok(());
        }
        if who.allow_live {
            return Ok(());
        }
        let live_write = self.mode == Mode::Attached && spec.effect == Effect::Write && spec.scope != Scope::Library;
        if spec.heavy || live_write {
            return Err(ErrorBody::new(ErrorCode::RefusedLive, "The app is in Booth; start the client with --allow-live."));
        }
        Ok(())
    }

    /// Applies one non-job command, recording its inverse when attached and undoable.
    fn apply(&self, spec: &'static CommandSpec, params: &Value) -> Result<(Value, bool), ErrorBody> {
        let call = Call { spec, params };
        if !(spec.undoable && self.mode == Mode::Attached) {
            return self.perform(self.backend.as_ref(), &call).map(|r| (r, false));
        }
        let snapshot = self.backend.snapshot(&call).map_err(|e| e.to_error())?;
        let result = self.perform(self.backend.as_ref(), &call)?;
        let step = Step { spec, params: params.clone(), snapshot, result: result.clone() };
        lock(&self.history).push(vec![step]);
        Ok((result, true))
    }

    /// Runs a command: the executor's own `control:` commands here, the rest through `backend` by scope.
    fn perform(&self, backend: &dyn Backend, call: &Call) -> Result<Value, ErrorBody> {
        let params = call.params;
        match call.spec.id.as_str() {
            "app.commands" => {
                let filter = Filter { namespace: params["namespace"].as_str(), text: params["text"].as_str() };
                let commands: Vec<Value> =
                    self.registry.list(&filter).into_iter().map(|c| serde_json::to_value(c).expect("a command serializes")).collect();
                Ok(json!({"revision": self.registry.revision(), "commands": commands}))
            }
            "app.describe" => {
                let id = params["id"].as_str().unwrap_or_default();
                match self.registry.get(id) {
                    Some(spec) => Ok(serde_json::to_value(spec).expect("a command serializes")),
                    None => Err(ErrorBody::new(ErrorCode::UnknownCommand, format!("Unknown command {id}.")).with_param("/id")),
                }
            }
            "app.version" => Ok(json!({
                "app": self.version,
                "control": env!("CARGO_PKG_VERSION"),
                "registry_revision": self.registry.revision(),
                "channel": {"major": CHANNEL_VERSION.0, "minor": CHANNEL_VERSION.1},
            })),
            "app.jobs" => Ok(json!({"jobs": self.jobs.list()})),
            "app.job.cancel" => {
                let job = params["job"].as_str().unwrap_or_default();
                if self.jobs.cancel(job) {
                    Ok(json!({"job": job}))
                } else {
                    Err(ErrorBody::new(ErrorCode::UnknownJob, format!("No running job {job}.")).with_param("/job"))
                }
            }
            "app.inspect" => self.inspect(backend, call),
            _ => {
                let outcome = match call.spec.scope {
                    Scope::Engine => backend.engine(call),
                    Scope::Library => backend.library(call),
                    Scope::App => backend.app(call),
                };
                outcome.map_err(|e| e.to_error())
            }
        }
    }

    fn inspect(&self, backend: &dyn Backend, call: &Call) -> Result<Value, ErrorBody> {
        const ALL: [&str; 7] = ["library", "workspace", "decks", "clock", "mixer", "grid", "jobs"];
        const LIVE: [&str; 5] = ["workspace", "decks", "clock", "mixer", "grid"];
        let parts: Vec<&str> = match call.params["parts"].as_array() {
            Some(parts) => parts.iter().filter_map(Value::as_str).collect(),
            None => ALL.to_vec(),
        };
        let state = backend.app(call).map_err(|e| e.to_error())?;
        let mut out = Map::new();
        out.insert("schema_version".into(), json!(1));
        out.insert("ran".into(), json!(self.ran()));
        for part in parts {
            let value = if part == "jobs" {
                json!(self.jobs.list())
            } else if LIVE.contains(&part) && self.mode != Mode::Attached {
                Value::Null
            } else {
                match state.get(part) {
                    Some(v) => v.clone(),
                    None if part == "library" => continue,
                    None => Value::Null,
                }
            };
            out.insert(part.to_owned(), value);
        }
        let out = Value::Object(out);
        match first_error(&contracts().inspect, &out) {
            None => Ok(out),
            Some((pointer, message)) => Err(ErrorBody::new(ErrorCode::Internal, format!("app.inspect breaks control-inspect at {pointer}: {message}"))),
        }
    }

    fn run_job(&self, spec: &'static CommandSpec, params: Value, detach: bool) -> Response {
        let handle = self.jobs.start(spec.namespace(), &spec.id, &self.bus);
        let job = handle.id().to_owned();
        let backend = self.backend.clone();
        let (tx, rx) = mpsc::channel();
        let spawned = thread::Builder::new().name(format!("job {job}")).spawn(move || {
            let call = Call { spec, params: &params };
            let outcome = catch_unwind(AssertUnwindSafe(|| backend.job(&call, &handle)))
                .unwrap_or_else(|_| Err(BackendError::Internal(format!("the {} job panicked", spec.id))));
            let (state, report) = match &outcome {
                Ok(report) => (JobState::Done, report.clone()),
                Err(BackendError::Cancelled) => (JobState::Cancelled, Value::Null),
                Err(e) => (JobState::Failed, json!({"error": e.to_error()})),
            };
            handle.finish(state, &report);
            let _ = tx.send(outcome);
        });
        if let Err(e) = spawned {
            return Response::error(Some(&spec.id), ErrorBody::new(ErrorCode::Internal, format!("could not start a job thread: {e}")));
        }
        let mut response = if detach {
            Response::ok(&spec.id, json!({"job": job}), self.ran())
        } else {
            match rx.recv() {
                Ok(Ok(report)) => Response::ok(&spec.id, report, self.ran()),
                Ok(Err(e)) => return Response::error(Some(&spec.id), e.to_error()),
                Err(_) => return Response::error(Some(&spec.id), ErrorBody::new(ErrorCode::Internal, "the job thread ended without an answer")),
            }
        };
        response.job = Some(job);
        response
    }

    fn undo(&self) -> Result<Value, ErrorBody> {
        let entry = lock(&self.history).undo.pop().ok_or_else(|| ErrorBody::new(ErrorCode::NothingToUndo, "Nothing to undo."))?;
        let ids: Vec<&str> = entry.iter().map(|s| s.spec.id.as_str()).collect();
        for step in entry.iter().rev() {
            let call = Call { spec: step.spec, params: &step.params };
            self.backend.revert(&call, &step.snapshot, &step.result).map_err(|e| e.to_error())?;
        }
        let result = json!({"undone": ids});
        lock(&self.history).redo.push(entry);
        Ok(result)
    }

    fn redo(&self) -> Result<Value, ErrorBody> {
        let entry = lock(&self.history).redo.pop().ok_or_else(|| ErrorBody::new(ErrorCode::NothingToUndo, "Nothing to redo."))?;
        let mut applied: Vec<Step> = Vec::with_capacity(entry.len());
        for step in &entry {
            let call = Call { spec: step.spec, params: &step.params };
            let redone = self
                .backend
                .snapshot(&call)
                .map_err(|e| e.to_error())
                .and_then(|snapshot| self.perform(self.backend.as_ref(), &call).map(|result| (snapshot, result)));
            match redone {
                Ok((snapshot, result)) => applied.push(Step { spec: step.spec, params: step.params.clone(), snapshot, result }),
                Err(mut error) => {
                    if let Some(revert) = self.revert_all(self.backend.as_ref(), &applied, |_| true) {
                        error.message = format!("{}; {}", error.message, revert.message);
                    }
                    return Err(error);
                }
            }
        }
        let ids: Vec<&str> = applied.iter().map(|s| s.spec.id.as_str()).collect();
        let result = json!({"redone": ids});
        lock(&self.history).undo.push(applied);
        Ok(result)
    }

    /// Reverts `steps` newest first (those `which` selects); the first failure, if any.
    fn revert_all(&self, backend: &dyn Backend, steps: &[Step], which: impl Fn(&Step) -> bool) -> Option<ErrorBody> {
        let mut failure = None;
        for step in steps.iter().rev().filter(|s| which(s)) {
            let call = Call { spec: step.spec, params: &step.params };
            if let Err(e) = backend.revert(&call, &step.snapshot, &step.result) {
                failure.get_or_insert(ErrorBody::new(ErrorCode::Internal, format!("reverting {} failed: {}", step.spec.id, e.to_error().message)));
            }
        }
        failure
    }

    /// `app.script`: every line checked before any runs, then all lines atomically.
    fn script(&self, params: &Value, who: &Client) -> Result<(Value, bool), ErrorBody> {
        let lines = params["requests"].as_array().map(Vec::as_slice).unwrap_or_default();
        if lines.len() > SCRIPT_MAX {
            return Err(ErrorBody::new(ErrorCode::ScriptInvalid, format!("A script has at most {SCRIPT_MAX} lines.")));
        }
        let mut plan: Vec<(u32, &'static CommandSpec, Value)> = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            let n = i as u32 + 1;
            let invalid = |message: String| ErrorBody::new(ErrorCode::ScriptInvalid, message).with_line(n);
            let request = Request::from_value(line).map_err(|e| invalid(e.message))?;
            if request.id.is_some() || request.dry_run || request.detach {
                return Err(invalid("id, dry_run and detach are not allowed in a script line.".into()));
            }
            let spec = self.check(&request, who).map_err(|e| invalid(e.message))?;
            let refusal = if spec.id == "app.script" {
                Some("a script cannot run a script")
            } else if spec.job {
                Some("jobs cannot run in a script")
            } else if spec.stops_music {
                Some("commands that can stop the music cannot run in a script")
            } else if spec.effect == Effect::Write && !spec.undoable {
                Some("only reads and undoable commands can run in a script")
            } else {
                None
            };
            if let Some(why) = refusal {
                return Err(invalid(format!("{}: {why}.", spec.id)));
            }
            plan.push((n, spec, request.params.unwrap_or_else(|| json!({}))));
        }

        let mut steps: Vec<Step> = Vec::new();
        let mut results: Vec<Value> = Vec::with_capacity(plan.len());
        let mut failure: Option<ErrorBody> = None;
        let committed = self.backend.transaction(&mut |tx: &dyn Backend| {
            for (n, spec, params) in &plan {
                let call = Call { spec, params };
                let outcome = if spec.effect == Effect::Read {
                    self.perform(tx, &call)
                } else {
                    tx.snapshot(&call).map_err(|e| e.to_error()).and_then(|snapshot| {
                        let result = self.perform(tx, &call)?;
                        steps.push(Step { spec, params: params.clone(), snapshot, result: result.clone() });
                        Ok(result)
                    })
                };
                match outcome {
                    Ok(result) => results.push(result),
                    Err(error) => {
                        let mut message = format!("Line {n} ({}) failed: {}", spec.id, error.message);
                        if let Some(e) = self.revert_all(tx, &steps, |s| s.spec.scope != Scope::Library) {
                            message.push_str(&format!("; {}", e.message));
                        }
                        failure = Some(ErrorBody::new(ErrorCode::ScriptRolledBack, message).with_line(*n));
                        return false;
                    }
                }
            }
            true
        });
        if let Some(failure) = failure {
            return Err(failure);
        }
        match committed {
            Ok(true) => {
                let undo = self.mode == Mode::Attached && !steps.is_empty();
                if undo {
                    lock(&self.history).push(steps);
                }
                Ok((json!({"results": results}), undo))
            }
            Ok(false) | Err(_) => {
                let why = match committed {
                    Err(e) => e.to_error().message,
                    _ => "the library did not commit".to_owned(),
                };
                let mut message = format!("The script's library transaction failed: {why}");
                if let Some(revert) = self.revert_all(self.backend.as_ref(), &steps, |s| s.spec.scope != Scope::Library) {
                    message.push_str(&format!("; {}", revert.message));
                }
                Err(ErrorBody::new(ErrorCode::ScriptRolledBack, message))
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
