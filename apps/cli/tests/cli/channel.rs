//! Attached: `mint` talks to a running app over the control channel; here a fake app serves the data dir.

use std::sync::{Arc, Mutex};

use std::path::Path;

use mint_studio_control::channel::{attach, serve_channel, AuditEntry, ChannelHandle, Hello, ServeOptions};
use mint_studio_control::{Backend, BackendError, BackendResult, Call, ClientKind, Executor, JobHandle, Mode, Workspace};
use serde_json::{json, Value};

use crate::support::{command, kicks, mint, mint_json, text};

/// An app whose engine, library and jobs record the commands they are given.
#[derive(Default)]
struct FakeApp {
    engine: Mutex<Vec<(String, Value)>>,
    calls: Mutex<Vec<(String, Value)>>,
    booth: bool,
}

const TRACK: &str = "01HZX3K9Q2V7M4T8B6N5C1D0E1";

/// The fake app serving `dir`, and its channel.
fn serve(dir: &Path, app: FakeApp) -> (Arc<FakeApp>, ChannelHandle) {
    let app = Arc::new(app);
    let exec = Arc::new(Executor::new(app.clone(), Mode::Attached, "0.0.0-test"));
    let handle = serve_channel(exec, dir, ServeOptions::new(dir, Arc::new(|_: &AuditEntry| {}))).unwrap();
    (app, handle)
}

impl Backend for FakeApp {
    fn engine(&self, call: &Call) -> BackendResult<Value> {
        self.engine.lock().unwrap().push((call.spec.id.clone(), call.params.clone()));
        Ok(json!({"applied_frame": 512}))
    }

    fn library(&self, call: &Call) -> BackendResult<Value> {
        self.calls.lock().unwrap().push((call.spec.id.clone(), call.params.clone()));
        match call.spec.id.as_str() {
            "library.search" => Ok(json!({"revision": 1, "total": 0, "tracks": [], "next": null})),
            "track.add" | "track.lookup" => Ok(json!({"uid": TRACK})),
            other => Err(BackendError::Internal(format!("the fake app has no {other}"))),
        }
    }

    fn app(&self, call: &Call) -> BackendResult<Value> {
        Err(BackendError::Internal(format!("the fake app has no {}", call.spec.id)))
    }

    fn job(&self, call: &Call, _job: &JobHandle) -> BackendResult<Value> {
        self.calls.lock().unwrap().push((call.spec.id.clone(), call.params.clone()));
        Ok(json!({"done": 1}))
    }

    fn snapshot(&self, _call: &Call) -> BackendResult<Value> {
        Ok(Value::Null)
    }

    fn revert(&self, _call: &Call, _snapshot: &Value, _result: &Value) -> BackendResult<()> {
        Ok(())
    }

    fn transaction(&self, body: &mut dyn FnMut(&dyn Backend) -> bool) -> BackendResult<bool> {
        Ok(body(self))
    }

    fn workspace(&self) -> Option<Workspace> {
        Some(if self.booth { Workspace::Booth } else { Workspace::Studio })
    }
}

#[test]
fn commands_run_in_the_app_when_one_serves_the_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let app = Arc::new(FakeApp::default());
    let exec = Arc::new(Executor::new(app.clone(), Mode::Attached, "0.0.0-test"));
    let handle = serve_channel(exec, dir.path(), ServeOptions::new(dir.path(), Arc::new(|_: &AuditEntry| {}))).unwrap();

    let played = mint_json(dir.path(), &["run", "-c", r#"deck.play {"deck":1}"#]);
    let response = played.json();
    assert_eq!(played.code, 0, "{response}");
    assert_eq!(response["ran"], json!("attached"));
    assert_eq!(*app.engine.lock().unwrap(), vec![("deck.play".to_owned(), json!({"deck": 1}))]);

    let searched = mint_json(dir.path(), &["library", "search", "anything"]);
    assert_eq!(searched.json()["ran"], json!("attached"));

    let headless = mint_json(dir.path(), &["--headless", "run", "-c", r#"deck.play {"deck":2}"#]);
    assert_eq!(headless.code, 1);
    assert_eq!(headless.json()["error"]["code"], json!("not_headless"));
    assert_eq!(app.engine.lock().unwrap().len(), 1);

    drop(handle);
    let gone = mint(dir.path(), &["run", "-c", r#"deck.play {"deck":1}"#]);
    assert_eq!(gone.code, 1);
    assert!(gone.stderr.contains("no_app"), "{}", gone.stderr);
}

#[test]
fn relative_path_arguments_reach_the_app_absolute() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _handle) = serve(dir.path(), FakeApp::default());
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    // The child reports its working folder resolved, which on macOS is not the temporary folder's own spelling.
    #[cfg(unix)]
    let work = work.canonicalize().unwrap();
    for args in [vec!["library", "export-rekordbox", "out.xml"], vec!["render", TRACK, "-o", "mix.wav"]] {
        let run = command(dir.path()).current_dir(&work).arg("--json").args(&args).output().unwrap();
        assert!(run.status.success(), "{args:?}: {}", String::from_utf8_lossy(&run.stdout));
    }
    let calls = app.calls.lock().unwrap();
    let paths: Vec<&str> = calls.iter().filter_map(|(_, p)| p["path"].as_str()).collect();
    let expected = [work.join("out.xml"), work.join("mix.wav")];
    assert_eq!(paths, expected.iter().map(|p| p.to_str().unwrap()).collect::<Vec<_>>());
}

#[test]
fn attached_file_arguments_go_through_the_app_not_the_library_file() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _handle) = serve(dir.path(), FakeApp { booth: true, ..FakeApp::default() });
    let file = kicks(&dir.path().join("new.wav"), 120.0, 2.0, 220.0);
    let analysed = mint_json(dir.path(), &["analyze", text(&file)]);
    assert_eq!((analysed.code, analysed.json()["error"]["code"].clone()), (1, json!("refused_live")), "{}", analysed.stdout);
    let calls: Vec<String> = app.calls.lock().unwrap().iter().map(|(id, _)| id.clone()).collect();
    assert_eq!(calls, ["track.add"], "the file is added by the app, under its rules");
    assert!(!dir.path().join("library").exists(), "the CLI opened the app's library itself");
}

#[test]
fn headless_beside_an_app_that_refuses_the_hello_keeps_booth_rules() {
    let dir = tempfile::tempdir().unwrap();
    let (_app, _handle) = serve(dir.path(), FakeApp::default());
    let hello = Hello { kind: ClientKind::Cli, name: "holder".into(), allow_write: None, allow_live: false, grants: None };
    let held: Vec<_> = (0..8).map(|_| attach(dir.path(), &hello).unwrap()).collect();
    let file = kicks(&dir.path().join("k.wav"), 120.0, 2.0, 220.0);
    let analysed = mint_json(dir.path(), &["--headless", "analyze", text(&file)]);
    assert_eq!(analysed.json()["error"]["code"], json!("refused_live"), "an app that refused us may be performing: {}", analysed.stdout);
    drop(held);
}

#[test]
fn engine_commands_print_no_acknowledgement_and_one_of_errors_name_the_forms() {
    let dir = tempfile::tempdir().unwrap();
    let (_app, _handle) = serve(dir.path(), FakeApp::default());
    let set = mint(dir.path(), &["run", "-c", r#"deck.hotcue.set {"deck":1,"index":1}"#]);
    assert_eq!((set.code, set.stdout.as_str()), (0, ""), "{}", set.stderr);
    let json = mint_json(dir.path(), &["run", "-c", r#"deck.hotcue.set {"deck":1,"index":1}"#]);
    assert_eq!(json.result(), json!({"applied_frame": 512}));

    let wrong = mint(dir.path(), &["run", "-c", r#"deck.hotcue.set {"deck":1,"index":1,"position":10.0}"#]);
    assert_eq!(wrong.code, 2, "{}", wrong.stderr);
    assert!(wrong.stderr.contains("/position") && wrong.stderr.contains("{frame: integer}, {beat: number}, {ms: number}"), "{}", wrong.stderr);
}
