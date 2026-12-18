//! The executor over the shell's backend with a temp library and no engine: undo and redo of library commands, scripts
//! that roll back, forwarding to the UI's runner and `app.inspect` against its schema.
use std::sync::mpsc::Receiver;

use mint_studio_analysis::ModelSet;
use mint_studio_library::CrateTree;
use mint_studio_plugin_host::keychain::MemoryKeychain;
use mint_studio_stems::provision::DataDirs;

use super::*;
use crate::automix::Automix;
use crate::library_service::{self, Deps};
use crate::plugins::{node_runtime, PluginPaths};
use crate::prep::PrepContext;

struct Fixture {
    control: ControlService,
    library: Library,
    requests: Receiver<Value>,
    _runtime: tokio::runtime::Runtime,
}

fn fixture(name: &str) -> Fixture {
    let root = crate::testutil::scratch_dir(name);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let paths = PluginPaths { data_root: root.join("plugin-data"), state_file: root.join("plugins.json"), audio_cache: root.join("audio") };
    let plugins = Arc::new(PluginService::with_keychain(paths, node_runtime(None), Arc::new(MemoryKeychain::default())).unwrap());
    let opened = library_service::open(&root.join("library"));
    let library = opened.as_ref().unwrap().clone();
    let analysis = Arc::new(AnalysisService::start(&root.join("cache"), ModelSet::none(), 1, Some(library.clone()), Arc::new(|_| {})));
    let deps = Deps { plugins: plugins.clone(), analysis: analysis.clone(), cache_dir: root.join("cache"), models_dir: root.join("models"), runtime: runtime.handle().clone() };
    let service = Arc::new(LibraryService::new(opened, root.join("library"), deps, Arc::new(|_| {})));
    let dirs = DataDirs::under(&root);
    let splitter = Arc::new(Splitter::new(PrepContext { cache_dir: dirs.cache.clone(), models_dir: dirs.models.clone(), runtime_dir: dirs.runtime.clone() }));
    let setup = Arc::new(SetupService::new(dirs, root.join("stem-sources.json"), splitter.clone(), Arc::new(|_| {})));
    let live = Live::default();
    let sample_rate = Arc::new(Mutex::new(48_000));
    let suggester = Arc::new(Suggester::new(service.clone(), analysis.clone(), root.join("cache"), live.clone(), Automix::default(), sample_rate.clone()));
    let services = Services { library: service, analysis, plugins, splitter, setup, suggester, live, cache_dir: root.join("cache"), sample_rate };
    let (sender, requests) = channel();
    let sender = Mutex::new(sender);
    let control = ControlService::new(services, Arc::new(move |request| sender.lock().unwrap().send(request).unwrap()), root.join("data"), "0.1.0-test");
    Fixture { control, library, requests, _runtime: runtime }
}

fn run(fixture: &Fixture, command: &str, params: Value) -> Value {
    fixture.control.run_for_ui(Request::new(command, params))
}

fn crate_names(library: &Library) -> Vec<String> {
    let CrateTree { nodes, .. } = library.crates_tree().unwrap();
    nodes.into_iter().map(|n| n.name).collect()
}

#[test]
fn library_commands_undo_and_redo() {
    let f = fixture("control-undo");
    let created = run(&f, "crate.create", json!({"name": "Warm-up", "kind": "crate"}));
    assert_eq!(created["ok"], true, "{created}");
    assert_eq!(created["undo"], true);
    let uid = created["result"]["uid"].as_str().unwrap().to_owned();
    let renamed = run(&f, "crate.rename", json!({"uid": uid, "name": "Peak time"}));
    assert_eq!(renamed["ok"], true, "{renamed}");
    assert_eq!(crate_names(&f.library), ["Peak time"]);

    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    assert_eq!(crate_names(&f.library), ["Warm-up"]);
    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    assert!(crate_names(&f.library).is_empty());
    assert_eq!(run(&f, "app.undo", json!({}))["error"]["code"], "nothing_to_undo");

    assert_eq!(run(&f, "app.redo", json!({}))["ok"], true);
    assert_eq!(crate_names(&f.library), ["Warm-up"]);
}

#[test]
fn tag_updates_are_restored_by_undo() {
    let f = fixture("control-tags");
    let category = run(&f, "library.tag.category.create", json!({"name": "Mood"}));
    let category = category["result"]["uid"].as_str().unwrap().to_owned();
    let tag = run(&f, "library.tag.create", json!({"category": category, "name": "Dark"}));
    let tag = tag["result"]["uid"].as_str().unwrap().to_owned();
    assert_eq!(run(&f, "library.tag.update", json!({"uid": tag, "name": "Moody"}))["ok"], true);
    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    let names: Vec<String> = f.library.tags_catalog().unwrap().categories.into_iter().flat_map(|c| c.tags).map(|t| t.name).collect();
    assert_eq!(names, ["Dark"]);
}

#[test]
fn a_failing_script_line_rolls_the_whole_script_back() {
    let f = fixture("control-script");
    let script = json!({"requests": [
        {"command": "crate.create", "params": {"name": "Openers", "kind": "crate"}},
        {"command": "crate.rename", "params": {"uid": "01JAAAAAAAAAAAAAAAAAAAAAAA", "name": "Nowhere"}},
    ]});
    let ran = run(&f, "app.script", script);
    assert_eq!(ran["error"]["code"], "script_rolled_back", "{ran}");
    assert_eq!(ran["error"]["line"], 2);
    assert!(crate_names(&f.library).is_empty(), "the first line was rolled back");

    let script = json!({"requests": [
        {"command": "crate.create", "params": {"name": "Openers", "kind": "crate"}},
        {"command": "crate.create", "params": {"name": "Closers", "kind": "crate"}},
    ]});
    let ran = run(&f, "app.script", script);
    assert_eq!(ran["ok"], true, "{ran}");
    assert_eq!(crate_names(&f.library).len(), 2);
    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    assert!(crate_names(&f.library).is_empty(), "one undo entry for the script");
}

#[test]
fn commands_the_ui_owns_are_forwarded_and_answered() {
    let f = fixture("control-forward");
    let answered = std::thread::scope(|scope| {
        let ran = scope.spawn(|| f.control.run_for_ui(Request::new("view.browse.up", json!({}))));
        let forwarded = f.requests.recv_timeout(Duration::from_secs(5)).expect("the request reaches the UI");
        assert_eq!(forwarded["request"]["command"], "view.browse.up");
        let token = forwarded["token"].as_u64().unwrap();
        assert!(f.control.answer(token, json!({"ok": true, "command": "view.browse.up", "result": null})));
        ran.join().unwrap()
    });
    assert_eq!(answered["ok"], true, "{answered}");

    let refused = std::thread::scope(|scope| {
        let ran = scope.spawn(|| f.control.run_for_ui(Request::new("view.browse.up", json!({}))));
        let token = f.requests.recv_timeout(Duration::from_secs(5)).unwrap()["token"].as_u64().unwrap();
        f.control.answer(token, json!({"ok": false, "error": {"code": "failed", "message": "Nothing on screen", "domain": "app", "domain_code": "not_shown"}}));
        ran.join().unwrap()
    });
    assert_eq!(refused["error"]["code"], "failed");
    assert_eq!(refused["error"]["domain_code"], "not_shown");
    assert!(!f.control.answer(999, json!({"ok": true})), "nothing waits for an unknown token");
}

#[test]
fn inspect_answers_the_contract_without_an_engine() {
    let f = fixture("control-inspect");
    let inspected = run(&f, "app.inspect", json!({}));
    assert_eq!(inspected["ok"], true, "{inspected}");
    assert_eq!(inspected["result"]["library"]["tracks"], 0);
    assert_eq!(inspected["result"]["workspace"], "studio");
    f.control.set_workspace(Workspace::Booth);
    assert_eq!(run(&f, "app.inspect", json!({"parts": ["workspace"]}))["result"]["workspace"], "booth");
}

#[test]
fn paths_outside_the_ui_s_choices_are_refused() {
    let f = fixture("control-paths");
    let ran = run(&f, "track.relocate", json!({"uid": "01JAAAAAAAAAAAAAAAAAAAAAAA", "path": "/etc/hostname"}));
    assert_eq!(ran["error"]["code"], "refused_path", "{ran}");
}
