//! Runs every engine fixture of `schemas/fixtures` through the protocol types: valid ones must round-trip, invalid ones
//! must be rejected. The schemas stay the single source of the rules; nothing is copied from them.
use mint_studio_engine::protocol::{Command, Event};
use serde_json::Value;
use std::path::PathBuf;

fn fixtures(schema: &str, kind: &str) -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fixtures").join(schema).join(kind);
    let mut found: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| {
            let path = entry.unwrap().path();
            (path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&path).unwrap())
        })
        .collect();
    found.sort();
    assert!(!found.is_empty(), "no fixtures in {}", dir.display());
    found
}

/// Equal as JSON, with numbers compared as numbers (`1` and `1.0` are the same value).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

#[test]
fn valid_commands_round_trip() {
    for (name, text) in fixtures("engine-command", "valid") {
        let command = Command::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = serde_json::to_value(&command).unwrap();
        let original: Value = serde_json::from_str(&text).unwrap();
        assert!(same(&original, &again), "{name}: {original} became {again}");
        assert_eq!(Command::from_value(again).unwrap(), command, "{name}");
    }
}

#[test]
fn invalid_commands_are_rejected() {
    for (name, text) in fixtures("engine-command", "invalid") {
        assert!(Command::parse(&text).is_err(), "{name} was accepted");
    }
}

#[test]
fn valid_events_round_trip() {
    for (name, text) in fixtures("engine-event", "valid") {
        let event = Event::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = serde_json::to_value(&event).unwrap();
        let original: Value = serde_json::from_str(&text).unwrap();
        assert!(same(&original, &again), "{name}: {original} became {again}");
    }
}

#[test]
fn invalid_events_are_rejected() {
    for (name, text) in fixtures("engine-event", "invalid") {
        assert!(Event::parse(&text).is_err(), "{name} was accepted");
    }
}

#[test]
fn parse_errors_name_the_right_code() {
    use mint_studio_engine::protocol::ErrorCode::*;
    let base = |rest: &str| format!(r#"{{"v":1,"seq":7,"client":"test",{rest}}}"#);
    let cases = [
        (r#"{"v":2,"seq":7,"client":"test","cmd":"deck.play","deck":1}"#.to_string(), VersionMismatch),
        (base(r#""cmd":"deck.explode","deck":1"#), UnsupportedCommand),
        (base(r#""cmd":"deck.play","deck":5"#), InvalidValue),
        (base(r#""cmd":"deck.play""#), BadMessage),
        (base(r#""cmd":"deck.play","deck":1,"tag":"t""#), InvalidValue),
        (base(r#""cmd":"schedule.cancel","match":{}"#), InvalidValue),
        (base(r#""cmd":"export.start","export_id":"e","path":"a.wav","format":"wav","sample_rate":48000,"bit_depth":16,"duration_frames":9,"script":[{"v":1,"seq":0,"client":"test","at":{"frame":5},"cmd":"deck.play","deck":1},{"v":1,"seq":1,"client":"test","cmd":"mixer.master.gain","gain":1},{"v":1,"seq":2,"client":"test","at":{"frame":4},"cmd":"deck.pause","deck":1}]"#), InvalidValue),
        ("not json".to_string(), BadMessage),
    ];
    for (text, code) in cases {
        assert_eq!(Command::parse(&text).unwrap_err().code, code, "{text}");
    }
    assert_eq!(Command::parse(&base(r#""cmd":"deck.play","deck":5"#)).unwrap_err().seq, Some(7));
}
