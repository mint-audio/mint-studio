use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use mint_studio_hardware::catalog::Catalog;
use mint_studio_hardware::learn::{add_input, fork, replace_input, save_user_copy, AddOutcome};
use mint_studio_hardware::Mapping;
use regex::Regex;
use serde_json::{json, Value};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Built once: it compiles the command registry's schemas.
fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let text = fs::read_to_string(root().join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap();
        Catalog::from_json(&text).unwrap()
    })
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

/// Entry and concrete path counts worked out from the catalog file itself (each entry contributes the
/// product of its placeholders' sizes), so the test follows the engine catalog as it grows.
fn catalog_counts() -> (usize, usize) {
    let text = fs::read_to_string(root().join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    let size = |name: &str| {
        let p = &doc["placeholders"][name];
        match p["values"].as_array() {
            Some(values) => values.len(),
            None => (p["max"].as_u64().unwrap() - p["min"].as_u64().unwrap() + 1) as usize,
        }
    };
    let placeholder = Regex::new(r"\{(\w+)\}").unwrap();
    let controls = doc["controls"].as_array().unwrap();
    let paths = controls.iter().map(|c| placeholder.captures_iter(c["path"].as_str().unwrap()).map(|m| size(&m[1])).product::<usize>()).sum();
    (controls.len(), paths)
}

#[test]
fn catalog_expands_placeholders() {
    let c = catalog();
    let (entries, paths) = catalog_counts();
    assert!(entries >= 84 && paths >= 961, "the catalog lost entries: {entries} entries, {paths} paths");
    assert_eq!((c.entry_count(), c.paths().count()), (entries, paths));
    assert!(c.get("deck.2.hotcue.16.trigger").is_some());
    assert!(c.get("clip.8.8.state").is_some());
    assert!(c.get("deck.5.play").is_none());
}

#[test]
fn schema_path_patterns_agree_with_the_catalog() {
    let schema: Value = serde_json::from_str(&fs::read_to_string(root().join("schemas/mapping.schema.json")).unwrap()).unwrap();
    let pattern = |name: &str| Regex::new(schema["$defs"][name]["pattern"].as_str().unwrap()).unwrap();
    let (writable, readable) = (pattern("writableControl"), pattern("readableControl"));
    let c = catalog();
    for path in c.paths() {
        let access = c.get(path).unwrap().access;
        assert_eq!(writable.is_match(path), access.writable(), "{path}: writable pattern disagrees with {access:?}");
        assert_eq!(readable.is_match(path), access.readable(), "{path}: readable pattern disagrees with {access:?}");
        let alias = path.strip_prefix("deck.1.").map(|rest| format!("deck.focused.{rest}"));
        let view = ["clip.", "row.", "column."].iter().find(|p| path.starts_with(*p)).map(|p| path.replacen(p, &format!("{p}view."), 1));
        for alias in alias.into_iter().chain(view) {
            assert_eq!(writable.is_match(&alias), access.writable(), "{alias}");
            assert_eq!(readable.is_match(&alias), access.readable(), "{alias}");
        }
    }
    for path in ["deck.5.play", "clip.9.1.launch", "mapping.deck.focused.focused", "deck.focused.focused.play"] {
        assert!(!writable.is_match(path) && !readable.is_match(path), "{path}");
    }
}

#[test]
fn valid_fixtures_load_and_shipped_mappings_are_identical() {
    for name in ["generic-2ch", "virtual-controller", "example-pads-1-1", "launchpad-mini-mk3"] {
        Mapping::load(&valid(name), &catalog()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
    for name in ["generic-2ch", "virtual-controller"] {
        let shipped = fs::read_to_string(root().join(format!("mappings/{name}.json"))).unwrap();
        assert_eq!(shipped, valid(name), "mappings/{name}.json drifted from the fixture");
    }
    assert!(!root().join("mappings/launchpad-mini-mk3.json").exists(), "the Launchpad mapping ships only after it ran on a unit");
}

#[test]
fn a_1_0_file_loads_unchanged_and_refuses_1_1_paths() {
    let generic = Mapping::load(&valid("generic-2ch"), &catalog()).unwrap();
    assert!(!generic.v1_1);
    let mut doc: Value = serde_json::from_str(&valid("generic-2ch")).unwrap();
    doc["inputs"][0]["control"] = json!("deck.focused.play");
    let errors = errors_of(&doc);
    assert!(errors.iter().any(|(p, r)| p == "/inputs/0/control" && r.contains("1.1")), "{errors:?}");
    doc["schema"] = json!(1.1);
    let errors = errors_of(&doc);
    assert!(errors.iter().any(|(p, r)| p == "/inputs/0/control" && r.contains("focus")), "1.1 still needs focus: {errors:?}");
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
    assert!(seen >= 54, "only {seen} invalid fixtures found");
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

fn pads() -> Value {
    serde_json::from_str(&valid("example-pads-1-1")).unwrap()
}

#[test]
fn when_variants_must_be_disjoint_on_one_deck() {
    let mut doc = pads();
    doc["inputs"][1]["when"] = json!({"padMode": ["loop", "hotcue"]});
    assert!(errors_of(&doc).iter().any(|(p, r)| p == "/inputs/1/on" && r.contains("disjoint")), "overlapping modes");
    let mut doc = pads();
    doc["inputs"][1]["when"] = json!({"deck": 1, "padMode": "loop"});
    assert!(!errors_of(&doc).is_empty(), "different deck selectors");
    let mut doc = pads();
    doc["inputs"][1].as_object_mut().unwrap().remove("when");
    assert!(!errors_of(&doc).is_empty(), "with and without when");
    let mut doc = pads();
    doc["inputs"][0]["when"] = json!({"deck": 3, "padMode": "hotcue"});
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/0/when/deck"));
    let mut doc = pads();
    doc["inputs"][0]["when"] = json!({"padMode": "roll"});
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/0/when/padMode"), "roll is not offered");
    let mut doc = pads();
    doc["outputs"][6]["when"] = json!({"padMode": "grid"});
    assert!(errors_of(&doc).iter().any(|(p, _)| p.starts_with("/outputs/") && p.ends_with("/to")), "two live outputs on one to");
}

#[test]
fn commands_are_checked_against_the_registry() {
    let input = |doc: &mut Value, entry: Value| doc["inputs"].as_array_mut().unwrap().push(entry);
    let check = |entry: Value, pointer: &str| {
        let mut doc = pads();
        input(&mut doc, entry.clone());
        let errors = errors_of(&doc);
        assert!(errors.iter().any(|(p, _)| p.starts_with(pointer)), "{entry} should fail at {pointer}: {errors:?}");
    };
    let at = pads()["inputs"].as_array().unwrap().len();
    check(json!({"on": "midi:note:ch2:0x01", "command": "deck.nothing"}), &format!("/inputs/{at}/command"));
    check(json!({"on": "midi:note:ch2:0x01", "command": "library.scan"}), &format!("/inputs/{at}/command"));
    check(json!({"on": "midi:note:ch2:0x01", "command": "deck.load_selected", "params": {"deck": 7}}), &format!("/inputs/{at}/params/deck"));
    check(json!({"on": "midi:note:ch2:0x01", "command": "deck.loop.roll", "params": {"deck": 1, "beats": 1, "action": "press"}}), &format!("/inputs/{at}/params/action"));
    check(json!({"on": "midi:note:ch2:0x01", "command": "deck.loop.roll", "params": {"deck": 1}}), &format!("/inputs/{at}/params"));
    check(json!({"on": "midi:cc:ch2:0x01", "command": "view.browse.scroll", "mode": "relative-twos", "delta": {"param": "speed"}}), &format!("/inputs/{at}/delta/param"));
    check(json!({"on": "midi:cc:ch2:0x01", "command": "view.browse.scroll", "mode": "relative-twos", "params": {"rows": 1}, "delta": {"param": "rows"}}), &format!("/inputs/{at}/params/rows"));
    check(json!({"on": "midi:cc:ch2:0x01", "command": "deck.loop.roll", "mode": "relative-twos", "params": {"deck": 1}, "delta": {"param": "beats"}}), &format!("/inputs/{at}/delta"));

    let mut doc = pads();
    doc.as_object_mut().unwrap().remove("focus");
    let errors = errors_of(&doc);
    assert!(errors.iter().any(|(p, r)| p.ends_with("/params/deck") && r.contains("focus")), "{errors:?}");
}

#[test]
fn colours_are_checked_against_palettes_and_messages() {
    let mut doc = pads();
    doc["outputs"][6]["color"]["map"]["true"] = json!("purple");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/outputs/6/color/map/true"));
    let mut doc = pads();
    doc["outputs"][6]["to"] = json!("midi:note-on:ch1:0x10");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/outputs/6/color/palette"), "rgb needs rr gg bb");
    let mut doc = pads();
    doc["outputs"][19]["to"] = json!("midi:sysex:F0 7D 10 31 F7");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/outputs/19/color/palette"), "index needs a value byte");
    let mut doc = pads();
    doc["outputs"][7]["color"]["map"] = json!({"queued": "green"});
    doc["outputs"][7]["color"].as_object_mut().unwrap().remove("otherwise");
    assert!(errors_of(&doc).iter().any(|(p, r)| p == "/outputs/7/color/map" && r.contains("no key")));
    let mut doc = pads();
    doc["outputs"][7]["color"]["map"]["sleeping"] = json!("green");
    assert!(errors_of(&doc).iter().any(|(p, r)| p == "/outputs/7/color/map" && r.contains("sleeping")));
    let mut doc = pads();
    doc["outputs"][21]["state"] = json!("deck.focused.bpm");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/outputs/21/color"), "color on a float state");
}

#[test]
fn pad_buttons_on_numeric_targets_need_values_and_velocity_needs_a_float() {
    let mut doc = pads();
    doc["inputs"][1].as_object_mut().unwrap().remove("value");
    assert!(errors_of(&doc).iter().any(|(p, r)| p == "/inputs/1/on" && r.contains("value")), "a pad on loop.beats needs a value");
    let mut doc = pads();
    doc["inputs"][1]["releaseValue"] = json!(0);
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/1/releaseValue"), "releaseValue needs momentary");
    let mut doc = pads();
    doc["inputs"][5]["velocity"]["control"] = json!("row.view.1.mute");
    assert!(errors_of(&doc).iter().any(|(p, _)| p == "/inputs/5/velocity/control"));
    let mut doc = pads();
    doc["inputs"][5]["control"] = json!("clip.view.3.1.launch");
    assert!(errors_of(&doc).iter().any(|(p, r)| p == "/inputs/5/control" && r.contains("grid view")), "row 3 is outside a 2 x 4 view");
}

#[test]
fn jog_touch_loads_with_one_warning() {
    let mut doc: Value = serde_json::from_str(&valid("generic-2ch")).unwrap();
    let inputs = doc["inputs"].as_array_mut().unwrap();
    inputs.push(json!({"on": "midi:note:ch3:0x01", "control": "deck.1.jog.touch"}));
    inputs.push(json!({"on": "midi:note:ch3:0x02", "control": "deck.2.jog.touch"}));
    let mapping = Mapping::load(&doc.to_string(), &catalog()).unwrap();
    assert_eq!(mapping.warnings.len(), 1, "{:?}", mapping.warnings);
}

#[test]
fn learn_keeps_when_variants_and_promotes_to_1_1() {
    let mut doc: Value = serde_json::from_str(&valid("generic-2ch")).unwrap();
    doc["focus"] = json!({"decks": [1, 2]});
    doc["padModes"] = json!({"decks": [1, 2], "modes": ["hotcue", "loop"]});
    let a = json!({"on": "midi:note:ch3:0x40", "control": "deck.focused.hotcue.1.trigger", "when": {"padMode": "hotcue"}});
    let b = json!({"on": "midi:note:ch3:0x40", "control": "deck.focused.loop.beats", "value": 4, "button": "press", "when": {"padMode": "loop"}});
    assert_eq!(add_input(&mut doc, None, a).unwrap(), AddOutcome::Added);
    assert_eq!(doc["schema"], json!(1.1));
    assert_eq!(add_input(&mut doc, None, b.clone()).unwrap(), AddOutcome::Added, "a disjoint when variant is no conflict");
    assert!(matches!(add_input(&mut doc, None, b).unwrap(), AddOutcome::Conflict { .. }));
    Mapping::load(&doc.to_string(), &catalog()).unwrap();
}

#[test]
fn a_1_0_file_may_drive_one_message_from_several_outputs() {
    let mut doc: Value = serde_json::from_str(&valid("generic-2ch")).unwrap();
    let shared = json!({"state": "deck.1.cue", "to": "midi:note-on:ch1:0x0B", "values": {"true": 127, "false": 0}});
    doc["outputs"].as_array_mut().unwrap().push(shared);
    assert_eq!(errors_of(&doc), Vec::new(), "1.0 accepted outputs sharing a to");
    doc["schema"] = json!(1.1);
    assert_eq!(errors_of(&doc), Vec::new(), "the same file is a valid 1.1 file");
    doc["padModes"] = json!({"decks": [1, 2], "modes": ["hotcue", "loop"]});
    doc["outputs"][0]["when"] = json!({"deck": 1, "padMode": "hotcue"});
    let last = doc["outputs"].as_array().unwrap().len() - 1;
    let errors = errors_of(&doc);
    assert!(errors.iter().any(|(p, r)| *p == format!("/outputs/{last}/to") && r.contains("disjoint")), "mixing with and without when: {errors:?}");
}

#[test]
fn learn_replacing_with_a_1_1_entry_promotes_the_copy() {
    let c = catalog();
    let mut doc: Value = serde_json::from_str(&valid("generic-2ch")).unwrap();
    fork(&mut doc, "org.mint.mapping.mine-undo");
    let undo = json!({"on": "midi:note:ch1:0x0B", "command": "app.undo"});
    let AddOutcome::Conflict { pointer } = add_input(&mut doc, None, undo.clone()).unwrap() else { panic!("0x0B is bound to play") };
    assert_eq!(doc["schema"], json!(1), "a conflict changes nothing");
    replace_input(&mut doc, &pointer, undo).unwrap();
    assert_eq!(doc["schema"], json!(1.1));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("learn-replace-1-1");
    let _ = fs::remove_dir_all(&dir);
    let path = save_user_copy(&dir, &doc, &c).unwrap();
    assert!(Mapping::load(&fs::read_to_string(&path).unwrap(), &c).unwrap().v1_1);
}
