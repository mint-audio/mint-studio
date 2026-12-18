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
    round_trip::<SuggestRequest>("schemas/fixtures/automix-suggest-request/valid");
    round_trip::<Suggestions>("schemas/fixtures/automix-suggestions/valid");
}

#[test]
fn valid_suggest_fixtures_are_ranked_and_their_output_follows_the_schema() {
    let output = validator("automix-suggestions");
    for (name, value) in fixtures("schemas/fixtures/automix-suggest-request/valid") {
        let request: SuggestRequest = serde_json::from_value(value).unwrap();
        let ranked = suggest(&request).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_valid(&output, &serde_json::to_value(&ranked).unwrap(), &name);
        assert!(ranked.suggestions.len() <= usize::from(request.options.limit), "{name}");
        assert!(ranked.suggestions.iter().zip(1u32..).all(|(s, rank)| s.rank == rank), "{name}");
    }
}

/// Every invalid fixture of a schema is rejected by the schema itself, so none is skipped silently below.
fn assert_all_invalid(schema: &str) {
    let validator = validator(schema);
    for (name, value) in fixtures(&format!("schemas/fixtures/{schema}/invalid")) {
        assert!(!validator.is_valid(&value), "{name} should be rejected by {schema}");
    }
}

#[test]
fn every_invalid_fixture_is_rejected_by_its_schema() {
    for schema in ["automix-request", "automix-arrangement", "automix-suggest-request", "automix-suggestions"] {
        assert_all_invalid(schema);
    }
}

#[test]
fn invalid_suggest_requests_never_rank() {
    // Each one either fails to parse or parses and is refused: none ranks.
    for (name, value) in fixtures("schemas/fixtures/automix-suggest-request/invalid") {
        if let Ok(request) = serde_json::from_value::<SuggestRequest>(value) {
            assert!(matches!(suggest(&request), Err(Error::Request(_))), "{name} should be refused");
        }
    }
    // The shapes the types cannot hold do not parse; the rest are rules the schema checks and suggest's output keeps,
    // which valid_suggest_fixtures_are_ranked_and_their_output_follows_the_schema and tests/suggest.rs check.
    for (name, value) in fixtures("schemas/fixtures/automix-suggestions/invalid") {
        let structural = ["counting-three", "skipped-code-unknown", "transition-kind-unknown"];
        let parses = serde_json::from_value::<Suggestions>(value).is_ok();
        assert_eq!(parses, !structural.iter().any(|s| name.contains(s)), "{name}");
    }
}

#[test]
fn every_valid_preview_fixture_plans_and_compiles() {
    let schema = validator("automix-arrangement");
    for (name, value) in fixtures("schemas/fixtures/automix-request/valid") {
        let request: Request = serde_json::from_value(value).unwrap();
        if request.preview.is_none() {
            continue;
        }
        let a = plan(&request).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(a.preview && !a.has_errors(), "{name}: {:?}", a.diagnostics);
        assert_valid(&schema, &serde_json::to_value(&a).unwrap(), &name);
        let mut o = CompileOptions::new(48_000, Playback::Live);
        (o.route, o.decks) = (Route::CueOnly, Some(vec![DeckSlot::new(3), DeckSlot::new(4)]));
        compile(&a, &request.tracks, &o).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn invalid_preview_requests_never_plan() {
    for (name, value) in fixtures("schemas/fixtures/automix-request/invalid") {
        if !name.contains("preview-") {
            continue;
        }
        let request: Request = serde_json::from_value(value).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(matches!(plan(&request), Err(Error::Request(_))), "{name} should be refused as a bad request");
    }
}

#[test]
fn types_reject_what_the_schema_rejects_structurally() {
    for (name, value) in fixtures("schemas/fixtures/automix-arrangement/invalid") {
        let rejected = serde_json::from_value::<Arrangement>(value.clone()).is_err();
        let structural = ["song-missing-locked", "transition-kind-unknown", "lane-stem-all", "part-own-read-position", "preview-false"];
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
