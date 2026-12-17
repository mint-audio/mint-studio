use std::fs;
use std::path::{Path, PathBuf};

use mint_studio_hardware::catalog::Catalog;
use mint_studio_hardware::learn::{add_input, fork, replace_input, save_user_copy, AddOutcome};
use mint_studio_hardware::Mapping;
use serde_json::{json, Value};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> Catalog {
    let text = fs::read_to_string(root().join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap();
    Catalog::from_json(&text).unwrap()
}

fn valid(name: &str) -> String {
    fs::read_to_string(root().join(format!("schemas/fixtures/mapping/valid/{name}.json"))).unwrap()
}

fn errors_of(doc: &Value) -> Vec<(String, String)> {
    match Mapping::load(&doc.to_string(), &catalog()) {
        Ok(_) => Vec::new(),
        Err(e) => e.into_iter().map(|e| (e.pointer, e.reason)).collect(),
    }
}

#[test]
fn catalog_expands_placeholders() {
    let c = catalog();
    assert_eq!(c.paths().count(), 636);
    assert!(c.get("deck.2.hotcue.16.trigger").is_some());
    assert!(c.get("deck.5.play").is_none());
}

#[test]
fn valid_fixtures_load_and_shipped_mappings_are_identical() {
    for name in ["generic-2ch", "virtual-controller"] {
        Mapping::load(&valid(name), &catalog()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let shipped = fs::read_to_string(root().join(format!("mappings/{name}.json"))).unwrap();
        assert_eq!(shipped, valid(name), "mappings/{name}.json drifted from the fixture");
    }
}

#[test]
fn every_invalid_fixture_is_rejected_with_pointers() {
    let dir = root().join("schemas/fixtures/mapping/invalid");
    let mut seen = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        seen += 1;
        let errors = Mapping::load(&fs::read_to_string(&path).unwrap(), &catalog()).expect_err(&format!("{path:?} must be rejected"));
        assert!(!errors.is_empty());
    }
    assert!(seen >= 23, "only {seen} invalid fixtures found");
}

fn base() -> Value {
    serde_json::from_str(&valid("virtual-controller")).unwrap()
}

#[test]
fn overlapping_and_duplicate_bindings_are_rejected() {
    let mut doc = base();
    doc["inputs"].as_array_mut().unwrap().push(json!({"on": "midi:note:ch1:0x00", "control": "deck.1.cue"}));
    let errors = errors_of(&doc);
    assert!(errors.iter().any(|(p, _)| p.starts_with("/inputs/")), "{errors:?}");

    let mut doc = base();
    doc["inputs"].as_array_mut().unwrap().push(json!({"on": "midi:note:ch*:0x00", "control": "deck.1.cue"}));
    assert!(!errors_of(&doc).is_empty(), "any-channel overlaps a concrete channel");

    let mut doc = base();
    let layers = doc["layers"].as_array_mut().unwrap();
    layers[1]["id"] = json!("shift-1");
    assert!(errors_of(&doc).iter().any(|(p, _)| p.starts_with("/layers/")));
}

#[test]
fn cc14_reserves_the_lsb_controller() {
    let mut doc = base();
    doc["inputs"].as_array_mut().unwrap().push(json!({"on": "midi:cc:ch1:0x20", "control": "deck.1.cue"}));
    assert!(!errors_of(&doc).is_empty());
}

#[test]
fn unknown_and_unwritable_paths_are_rejected() {
    let mut doc = base();
    doc["inputs"][0]["control"] = json!("deck.9.play");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/0/control"));

    let mut doc = base();
    doc["inputs"][0]["control"] = json!("deck.1.level");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/0/control"));

    let mut doc = base();
    doc["outputs"][0]["state"] = json!("deck.9.play");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/outputs/0/state"));
}

#[test]
fn duplicate_json_keys_are_rejected() {
    let text = valid("generic-2ch").replacen("\"schema\": 1,", "\"schema\": 1, \"schema\": 1,", 1);
    let errors = Mapping::load(&text, &catalog()).unwrap_err();
    assert!(errors.iter().any(|e| e.reason.contains("duplicate")), "{errors:?}");
}

#[test]
fn modifier_cannot_also_be_an_input() {
    let mut doc = base();
    doc["inputs"].as_array_mut().unwrap().push(json!({"on": "midi:note:ch1:0x7F", "control": "deck.1.cue"}));
    assert!(!errors_of(&doc).is_empty());
}

#[test]
fn learn_adds_detects_conflicts_and_saves_atomically() {
    let c = catalog();
    let mut doc = base();
    fork(&mut doc, "org.mint.mapping.mine");
    let entry = json!({"on": "midi:note:ch1:0x60", "control": "deck.1.hotcue.5.trigger"});
    assert_eq!(add_input(&mut doc, None, entry).unwrap(), AddOutcome::Added);

    let clash = json!({"on": "midi:note:ch1:0x60", "control": "deck.1.hotcue.6.trigger"});
    let AddOutcome::Conflict { pointer } = add_input(&mut doc, None, clash.clone()).unwrap() else { panic!("expected a conflict") };
    replace_input(&mut doc, &pointer, clash).unwrap();

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("learn-save");
    let _ = fs::remove_dir_all(&dir);
    let path = save_user_copy(&dir, &doc, &c).unwrap();
    assert_eq!(path.file_name().unwrap(), "org.mint.mapping.mine.json");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temp file left behind");
    Mapping::load(&fs::read_to_string(&path).unwrap(), &c).unwrap();

    let mut broken = doc.clone();
    broken["inputs"][0]["control"] = json!("deck.9.play");
    assert!(save_user_copy(&dir, &broken, &c).is_err());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn ranges_and_centres_are_checked() {
    let mut doc = base();
    doc["inputs"][6]["scale"]["range"] = json!([1.5, 0]);
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/6/scale/range"));

    let mut doc = base();
    doc["inputs"][6]["scale"]["center"] = json!(2.0);
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/6/scale/center"));

    let mut doc = base();
    doc["inputs"][6]["scale"]["center"] = json!(0.5);
    assert!(errors_of(&doc).is_empty());
}

#[test]
fn mapping_ids_fit_an_engine_subscription_id() {
    let mut doc = base();
    doc["id"] = json!("org.mint.mapping.aaaaaaaaaaaaaaaaaaaaaaaa");
    assert!(!errors_of(&doc).is_empty(), "41 characters is too long");
    doc["id"] = json!("org.mint.mapping.aaaaaaaaaaaaaaaaaaaaaaa");
    assert!(errors_of(&doc).is_empty());
}
