//! The serde types against the schemas and fixtures, and the planner's and compiler's output against the schemas.
mod support;
use mint_studio_automix::*;
use serde_json::Value;
use support::*;

/// `1` and `1.0` are different JSON values; compare numbers as f64.
fn normalise(value: Value) -> Value {
    match value {
        Value::Number(n) => serde_json::Number::from_f64(n.as_f64().unwrap()).map_or(Value::Null, Value::Number),
        Value::Array(items) => Value::Array(items.into_iter().map(normalise).collect()),
        Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| (k, normalise(v))).collect()),
        other => other,
    }
}

fn fixtures(dir: &str) -> Vec<(String, Value)> {
    let mut files: Vec<_> = std::fs::read_dir(root().join(dir)).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    files.iter().map(|p| (p.display().to_string(), serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap())).collect()
}

fn round_trip<T: serde::Serialize + serde::de::DeserializeOwned>(dir: &str) {
    for (name, value) in fixtures(dir) {
        let parsed: T = serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(normalise(serde_json::to_value(&parsed).unwrap()), normalise(value), "{name}");
    }
}

#[test]
fn valid_fixtures_round_trip() {
    round_trip::<Request>("schemas/fixtures/automix-request/valid");
    round_trip::<Arrangement>("schemas/fixtures/automix-arrangement/valid");
}

#[test]
fn types_reject_what_the_schema_rejects_structurally() {
    for (name, value) in fixtures("schemas/fixtures/automix-arrangement/invalid") {
        let rejected = serde_json::from_value::<Arrangement>(value.clone()).is_err();
        let structural = ["song-missing-locked", "transition-kind-unknown", "lane-stem-all", "part-own-read-position"];
        if structural.iter().any(|s| name.contains(s)) {
            assert!(rejected, "{name} should not parse");
        }
    }
    for (name, value) in fixtures("schemas/fixtures/automix-request/invalid") {
        if name.contains("key-mode-unknown") || name.contains("seed-negative") {
            assert!(serde_json::from_value::<Request>(value).is_err(), "{name} should not parse");
        }
    }
}

#[test]
fn the_plan_and_every_compiled_command_follow_the_schemas() {
    let request = request(8, 42);
    let arrangement = plan(&request).unwrap();
    assert!(!arrangement.has_errors(), "{:?}", arrangement.diagnostics);
    assert_valid(&validator("automix-request"), &serde_json::to_value(&request).unwrap(), "request");
    assert_valid(&validator("automix-arrangement"), &serde_json::to_value(&arrangement).unwrap(), "arrangement");

    let commands = validator("engine-command");
    for mode in [Playback::Live, Playback::Export] {
        let scheduled = compile(&arrangement, &request.tracks, &CompileOptions::new(48_000, mode)).unwrap();
        assert!(scheduled.len() > 100);
        for (seq, command) in scheduled.iter().enumerate() {
            assert_valid(&commands, &serde_json::to_value(command.wire(seq as u64)).unwrap(), &format!("{mode:?} command {seq}"));
        }
    }
}
