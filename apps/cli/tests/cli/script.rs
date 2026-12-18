//! JSON-lines scripts run as one atomic `app.script`.

use serde_json::json;

use crate::support::{mint_json, mint_stdin};

#[test]
fn a_failing_line_rolls_the_whole_script_back() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let script = dir.path().join("crates.jsonl");
    std::fs::write(
        &script,
        "# two crates, then a rename of a crate that does not exist\n\
         {\"command\":\"crate.create\",\"params\":{\"name\":\"Warmup\",\"kind\":\"crate\"}}\n\
         \n\
         {\"command\":\"crate.create\",\"params\":{\"name\":\"Peak\",\"kind\":\"crate\"}}\n\
         {\"command\":\"crate.rename\",\"params\":{\"uid\":\"01ARZ3NDEKTSV4RRFFQ69G5FAV\",\"name\":\"Gone\"}}\n",
    )
    .unwrap();
    let failed = mint_json(&data, &["script", script.to_str().unwrap()]);
    assert_eq!(failed.code, 1, "{}", failed.stdout);
    let error = &failed.json()["error"];
    assert_eq!(error["line"], json!(5), "the file line of the failing request: {error}");
    assert_eq!(error["code"], json!("script_rolled_back"));
    assert!(!error["message"].as_str().unwrap().contains("Line"), "one line number per error: {error}");
    assert_eq!(mint_json(&data, &["crate", "list"]).result()["nodes"], json!([]));

    let good = "{\"command\":\"crate.create\",\"params\":{\"name\":\"Warmup\",\"kind\":\"crate\"}}\n{\"command\":\"crate.create\",\"params\":{\"name\":\"Peak\",\"kind\":\"crate\"}}\n";
    let ran = mint_stdin(&data, &["--json", "script", "-"], good);
    assert_eq!(ran.code, 0, "{}{}", ran.stdout, ran.stderr);
    assert_eq!(mint_json(&data, &["crate", "list"]).result()["nodes"].as_array().unwrap().len(), 2);

    for command in ["nope.x", "deck.zzz"] {
        let unknown = mint_stdin(&data, &["--json", "script", "-"], &format!("# a comment\n{{\"command\":\"app.version\"}}\n{{\"command\":\"{command}\"}}\n"));
        assert_eq!(unknown.code, 2);
        let error = &unknown.json()["error"];
        assert_eq!((error["code"].clone(), error["line"].clone()), (json!("script_invalid"), json!(3)), "{command}: {error}");
    }

    let malformed = mint_stdin(&data, &["--json", "script", "-"], "{\"command\":\"crate.create\"}\nnot json\n");
    assert_eq!(malformed.code, 2);
    assert_eq!(malformed.json()["error"]["code"], json!("script_invalid"));
}
