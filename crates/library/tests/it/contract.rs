//! Every valid fixture of the library schemas round-trips through the Rust types unchanged.

use crate::support::*;
use mint_studio_library::*;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

/// JSON equality with numbers compared by value (122 == 122.0).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

fn fixtures(schema: &str, kind: &str) -> Vec<(String, Value)> {
    let dir = root().join("schemas/fixtures").join(schema).join(kind);
    let mut out: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!out.is_empty(), "no {kind} fixtures for {schema}");
    out
}

fn round_trip<T: Serialize + DeserializeOwned>(schema: &str) -> usize {
    let all = fixtures(schema, "valid");
    for (name, value) in &all {
        let typed: T = serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("{schema}/{name}: {e}"));
        let back = serde_json::to_value(&typed).unwrap();
        assert!(same(value, &back), "{schema}/{name} changed in a round trip:\n{value:#}\n{back:#}");
        assert_schema(schema, &typed);
    }
    all.len()
}

#[test]
fn valid_fixtures_round_trip_through_the_rust_types() {
    let mut n = 0;
    n += round_trip::<Track>("library-track");
    n += round_trip::<RuleGroup>("library-rule");
    n += round_trip::<Query>("library-query");
    n += round_trip::<Page>("library-page");
    n += round_trip::<CrateTree>("library-crates");
    n += round_trip::<TagCatalog>("library-tags");
    n += round_trip::<Cues>("library-cues");
    n += round_trip::<Grid>("library-grid");
    n += round_trip::<EditList>("library-edit-list");
    n += round_trip::<Clip>("library-clip");
    n += round_trip::<PadPreset>("library-pad-preset");
    n += round_trip::<HistorySession>("library-history");
    n += round_trip::<LibrarySet>("library-set");
    n += round_trip::<LibraryEvent>("library-event");
    n += round_trip::<ErrorCode>("library-error-code");
    n += round_trip::<RekordboxReport>("rekordbox-report");
    n += round_trip::<ExportReport>("library-export-report");
    assert!(n >= 31, "only {n} fixtures");
}

/// Invalid fixtures are refused, by the types where the shape is wrong and by the functions where
/// a range or a cross-field rule is broken.
#[test]
fn invalid_fixtures_are_refused() {
    for (name, v) in fixtures("library-rule", "invalid") {
        let refused = match serde_json::from_value::<RuleGroup>(v) {
            Err(_) => true,
            Ok(rules) => {
                let t = open();
                let q = Query { filter: Some(rules), ..query(10) };
                t.lib.tracks_query(&q).is_err_and(|e| e.code == ErrorCode::InvalidRule)
            }
        };
        assert!(refused, "library-rule/{name} was accepted");
    }
    for (name, v) in fixtures("library-query", "invalid") {
        let refused = match serde_json::from_value::<Query>(v) {
            Err(_) => true,
            Ok(q) => open().lib.tracks_query(&q).is_err(),
        };
        assert!(refused, "library-query/{name} was accepted");
    }
    for (name, v) in fixtures("library-cues", "invalid") {
        let refused = match serde_json::from_value::<Cues>(v) {
            Err(_) => true,
            Ok(mut cues) => {
                let t = open();
                cues.track = ensure(&t.lib, "a.flac", "A", "B").uid;
                t.lib.cues_put(&cues).is_err_and(|e| e.code == ErrorCode::InvalidArgument)
            }
        };
        assert!(refused, "library-cues/{name} was accepted");
    }
    for (name, v) in fixtures("library-grid", "invalid") {
        let refused = match serde_json::from_value::<GridInput>(strip(v, "updated_at")) {
            Err(_) => true,
            Ok(mut g) => {
                let t = open();
                g.track = ensure(&t.lib, "a.flac", "A", "B").uid;
                t.lib.grid_put(&g).is_err_and(|e| e.code == ErrorCode::InvalidArgument)
            }
        };
        assert!(refused, "library-grid/{name} was accepted");
    }
    for (name, v) in fixtures("library-set", "invalid") {
        let refused = match serde_json::from_value::<LibrarySet>(v) {
            Err(_) => true,
            Ok(set) => open().lib.sets_put(&set).is_err_and(|e| e.code == ErrorCode::InvalidArgument),
        };
        assert!(refused, "library-set/{name} was accepted");
    }
    for (schema, check) in [
        ("library-track", (|v| serde_json::from_value::<Track>(v).is_err()) as fn(Value) -> bool),
        ("library-event", |v| serde_json::from_value::<LibraryEvent>(v).is_err()),
        ("library-error-code", |v| serde_json::from_value::<ErrorCode>(v).is_err()),
        ("library-page", |v| serde_json::from_value::<Page>(v).is_err()),
    ] {
        // The types catch the shape errors; range and cross-field errors are the schema's (the
        // library never produces them, which the output checks in the other tests prove).
        let shape_errors = fixtures(schema, "invalid").into_iter().filter(|(_, v)| check(v.clone())).count();
        assert!(shape_errors > 0, "{schema}: no invalid fixture is refused by the types");
    }
}

fn strip(mut v: Value, field: &str) -> Value {
    if let Value::Object(m) = &mut v {
        m.remove(field);
    }
    v
}
