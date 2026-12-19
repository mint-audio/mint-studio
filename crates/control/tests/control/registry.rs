use std::fs;
use std::path::PathBuf;

use mint_studio_control::{bundle, compile, contract_schema, ErrorCode, Modifier, Registry, Scope, Workspace};
use serde_json::{json, Value};

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

#[test]
fn shipped_registry_loads_and_is_the_fixture() {
    let registry = Registry::shipped();
    let fixture: Value = serde_json::from_str(&fs::read_to_string(schemas_dir().join("fixtures/control-registry/valid/registry.json")).unwrap()).unwrap();
    assert_eq!(registry.revision() as u64, fixture["revision"].as_u64().unwrap());
    let ids: Vec<&str> = registry.commands().iter().map(|c| c.id.as_str()).collect();
    let fixture_ids: Vec<&str> = fixture["commands"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, fixture_ids);
}

#[test]
fn every_control_fixture_matches_its_schema() {
    let fixtures = schemas_dir().join("fixtures");
    let mut checked = 0;
    for entry in fs::read_dir(&fixtures).unwrap() {
        let dir = entry.unwrap().path();
        let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
        if !name.starts_with("control-") {
            continue;
        }
        let validator = compile(contract_schema(&format!("{name}.schema.json"))).unwrap();
        for (kind, expect_valid) in [("valid", true), ("invalid", false)] {
            for file in fs::read_dir(dir.join(kind)).unwrap() {
                let file = file.unwrap().path();
                let value: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
                assert_eq!(validator.is_valid(&value), expect_valid, "{}", file.display());
                checked += 1;
            }
        }
    }
    assert!(checked >= 50, "only {checked} control fixtures found");
}

#[test]
fn registry_fixtures_load_or_fail_like_the_schema_says() {
    let dir = schemas_dir().join("fixtures/control-registry");
    assert!(Registry::load(&fs::read_to_string(dir.join("valid/minimal.json")).unwrap()).is_ok());
    for file in ["invalid/empty.json", "invalid/no-revision.json", "invalid/pad-key-outside-block.json"] {
        assert!(Registry::load(&fs::read_to_string(dir.join(file)).unwrap()).is_err(), "{file}");
    }
}

fn minimal_with(commands: Value) -> String {
    json!({"schema_version": 1, "revision": 1, "commands": commands}).to_string()
}

fn command(id: &str, shortcuts: Value) -> Value {
    json!({
        "id": id, "label": "Test", "scope": "app", "effect": "write", "undoable": false, "headless": false, "heavy": false,
        "stops_music": false, "workspaces": ["studio"], "params": {"type": "object", "additionalProperties": false},
        "calls": ["app:test"], "shortcuts": shortcuts, "since": 1
    })
}

#[test]
fn load_rejects_what_the_schema_cannot_state() {
    let key = json!([{"code": "KeyJ", "key": "Ctrl J", "mods": ["primary"]}]);
    let duplicate_id = minimal_with(json!([command("view.one", key.clone()), command("view.one", json!([{"code": "KeyU", "key": "U"}]))]));
    assert!(Registry::load(&duplicate_id).unwrap_err().0.contains("duplicate id"));
    let duplicate_key = minimal_with(json!([command("view.one", key.clone()), command("view.two", key)]));
    assert!(Registry::load(&duplicate_key).unwrap_err().0.contains("bound twice"));
    let mut late = command("view.one", json!([{"code": "KeyU", "key": "U"}]));
    late["since"] = json!(2);
    assert!(Registry::load(&minimal_with(json!([late]))).unwrap_err().0.contains("since revision"));
    let mut dangling = command("view.one", json!([{"code": "KeyU", "key": "U"}]));
    dangling["params"] = json!({"type": "object", "additionalProperties": false, "properties": {"x": {"$ref": "https://mint-studio.dev/schemas/nothing.schema.json"}}});
    assert!(Registry::load(&minimal_with(json!([dangling]))).is_err());
    let mut bad_binding = command("view.one", json!([{"code": "KeyU", "key": "U", "params": {"nope": 1}}]));
    bad_binding["params"] = json!({"type": "object", "additionalProperties": false, "properties": {"x": {"type": "integer"}}});
    assert!(Registry::load(&minimal_with(json!([bad_binding]))).unwrap_err().0.contains("do not fit"));
}

#[test]
fn typed_lookup_keeps_param_order_and_flags() {
    let registry = Registry::shipped();
    let tempo = registry.get("deck.tempo").unwrap();
    assert_eq!(tempo.scope, Scope::Engine);
    assert_eq!(tempo.params.order, ["deck", "bpm", "ratio", "ramp"]);
    assert_eq!(tempo.params.required(), ["deck"]);
    assert_eq!(tempo.params.one_of(), ["bpm", "ratio"]);
    let scan = registry.get("library.scan").unwrap();
    assert!(scan.job && scan.heavy && scan.headless && scan.studio_only());
    assert_eq!(registry.get("deck.cue").unwrap().workspaces, [Workspace::Studio, Workspace::Booth]);
    assert!(registry.get("deck.flip").is_none());
    let hits = registry.list(&mint_studio_control::Filter { namespace: Some("crate"), text: Some("SMART") });
    assert_eq!(hits.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["crate.create_smart", "crate.rules"]);
}

#[test]
fn params_are_validated_per_command() {
    let registry = Registry::shipped();
    assert!(registry.validate_params("deck.tempo", &json!({"deck": 1, "bpm": 124.0})).is_ok());
    let both = registry.validate_params("deck.tempo", &json!({"deck": 1, "bpm": 124.0, "ratio": 1.0})).unwrap_err();
    assert_eq!(both.code, ErrorCode::InvalidParams);
    let rating = registry.validate_params("track.rate", &json!({"uids": ["01HZX3K9Q2V7M4T8B6N5C1D0E1"], "rating": 9})).unwrap_err();
    assert_eq!(rating.param.as_deref(), Some("/rating"));
    let extra = registry.validate_params("app.version", &json!({"x": 1})).unwrap_err();
    assert_eq!(extra.code, ErrorCode::InvalidParams);
    assert_eq!(registry.validate_params("deck.flip", &json!({})).unwrap_err().code, ErrorCode::UnknownCommand);
    assert!(registry.validate_params("library.search", &json!({"query": {"text": "fictional", "limit": 20}})).is_ok());
}

#[test]
fn decks_three_and_four_are_the_deck_one_and_two_keys_with_shift() {
    let registry = Registry::shipped();
    let mut layered = 0;
    for spec in registry.commands().iter().filter(|c| c.namespace() == "deck" && c.id != "deck.load_selected") {
        for base in spec.shortcuts.iter().filter(|s| s.mods.is_empty()) {
            let params = base.params.as_ref().unwrap();
            let deck = params["deck"].as_u64().unwrap();
            let mut expected = params.clone();
            expected["deck"] = json!(deck + 2);
            let shifted = spec.shortcuts.iter().find(|s| s.code == base.code && s.mods == [Modifier::Shift]);
            if spec.id == "deck.loop.toggle" && base.code == "Slash" {
                // Shift / is the help sheet's `?`.
                assert!(shifted.is_none());
                assert_eq!(registry.get("view.help").unwrap().shortcuts[0].code, "Slash");
                continue;
            }
            let shifted = shifted.unwrap_or_else(|| panic!("{} {} has no Shift key for deck {}", spec.id, base.key, deck + 2));
            assert_eq!(shifted.params.as_ref(), Some(&expected), "{} Shift {}", spec.id, base.key);
            assert_eq!(shifted.key, format!("Shift {}", base.key));
            layered += 1;
        }
    }
    assert_eq!(layered, 23);
}

#[test]
fn waveform_zoom_keys_step_and_browse_has_keys() {
    let registry = Registry::shipped();
    let zoom = registry.get("view.waveform.zoom").unwrap();
    let steps: Vec<_> = zoom.shortcuts.iter().map(|s| (s.code.as_str(), s.params.clone().unwrap())).collect();
    assert_eq!(steps, [("Equal", json!({"step": "in"})), ("Minus", json!({"step": "out"}))]);
    assert!(registry.validate_params("view.waveform.zoom", &json!({"beats": 16})).is_ok());
    assert!(registry.validate_params("view.waveform.zoom", &json!({"deck": 3, "step": "out"})).is_ok());
    for bad in [json!({}), json!({"beats": 16, "step": "in"}), json!({"step": "wider"})] {
        assert_eq!(registry.validate_params("view.waveform.zoom", &bad).unwrap_err().code, ErrorCode::InvalidParams, "{bad}");
    }
    for (id, code) in [("view.browse.up", "ArrowUp"), ("view.browse.down", "ArrowDown")] {
        let keys = &registry.get(id).unwrap().shortcuts;
        assert_eq!((keys.len(), keys[0].code.as_str(), keys[0].mods.as_slice()), (1, code, [Modifier::Shift].as_slice()), "{id}");
    }
}

#[test]
fn every_params_bundle_stands_alone() {
    // What MCP clients get as inputSchema must resolve with no access to mint-studio.dev.
    for spec in Registry::shipped().commands() {
        let bundled = bundle(&spec.params.schema);
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .build(&bundled)
            .unwrap_or_else(|e| panic!("{} bundle does not compile alone: {e}", spec.id));
    }
}

#[test]
fn paths_may_point_into_arrays_but_only_at_declared_members() {
    let with_paths = |paths: Value| {
        let mut entry = command("view.one", json!([{"code": "KeyU", "key": "U"}]));
        entry["params"] = json!({"type": "object", "additionalProperties": false, "properties": {
            "map": {"type": "array", "items": {"type": "object", "properties": {"to": {"type": "string"}}}}
        }});
        entry["paths"] = paths;
        Registry::load(&minimal_with(json!([entry])))
    };
    assert!(with_paths(json!([{"param": "map/*/to", "access": "read"}])).is_ok());
    for missing in ["map/*/from", "map/to", "other"] {
        let error = with_paths(json!([{"param": missing, "access": "read"}])).unwrap_err();
        assert!(error.0.contains("not a param"), "{missing}: {}", error.0);
    }
    let import = Registry::shipped().get("library.import_rekordbox").unwrap();
    assert!(import.paths.iter().any(|p| p.param == "path_map/*/to"));
}

#[test]
fn pad_keymaps_cover_every_pad_and_launch_pads() {
    let maps = Registry::shipped().pad_keymaps().expect("the shipped registry has pad keymaps");
    assert_eq!((maps.four.len(), maps.eight.len()), (16, 64));
    // The 4x4 map is the 8x8 map's top-left block, so a key plays the same place in both.
    for key in &maps.four {
        assert!(maps.eight.contains(key), "{} is not the same pad in 8x8", key.key);
    }
    assert!(Registry::shipped().get(mint_studio_control::PAD_KEY_COMMAND).unwrap().momentary);
}

#[test]
fn pad_keymaps_reject_what_the_schema_cannot_state() {
    let mut shipped: Value = serde_json::from_str(&fs::read_to_string(schemas_dir().join("fixtures/control-registry/valid/registry.json")).unwrap()).unwrap();
    let mut twice = shipped.clone();
    twice["pad_keymaps"]["8x8"][1]["code"] = twice["pad_keymaps"]["8x8"][0]["code"].clone();
    assert!(Registry::load(&twice.to_string()).unwrap_err().0.contains("bound twice"));
    let mut same_pad = shipped.clone();
    same_pad["pad_keymaps"]["8x8"][1]["column"] = json!(1);
    assert!(Registry::load(&same_pad.to_string()).unwrap_err().0.contains("two keys"));
    shipped["commands"].as_array_mut().unwrap().retain(|c| c["id"] != json!("clip.launch"));
    assert!(Registry::load(&shipped.to_string()).unwrap_err().0.contains("momentary clip.launch"));
}

#[test]
fn the_shipped_registry_passes_the_full_check() {
    let strict = Registry::load(Registry::shipped_text()).unwrap();
    assert_eq!(strict.commands().len(), Registry::shipped().commands().len());
}

#[test]
fn one_of_failures_list_the_accepted_forms() {
    let registry = Registry::shipped();
    let error = registry.validate_params("deck.hotcue.set", &json!({"deck": 1, "index": 1, "position": 10.0})).unwrap_err();
    assert_eq!((error.code, error.param.as_deref()), (ErrorCode::InvalidParams, Some("/position")));
    assert!(error.message.ends_with("10.0 is none of the accepted forms: {frame: integer}, {beat: number}, {ms: number}"), "{}", error.message);
    let error = registry.validate_params("analysis.run", &json!({})).unwrap_err();
    assert!(error.message.contains("none of the accepted forms: {tracks: array}, {crate: string}, {all: true}"), "{}", error.message);
}

#[test]
fn audio_output_takes_the_engine_route_and_fallback() {
    let registry = Registry::shipped();
    let route = json!({"host": "wasapi", "mode": "exclusive", "buffer_frames": 256, "allow_fallback": true, "master": {"device_id": "dev-1"}, "cue": {"device_id": "dev-2", "channel_pair": 1}});
    assert!(registry.validate_params("app.output.configure", &route).is_ok(), "the Setup screen's request");
    assert!(registry.validate_params("app.output.configure", &json!({"cue": null})).is_ok(), "cue off");
    let error = registry.validate_params("app.output.configure", &json!({"master": "dev-1"})).unwrap_err();
    assert_eq!((error.code, error.param.as_deref()), (ErrorCode::InvalidParams, Some("/master")), "a bare device id never reached the engine");
}
