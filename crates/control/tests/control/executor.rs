use std::sync::Arc;
use std::time::{Duration, Instant};

use mint_studio_control::{
    compile, contract_schema, Client, ClientKind, Domain, ErrorCode, EventKind, Executor, JobState, Mode, PathAccess, Ran, Refusal, Request,
    RequestId, Response, Workspace,
};
use serde_json::{json, Value};

use crate::support::{assert_contract, Fake, T1, T2, T3};

fn attached(fake: Fake) -> (Arc<Fake>, Executor) {
    let fake = Arc::new(fake);
    (fake.clone(), Executor::new(fake, Mode::Attached, "0.1.0-test"))
}

fn headless(fake: Fake, refusal: Refusal) -> (Arc<Fake>, Executor) {
    let fake = Arc::new(fake);
    (fake.clone(), Executor::new(fake, Mode::Headless { refusal, long_lived: false }, "0.1.0-test"))
}

fn run(exec: &Executor, who: &Client, command: &str, params: Value) -> Response {
    let response = exec.run(Request::new(command, params), who);
    assert_contract(&response);
    response
}

fn remote_cli(allow_live: bool) -> Client {
    Client { remote: true, ..Client::cli(allow_live) }
}

#[test]
fn unknown_command_and_invalid_params() {
    let (_, exec) = attached(Fake::new());
    let r = exec.run(Request { id: Some(RequestId::Text("a".into())), ..Request::new("deck.flip", json!({})) }, &Client::ui());
    assert_contract(&r);
    assert_eq!(r.id, Some(RequestId::Text("a".into())));
    assert_eq!(r.code(), Some(ErrorCode::UnknownCommand));
    assert_eq!(ErrorCode::UnknownCommand.exit_code(), 2);
    let r = run(&exec, &Client::ui(), "track.rate", json!({"uids": [T1], "rating": 9}));
    assert_eq!(r.code(), Some(ErrorCode::InvalidParams));
    assert_eq!(r.error.unwrap().param.as_deref(), Some("/rating"));
    let r = exec.run(Request { v: Some(2), ..Request::new("app.version", json!({})) }, &Client::ui());
    assert_eq!(r.code(), Some(ErrorCode::InvalidParams));
}

#[test]
fn track_override_takes_only_the_library_override_fields() {
    let (_, exec) = attached(Fake::new());
    for field in ["title", "artist", "album", "genre", "label", "year", "key"] {
        let r = exec.run(Request { dry_run: true, ..Request::new("track.override", json!({"uid": T1, "overrides": {field: "x"}})) }, &Client::ui());
        assert!(r.ok, "{field}: {r:?}");
    }
    let r = run(&exec, &Client::ui(), "track.override", json!({"uid": T1, "overrides": {"comment_source": "x"}}));
    assert_eq!(r.code(), Some(ErrorCode::InvalidParams), "the source comment is the source's, not an override");
}

#[test]
fn dry_run_checks_and_lists_calls_without_running() {
    let (fake, exec) = attached(Fake::new());
    let r = exec.run(Request { dry_run: true, ..Request::new("track.rate", json!({"uids": [T1], "rating": 4})) }, &Client::ui());
    assert_contract(&r);
    assert_eq!(r.result.unwrap(), json!({"dry_run": true, "calls": ["library:tracks_update"], "params": {"uids": [T1], "rating": 4}}));
    assert_eq!(fake.rating(T1), 0);
    let read_only = Client { allow_write: false, ..Client::cli(false) };
    let r = exec.run(Request { dry_run: true, ..Request::new("track.rate", json!({"uids": [T1], "rating": 4})) }, &read_only);
    assert_eq!(r.code(), Some(ErrorCode::RefusedReadOnly));
}

#[test]
fn headless_refuses_app_commands_and_runs_library_ones() {
    let (fake, exec) = headless(Fake::new(), Refusal::NoApp);
    assert_eq!(run(&exec, &Client::cli(false), "deck.play", json!({"deck": 1})).code(), Some(ErrorCode::NoApp));
    assert_eq!(run(&exec, &Client::cli(false), "app.undo", json!({})).code(), Some(ErrorCode::NoApp));
    let r = run(&exec, &Client::cli(false), "track.rate", json!({"uids": [T1], "rating": 3}));
    assert!(r.ok && r.ran == Some(Ran::Headless) && r.undo.is_none());
    assert_eq!(fake.rating(T1), 3);
    let (_, exec) = headless(Fake::new(), Refusal::NotHeadless);
    assert_eq!(run(&exec, &Client::cli(false), "deck.play", json!({"deck": 1})).code(), Some(ErrorCode::NotHeadless));
}

#[test]
fn owner_errors_pass_through_as_failed() {
    let (_, exec) = attached(Fake::new());
    let r = run(&exec, &Client::ui(), "deck.play", json!({"deck": 3}));
    let error = r.error.unwrap();
    assert_eq!((error.code, error.domain, error.domain_code.as_deref()), (ErrorCode::Failed, Some(Domain::Engine), Some("deck_empty")));
    let r = run(&exec, &Client::ui(), "deck.play", json!({"deck": 1}));
    assert_eq!(r.result.unwrap(), json!({"applied_frame": 512}));
}

#[test]
fn read_only_clients_cannot_write() {
    let (fake, exec) = attached(Fake::new());
    let mcp = Client::mcp(false, false, vec![], vec![]);
    assert_eq!(run(&exec, &mcp, "track.rate", json!({"uids": [T1], "rating": 5})).code(), Some(ErrorCode::RefusedReadOnly));
    assert_eq!(fake.rating(T1), 0);
    assert!(run(&exec, &mcp, "library.search", json!({"query": {"text": "x", "limit": 10}})).ok);
}

#[test]
fn booth_rules() {
    let (_, exec) = attached(Fake::new().with_workspace(Workspace::Booth));
    let remote = remote_cli(false);
    assert_eq!(run(&exec, &remote, "deck.play", json!({"deck": 1})).code(), Some(ErrorCode::RefusedLive));
    assert_eq!(run(&exec, &remote, "view.dim", json!({"level": 70})).code(), Some(ErrorCode::RefusedLive));
    assert_eq!(run(&exec, &remote, "analysis.run", json!({"all": true})).code(), Some(ErrorCode::RefusedLive));
    assert!(run(&exec, &remote, "track.rate", json!({"uids": [T1], "rating": 2})).ok, "light library writes pass");
    assert!(run(&exec, &remote, "app.inspect", json!({})).ok, "reads pass");
    let live = remote_cli(true);
    assert!(run(&exec, &live, "deck.play", json!({"deck": 1})).ok);
    assert!(run(&exec, &live, "analysis.run", json!({"all": true})).ok);
    // The UI is refused only what Booth does not offer.
    assert!(run(&exec, &Client::ui(), "deck.play", json!({"deck": 1})).ok);
    assert_eq!(run(&exec, &Client::ui(), "deck.beatgrid.shift", json!({"deck": 1, "ms": 5})).code(), Some(ErrorCode::RefusedWorkspace));
    // A headless CLI that saw Booth in the app's welcome refuses heavy work too.
    let (_, exec) = headless(Fake::new().with_workspace(Workspace::Booth), Refusal::NotHeadless);
    assert_eq!(run(&exec, &Client::cli(false), "analysis.run", json!({"all": true})).code(), Some(ErrorCode::RefusedLive));
    assert!(run(&exec, &Client::cli(false), "track.rate", json!({"uids": [T1], "rating": 2})).ok);
}

#[test]
fn undo_and_redo() {
    let (fake, exec) = attached(Fake::new());
    let ui = Client::ui();
    assert_eq!(run(&exec, &ui, "app.undo", json!({})).code(), Some(ErrorCode::NothingToUndo));
    let r = run(&exec, &ui, "track.rate", json!({"uids": [T1, T2], "rating": 4}));
    assert_eq!(r.undo, Some(true));
    let r = run(&exec, &ui, "crate.create", json!({"name": "Warm up", "kind": "crate"}));
    assert_eq!(r.undo, Some(true));
    assert_eq!(fake.library().crates.len(), 1);
    assert_eq!(run(&exec, &ui, "app.undo", json!({})).result.unwrap(), json!({"undone": ["crate.create"]}));
    assert!(fake.library().crates.is_empty());
    run(&exec, &ui, "app.undo", json!({}));
    assert_eq!((fake.rating(T1), fake.rating(T2)), (0, 0));
    assert_eq!(run(&exec, &ui, "app.redo", json!({})).result.unwrap(), json!({"redone": ["track.rate"]}));
    assert_eq!(fake.rating(T1), 4);
    // A new undoable command clears redo.
    run(&exec, &ui, "track.rate", json!({"uids": [T3], "rating": 1}));
    assert_eq!(run(&exec, &ui, "app.redo", json!({})).code(), Some(ErrorCode::NothingToUndo));
    // Reads and non-undoable writes leave the stack alone.
    assert!(run(&exec, &ui, "deck.play", json!({"deck": 1})).undo.is_none());
    run(&exec, &ui, "app.undo", json!({}));
    assert_eq!(fake.rating(T3), 0);
    // An undo whose inverse fails answers failed and drops the entry.
    run(&exec, &ui, "crate.create", json!({"name": "Gone", "kind": "crate"}));
    fake.state.lock().unwrap().library.crates.clear();
    let r = run(&exec, &ui, "app.undo", json!({}));
    assert_eq!(r.error.unwrap().domain_code.as_deref(), Some("not_found"));
    run(&exec, &ui, "app.undo", json!({}));
    assert_eq!(fake.rating(T1), 0);
}

fn script(lines: Value) -> Value {
    json!({"requests": lines})
}

#[test]
fn scripts_are_checked_first_and_one_undo_entry() {
    let (fake, exec) = attached(Fake::new());
    let ui = Client::ui();
    let r = run(
        &exec,
        &ui,
        "app.script",
        script(json!([
            {"command": "track.rate", "params": {"uids": [T1], "rating": 5}},
            {"command": "track.show", "params": {"uids": [T1]}},
            {"command": "crate.create", "params": {"name": "Peak", "kind": "crate"}},
            {"command": "deck.hotcue.set", "params": {"deck": 1, "index": 1, "position": {"ms": 30.0}}}
        ])),
    );
    assert!(r.ok, "{r:?}");
    assert_eq!(r.undo, Some(true));
    let results = &r.result.unwrap()["results"];
    assert_eq!(results[1]["tracks"][0]["rating"], json!(5), "reads see the script's own writes");
    assert_eq!((fake.rating(T1), fake.library().crates.len(), fake.hotcue(1, 1)), (5, 1, Some(30.0)));
    let undone = run(&exec, &ui, "app.undo", json!({}));
    assert_eq!(undone.result.unwrap()["undone"], json!(["track.rate", "crate.create", "deck.hotcue.set"]));
    assert_eq!((fake.rating(T1), fake.library().crates.len(), fake.hotcue(1, 1)), (0, 0, None));
}

#[test]
fn script_lines_that_cannot_be_undone_are_refused_before_anything_runs() {
    let (fake, exec) = attached(Fake::new());
    let ui = Client::ui();
    let cases = [
        (json!({"command": "analysis.run", "params": {"all": true}}), "jobs"),
        (json!({"command": "deck.eject", "params": {"deck": 1}}), "stop the music"),
        (json!({"command": "crate.delete", "params": {"uid": T2}}), "undoable"),
        (json!({"command": "app.script", "params": {"requests": [{"command": "app.version"}]}}), "script"),
        (json!({"command": "deck.flip"}), "Unknown command"),
        (json!({"command": "track.rate", "params": {"uids": [T1], "rating": 9}}), "/rating"),
        (json!({"id": 4, "command": "app.version"}), "not allowed"),
    ];
    for (line, why) in cases {
        let r = run(&exec, &ui, "app.script", script(json!([{"command": "track.rate", "params": {"uids": [T1], "rating": 5}}, line])));
        let error = r.error.unwrap();
        assert_eq!((error.code, error.line), (ErrorCode::ScriptInvalid, Some(2)));
        assert!(error.message.contains(why), "{} lacks {why}", error.message);
        assert_eq!(fake.rating(T1), 0);
    }
    assert_eq!(fake.state.lock().unwrap().transactions, 0);
    let read_only = Client::mcp(false, false, vec![], vec![]);
    assert_eq!(run(&exec, &read_only, "app.script", script(json!([{"command": "app.version"}]))).code(), Some(ErrorCode::RefusedReadOnly));
}

#[test]
fn a_failing_line_rolls_the_whole_script_back() {
    let (fake, exec) = attached(Fake::new());
    fake.state.lock().unwrap().hotcues.insert((2, 3), 12.5);
    fake.fail_on("crate.rename");
    let r = run(
        &exec,
        &Client::ui(),
        "app.script",
        script(json!([
            {"command": "deck.hotcue.set", "params": {"deck": 2, "index": 3, "position": {"ms": 40.0}}},
            {"command": "track.rate", "params": {"uids": [T1, T2], "rating": 3}},
            {"command": "crate.create", "params": {"name": "Peak", "kind": "crate"}},
            {"command": "crate.rename", "params": {"uid": T3, "name": "x"}}
        ])),
    );
    let error = r.error.unwrap();
    assert_eq!((error.code, error.line), (ErrorCode::ScriptRolledBack, Some(4)));
    assert!(error.message.contains("crate.rename failed in the fake"), "{}", error.message);
    assert_eq!((fake.rating(T1), fake.rating(T2), fake.library().crates.len()), (0, 0, 0), "library writes rolled back");
    assert_eq!(fake.hotcue(2, 3), Some(12.5), "engine writes reverted by their inverse");
    assert_eq!(fake.state.lock().unwrap().rollbacks, 1);
    assert_eq!(run(&exec, &Client::ui(), "app.undo", json!({})).code(), Some(ErrorCode::NothingToUndo));
}

#[test]
fn headless_scripts_are_atomic_without_undo() {
    let (fake, exec) = headless(Fake::new(), Refusal::NoApp);
    let r = run(&exec, &Client::cli(false), "app.script", script(json!([{"command": "track.rate", "params": {"uids": [T1], "rating": 2}}])));
    assert!(r.ok && r.undo.is_none());
    assert_eq!(fake.rating(T1), 2);
}

fn job_id_ok(job: &str, namespace: &str) {
    let (ns, ulid) = job.split_once('-').unwrap();
    assert_eq!(ns, namespace);
    assert_eq!(ulid.len(), 26);
}

#[test]
fn jobs_wait_detach_list_and_cancel() {
    let (_, exec) = attached(Fake::new());
    let exec = Arc::new(exec);
    let ui = Client::ui();
    let events = exec.subscribe(&[EventKind::Jobs]);
    let r = run(&exec, &ui, "analysis.run", json!({"all": true}));
    assert_eq!(r.result.clone().unwrap(), json!({"done": 5, "failed": 0}));
    job_id_ok(r.job.as_deref().unwrap(), "analysis");
    let mut seen = Vec::new();
    while let Ok(event) = events.recv_timeout(Duration::from_millis(200)) {
        seen.push(event.event.clone());
        if event.event == "job.done" {
            assert_eq!(event.payload["state"], json!("done"));
            break;
        }
    }
    assert_eq!(seen.first().map(String::as_str), Some("job.progress"));
    assert_eq!(seen.last().map(String::as_str), Some("job.done"));
    assert!(seen.len() < 6, "progress is throttled: {seen:?}");

    let detached = exec.run(Request { detach: true, ..Request::new("analysis.run", json!({"all": true, "force": true})) }, &ui);
    assert_contract(&detached);
    let job = detached.job.clone().unwrap();
    assert_eq!(detached.result.unwrap(), json!({"job": job}));
    let listed = run(&exec, &ui, "app.jobs", json!({})).result.unwrap();
    assert!(listed["jobs"].as_array().unwrap().iter().any(|j| j["job"] == json!(job) && j["state"] == json!("running")));
    assert!(run(&exec, &ui, "app.job.cancel", json!({"job": job})).ok);
    let deadline = Instant::now() + Duration::from_secs(5);
    while exec.jobs().iter().any(|j| j.job == job && j.state != JobState::Cancelled) {
        assert!(Instant::now() < deadline, "the job never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(run(&exec, &ui, "app.job.cancel", json!({"job": job})).code(), Some(ErrorCode::UnknownJob));

    // Waiting on a job another client cancels answers cancelled.
    let waiter = {
        let exec = exec.clone();
        std::thread::spawn(move || exec.run(Request::new("analysis.run", json!({"all": true, "force": true})), &Client::ui()))
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let running = loop {
        if let Some(j) = exec.jobs().into_iter().find(|j| j.state == JobState::Running) {
            break j.job;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    };
    run(&exec, &ui, "app.job.cancel", json!({"job": running}));
    let r = waiter.join().unwrap();
    assert_contract(&r);
    assert_eq!(r.code(), Some(ErrorCode::Cancelled));
}

#[test]
fn detach_needs_an_app_or_a_long_lived_process() {
    let (_, exec) = headless(Fake::new(), Refusal::NoApp);
    let r = exec.run(Request { detach: true, ..Request::new("analysis.run", json!({"all": true})) }, &Client::cli(false));
    assert_eq!(r.code(), Some(ErrorCode::InvalidParams));
    let r = exec.run(Request { detach: true, ..Request::new("track.rate", json!({"uids": [T1], "rating": 1})) }, &Client::cli(false));
    assert_eq!(r.code(), Some(ErrorCode::InvalidParams));
    let fake = Arc::new(Fake::new());
    let exec = Executor::new(fake, Mode::Headless { refusal: Refusal::NoApp, long_lived: true }, "0.1.0-test");
    let r = exec.run(Request { detach: true, ..Request::new("analysis.run", json!({"all": true})) }, &Client::mcp(true, false, vec![], vec![]));
    assert!(r.ok && r.job.is_some());
}

#[test]
fn failed_jobs_pass_the_owner_error() {
    let (fake, exec) = attached(Fake::new());
    fake.fail_on("library.scan");
    let r = run(&exec, &Client::ui(), "library.scan", json!({"plugin_id": "app.mint.studio.local"}));
    let error = r.error.unwrap();
    assert_eq!((error.code, error.domain), (ErrorCode::Failed, Some(Domain::Library)));
    assert_eq!(exec.jobs()[0].state, JobState::Failed);
}

#[test]
fn path_params_stay_inside_grants() {
    let root = tempfile::tempdir().unwrap();
    let granted = root.path().join("exports");
    let outside = root.path().join("private");
    std::fs::create_dir_all(&granted).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, granted.join("escape")).unwrap();
    let (_, exec) = attached(Fake::new());
    let mcp = Client::mcp(true, false, vec![root.path().join("data")], vec![granted.clone()]);
    let export = |path: &std::path::Path| json!({"track": T1, "path": path.to_str().unwrap()});
    assert!(run(&exec, &mcp, "export.track", export(&granted.join("new/mix.wav"))).ok, "a missing file inside a grant");
    let mut escapes = vec![outside.join("mix.wav"), granted.join("../private/mix.wav")];
    if cfg!(unix) {
        escapes.push(granted.join("escape/mix.wav"));
    }
    for path in escapes {
        let error = run(&exec, &mcp, "export.track", export(&path)).error.unwrap();
        assert_eq!((error.code, error.param.as_deref()), (ErrorCode::RefusedPath, Some("/path")), "{}", path.display());
        assert!(error.message.contains("outside"));
    }
    let relative = run(&exec, &mcp, "export.track", json!({"track": T1, "path": "mix.wav"})).error.unwrap();
    assert_eq!(relative.code, ErrorCode::RefusedPath);
    // Reads may come from the read roots; writes may not.
    let data = root.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let xml = data.join("rekordbox.xml");
    assert!(run(&exec, &mcp, "library.import_rekordbox", json!({"path": xml.to_str().unwrap()})).ok);
    let to_data = json!({"path": xml.to_str().unwrap(), "scope": "all"});
    assert_eq!(run(&exec, &mcp, "library.export_rekordbox", to_data).code(), Some(ErrorCode::RefusedPath));
    // The local CLI may name any path, relative ones included.
    assert!(run(&exec, &Client::cli(false), "export.track", json!({"track": T1, "path": "mix.wav"})).ok);
    assert_eq!(Client::cli(false).paths, PathAccess::Any);
}

#[test]
fn inspect_snapshots_match_the_contract() {
    let validator = compile(contract_schema("control-inspect.schema.json")).unwrap();
    let (_, exec) = headless(Fake::new(), Refusal::NoApp);
    let r = run(&exec, &Client::cli(false), "app.inspect", json!({}));
    let snapshot = r.result.unwrap();
    assert!(validator.is_valid(&snapshot), "{snapshot}");
    assert_eq!(snapshot["ran"], json!("headless"));
    for live in ["workspace", "decks", "clock", "mixer", "grid", "output"] {
        assert_eq!(snapshot[live], Value::Null, "{live}");
    }
    assert_eq!(snapshot["library"]["tracks"], json!(3));
    let (_, exec) = attached(Fake::new());
    let snapshot = run(&exec, &Client::ui(), "app.inspect", json!({})).result.unwrap();
    assert!(validator.is_valid(&snapshot), "{snapshot}");
    assert_eq!(snapshot["decks"][0]["track"], json!(T1));
    assert_eq!(snapshot["output"]["mode"], json!("none"), "the output part comes from the app");
    let parts = run(&exec, &Client::ui(), "app.inspect", json!({"parts": ["clock", "jobs"]})).result.unwrap();
    let keys: Vec<&String> = parts.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["clock", "jobs", "ran", "schema_version"]);
}

#[test]
fn registry_commands_answer_from_the_executor() {
    let (_, exec) = headless(Fake::new(), Refusal::NoApp);
    let cli = Client::cli(false);
    let listed = run(&exec, &cli, "app.commands", json!({"namespace": "clock"})).result.unwrap();
    let ids: Vec<&str> = listed["commands"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["clock.tempo", "clock.tap", "clock.nudge", "clock.source", "clock.master"]);
    let described = run(&exec, &cli, "app.describe", json!({"id": "deck.cue"})).result.unwrap();
    assert_eq!(described["momentary"], json!(true));
    assert_eq!(run(&exec, &cli, "app.describe", json!({"id": "deck.flip"})).code(), Some(ErrorCode::UnknownCommand));
    let version = run(&exec, &cli, "app.version", json!({})).result.unwrap();
    assert_eq!(version["channel"], json!({"major": 1, "minor": 0}));
    assert_eq!(version["app"], json!("0.1.0-test"));
    assert_eq!(Client::ui().kind, ClientKind::Ui);
}

#[test]
fn a_script_dry_run_runs_the_script_checks_and_lists_each_line() {
    let (fake, exec) = headless(Fake::new(), Refusal::NotHeadless);
    let dry = |lines: Value| exec.run(Request { dry_run: true, ..Request::new("app.script", script(lines)) }, &Client::cli(false));
    let refused = dry(json!([
        {"command": "track.rate", "params": {"uids": [T1], "rating": 5}},
        {"command": "track.remove", "params": {"uids": [T2]}}
    ]));
    assert_contract(&refused);
    let error = refused.error.unwrap();
    assert_eq!((error.code, error.line), (ErrorCode::ScriptInvalid, Some(2)), "{}", error.message);
    let planned = dry(json!([{"command": "track.rate", "params": {"uids": [T1], "rating": 5}}, {"command": "track.show", "params": {"uids": [T1]}}]));
    assert_contract(&planned);
    let lines = &planned.result.unwrap()["lines"];
    assert_eq!(lines[0], json!({"command": "track.rate", "calls": ["library:tracks_update"], "params": {"uids": [T1], "rating": 5}}));
    assert_eq!(lines[1]["command"], json!("track.show"));
    assert_eq!((fake.rating(T1), fake.state.lock().unwrap().transactions), (0, 0), "a dry run runs nothing");
}

#[test]
fn script_errors_name_the_line_once_and_unknown_commands_are_script_invalid() {
    let (fake, exec) = attached(Fake::new());
    fake.fail_on("crate.rename");
    let failed = run(&exec, &Client::ui(), "app.script", script(json!([{"command": "app.version"}, {"command": "crate.rename", "params": {"uid": T3, "name": "x"}}])));
    let error = failed.error.unwrap();
    assert_eq!((error.code, error.line), (ErrorCode::ScriptRolledBack, Some(2)));
    assert!(!error.message.contains("Line") && !error.message.contains('2'), "the message repeats a line number: {}", error.message);
    // An id the command pattern refuses is as unknown as one it allows.
    for command in ["nope.x", "deck.zzz"] {
        let r = run(&exec, &Client::ui(), "app.script", script(json!([{"command": "app.version"}, {"command": command}])));
        let error = r.error.unwrap();
        assert_eq!((error.code, error.line, error.param), (ErrorCode::ScriptInvalid, Some(2), None), "{command}: {}", error.message);
    }
    let extra = run(&exec, &Client::ui(), "app.script", script(json!([{"command": "app.version", "colour": 1}])));
    assert_eq!(extra.error.map(|e| (e.code, e.line)), Some((ErrorCode::ScriptInvalid, Some(1))));
}

#[test]
fn in_booth_a_script_is_judged_by_its_lines_and_jobs_can_be_cancelled() {
    let (fake, exec) = attached(Fake::new().with_workspace(Workspace::Booth));
    let remote = remote_cli(false);
    let light = run(&exec, &remote, "app.script", script(json!([{"command": "track.rate", "params": {"uids": [T1], "rating": 4}}])));
    assert!(light.ok, "{light:?}");
    assert_eq!(fake.rating(T1), 4);
    let live = run(&exec, &remote, "app.script", script(json!([{"command": "deck.hotcue.set", "params": {"deck": 1, "index": 1, "position": {"ms": 1.0}}}])));
    let error = live.error.unwrap();
    assert_eq!((error.code, error.line), (ErrorCode::ScriptInvalid, Some(1)));
    assert!(error.message.contains("Booth"), "{}", error.message);
    assert_eq!(fake.hotcue(1, 1), None);
    let cancel = run(&exec, &remote, "app.job.cancel", json!({"job": "analysis-01HZX3K9Q2V7M4T8B6N5C1D0E1"}));
    assert_eq!(cancel.code(), Some(ErrorCode::UnknownJob), "cancel reaches the jobs, not the Booth rules");
}

#[test]
fn mcp_cannot_accept_a_model_licence() {
    let (_, exec) = headless(Fake::new(), Refusal::NoApp);
    let consent = json!({"asset": {"kind": "model", "id": "htdemucs"}, "spdx": "MIT"});
    let mcp = Client::mcp(true, true, vec![], vec![]);
    let refused = exec.run(Request { dry_run: true, ..Request::new("stems.setup.consent", consent.clone()) }, &mcp);
    assert_contract(&refused);
    assert_eq!(refused.code(), Some(ErrorCode::RefusedReadOnly));
    assert!(exec.run(Request { dry_run: true, ..Request::new("stems.setup.consent", consent) }, &Client::cli(false)).ok);
}

#[test]
fn suggesting_from_the_master_deck_needs_the_app() {
    for (refusal, code) in [(Refusal::NoApp, ErrorCode::NoApp), (Refusal::NotHeadless, ErrorCode::NotHeadless)] {
        let (_, exec) = headless(Fake::new(), refusal);
        assert_eq!(run(&exec, &Client::cli(false), "library.suggest", json!({"deck": 1})).code(), Some(code));
        assert!(run(&exec, &Client::cli(false), "library.suggest", json!({"track": T1})).ok);
    }
    let (_, exec) = attached(Fake::new());
    assert!(run(&exec, &Client::ui(), "library.suggest", json!({})).ok);
}

#[test]
fn nested_path_params_are_checked_too() {
    let root = tempfile::tempdir().unwrap();
    let granted = root.path().join("grant");
    std::fs::create_dir_all(&granted).unwrap();
    let (_, exec) = attached(Fake::new());
    let mcp = Client::mcp(true, false, vec![], vec![granted.clone()]);
    let xml = granted.join("in.xml");
    let import = |to: &str| json!({"path": xml.to_str().unwrap(), "path_map": [{"from": "/Volumes/Old", "to": granted.to_str().unwrap()}, {"from": "C:\\Music", "to": to}]});
    for to in ["relative/music", "/etc"] {
        let error = exec.run(Request { dry_run: true, ..Request::new("library.import_rekordbox", import(to)) }, &mcp).error.unwrap();
        assert_eq!((error.code, error.param.as_deref()), (ErrorCode::RefusedPath, Some("/path_map/1/to")), "{to}");
    }
    let inside = granted.join("music");
    assert!(exec.run(Request { dry_run: true, ..Request::new("library.import_rekordbox", import(inside.to_str().unwrap())) }, &mcp).ok);
}

#[cfg(unix)]
#[test]
fn a_dangling_link_inside_a_grant_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let granted = root.path().join("grant");
    std::fs::create_dir_all(&granted).unwrap();
    std::os::unix::fs::symlink(root.path().join("outside").join("escaped.wav"), granted.join("mix.wav")).unwrap();
    std::os::unix::fs::symlink(root.path().join("nowhere"), granted.join("folder")).unwrap();
    let (_, exec) = attached(Fake::new());
    let mcp = Client::mcp(true, false, vec![], vec![granted.clone()]);
    for path in [granted.join("mix.wav"), granted.join("folder").join("mix.wav")] {
        let error = run(&exec, &mcp, "export.track", json!({"track": T1, "path": path.to_str().unwrap()})).error.unwrap();
        assert_eq!((error.code, error.param.as_deref()), (ErrorCode::RefusedPath, Some("/path")), "{}", path.display());
    }
    assert!(run(&exec, &mcp, "export.track", json!({"track": T1, "path": granted.join("new.wav").to_str().unwrap()})).ok);
}

#[test]
fn track_edit_put_assigns_the_uid_position_and_timestamps_it_is_not_given() {
    let (_, exec) = headless(Fake::new(), Refusal::NoApp);
    let edit = json!({"track": T1, "name": "Loop intro", "beats_per_bar": 4, "regions": [{"source_beat": 0, "beats": 16}]});
    let r = exec.run(Request { dry_run: true, ..Request::new("track.edit.put", json!({"edit": edit})) }, &Client::cli(false));
    assert_contract(&r);
    let completed = &r.result.as_ref().unwrap()["params"]["edit"];
    assert_eq!(completed["uid"].as_str().map(str::len), Some(26), "{completed}");
    assert_eq!(completed["position"], json!(0));
    assert!(completed["created_at"].is_string() && completed["updated_at"].is_string(), "{completed}");

    let given = json!({"uid": T2, "track": T1, "name": "Loop intro", "position": 3, "beats_per_bar": 4, "regions": [{"source_beat": 0, "beats": 16}], "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"});
    let r = exec.run(Request { dry_run: true, ..Request::new("track.edit.put", json!({"edit": given})) }, &Client::cli(false));
    assert_eq!(r.result.as_ref().unwrap()["params"]["edit"], given);
}

#[test]
fn granting_a_source_a_folder_needs_the_app_and_a_folder_the_client_may_read() {
    for (refusal, code) in [(Refusal::NoApp, ErrorCode::NoApp), (Refusal::NotHeadless, ErrorCode::NotHeadless)] {
        let (_, exec) = headless(Fake::new(), refusal);
        for command in ["library.source.grant", "library.source.revoke"] {
            assert_eq!(run(&exec, &Client::cli(false), command, json!({"plugin_id": "org.mint.source.local-files", "path": "/music"})).code(), Some(code), "{command}");
        }
    }
    let root = tempfile::tempdir().unwrap();
    let granted = root.path().join("music");
    std::fs::create_dir_all(&granted).unwrap();
    let (_, exec) = attached(Fake::new());
    let grant = |path: &std::path::Path| json!({"plugin_id": "org.mint.source.local-files", "path": path.to_str().unwrap()});
    let reader = Client::mcp(false, false, vec![], vec![granted.clone()]);
    assert_eq!(run(&exec, &reader, "library.source.grant", grant(&granted)).code(), Some(ErrorCode::RefusedReadOnly), "a grant is a write");
    let writer = Client::mcp(true, false, vec![], vec![granted.clone()]);
    assert!(run(&exec, &writer, "library.source.grant", grant(&granted)).ok);
    let error = run(&exec, &writer, "library.source.grant", grant(&root.path().join("private"))).error.unwrap();
    assert_eq!((error.code, error.param.as_deref()), (ErrorCode::RefusedPath, Some("/path")), "a client cannot hand a source a folder it may not read");
}
