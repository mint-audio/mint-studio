//! Import a folder by analysing it, crates and smart crates, JSON queries, rekordbox XML and suggestions.

use serde_json::json;

use crate::support::{mint, mint_json, music, text};

#[test]
fn a_folder_is_imported_analysed_organised_exported_and_suggested_from() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let files = music(dir.path());

    let analysed = mint_json(&data, &["analyze", text(&dir.path().join("music"))]).result();
    assert_eq!(analysed["total"], json!(3));
    assert_eq!(analysed["done"], json!(3), "{analysed}");

    let found = mint_json(&data, &["library", "search", "--sort", "bpm"]).result();
    assert_eq!(found["total"], json!(3));
    let bpms: Vec<f64> = found["tracks"].as_array().unwrap().iter().map(|t| t["meta"]["bpm"].as_f64().unwrap()).collect();
    for (bpm, want) in bpms.iter().zip([120.0, 124.0, 128.0]) {
        assert!((bpm - want).abs() < 0.5, "{bpms:?}");
    }

    let again = mint_json(&data, &["analyze", text(&files[0])]).result();
    assert_eq!(again["cached"], json!(1), "a second run reads the cache: {again}");

    let created = mint_json(&data, &["crate", "create", "Gigs/Friday"]).result();
    assert_eq!(created["kind"], json!("crate"));
    let added = mint_json(&data, &["crate", "add", "gigs/friday", text(&files[0]), text(&files[2])]).result();
    assert_eq!(added["added"], json!(2), "{added}");
    let in_crate = mint_json(&data, &["library", "search", "--crate", "Gigs/Friday"]).result();
    assert_eq!(in_crate["total"], json!(2));

    mint_json(&data, &["crate", "smart", "Fast", "--rule", r#"{"field":"bpm","op":"gte","value":123}"#]).result();
    let fast = mint_json(&data, &["library", "search", "--crate", "Fast", "--sort", "bpm:desc"]).result();
    let titles: Vec<&str> = fast["tracks"].as_array().unwrap().iter().map(|t| t["meta"]["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["charlie", "bravo"]);

    let tree = mint(&data, &["crate", "list"]);
    assert_eq!(tree.code, 0, "{}", tree.stderr);
    assert!(tree.stdout.contains("Gigs/") && tree.stdout.contains("  Friday") && tree.stdout.contains("Fast *"), "{}", tree.stdout);

    let xml = dir.path().join("out").join("rekordbox.xml");
    std::fs::create_dir_all(xml.parent().unwrap()).unwrap();
    let exported = mint_json(&data, &["library", "export-rekordbox", text(&xml), "--crate", "Gigs/Friday"]).result();
    assert_eq!((exported["counts"]["tracks"].as_u64(), exported["counts"]["playlists"].as_u64()), (Some(2), Some(1)), "the report's counts: {exported}");
    let written = std::fs::read_to_string(&xml).unwrap();
    assert!(written.contains("DJ_PLAYLISTS") && written.contains("Friday") && written.contains("alpha"), "{written}");

    let suggested = mint_json(&data, &["suggest", text(&files[1]), "--limit", "2"]).result();
    let suggestions = suggested["suggestions"].as_array().unwrap();
    assert_eq!(suggestions.len(), 2, "{suggested}");
    assert!(suggestions.iter().all(|s| s["uid"].is_string()));

    let missing = mint_json(&data, &["library", "show", text(&dir.path().join("nowhere.wav"))]);
    assert_eq!(missing.code, 1);
    assert_eq!(missing.json()["error"]["domain_code"], json!("not_found"));
}

#[test]
fn usage_and_bad_params_exit_two() {
    let dir = tempfile::tempdir().unwrap();
    let unknown = mint_json(dir.path(), &["run", "-c", "deck.nothing {}"]);
    assert_eq!(unknown.code, 2);
    assert_eq!(unknown.json()["error"]["code"], json!("unknown_command"));
    let bad = mint_json(dir.path(), &["run", "-c", r#"track.rate {"uids":[],"rating":9}"#]);
    assert_eq!(bad.code, 2);
    assert_eq!(bad.json()["error"]["code"], json!("invalid_params"));
    let live = mint_json(dir.path(), &["run", "-c", r#"deck.play {"deck":1}"#]);
    assert_eq!(live.code, 1);
    assert_eq!(live.json()["error"]["code"], json!("no_app"));
    let commands = mint(dir.path(), &["commands", "deck"]);
    assert_eq!(commands.code, 0);
    assert!(commands.stdout.contains("deck.play"));
}

#[test]
fn subcommands_take_their_documented_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let files = music(dir.path());
    let analysed = mint_json(&data, &["analyze", text(&dir.path().join("music")), "--jobs", "2", "--force"]).result();
    assert_eq!(analysed["done"], json!(3), "{analysed}");

    let from_tracks = mint_json(&data, &["crate", "build", "Sets/Picked", "--tracks", text(&files[0]), text(&files[1])]).result();
    assert_eq!(from_tracks["added"], json!(2), "{from_tracks}");
    let from_query = mint_json(&data, &["crate", "build", "Sets/Query", "--query", r#"{"text":"bravo","limit":10}"#]).result();
    assert_eq!(from_query["tracks"].as_array().unwrap().len(), 1, "{from_query}");
    let from_chain = mint_json(&data, &["crate", "build", "Sets/Chain", "--chain", text(&files[0]), "--length", "2"]).result();
    assert_eq!(from_chain["tracks"].as_array().unwrap().len(), 2, "{from_chain}");
    let both = mint_json(&data, &["crate", "build", "Sets/Both", "--tracks", text(&files[0]), "--query", "{}"]);
    assert_eq!(both.code, 2, "tracks, query and chain exclude each other");

    let forced = mint_json(&data, &["analyze", "--crate", "Sets/Picked", "--force"]).result();
    assert_eq!(forced["done"], json!(2), "{forced}");
    let planned = mint_json(&data, &["set", "plan", "Friday", "--crate", "Sets/Picked", "--seed", "3"]);
    assert_ne!(planned.code, 2, "set plan parses: {}", planned.stderr);
    assert_eq!(planned.json()["command"], json!("set.plan"));
    let split = mint_json(&data, &["stems", "split", "--crate", "Nowhere", "--model", "htdemucs"]);
    assert_eq!((split.code, split.json()["command"].clone()), (1, json!("stems.split")), "{}", split.stdout);
    assert_eq!(split.json()["error"]["message"], json!("no crate Nowhere"));

    let scan = mint_json(&data, &["library", "scan"]);
    assert_eq!(scan.code, 1, "{}", scan.stderr);
    assert_eq!(scan.json()["error"]["domain_code"], json!("source_unavailable"));
}

#[test]
fn cli_errors_belong_to_the_command_the_subcommand_runs() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let files = music(dir.path());
    mint_json(&data, &["analyze", text(&files[0])]).result();

    let missing_crate = mint_json(&data, &["crate", "add", "Nope", text(&files[0])]);
    assert_eq!(missing_crate.json()["command"], json!("crate.add"));
    let unknown_file = mint_json(&data, &["crate", "create", "Real"]).result();
    assert_eq!(unknown_file["name"], json!("Real"));
    let not_added = mint_json(&data, &["crate", "add", "Real", text(&files[1])]);
    assert_eq!((not_added.code, not_added.json()["error"]["domain_code"].clone()), (1, json!("not_found")), "crate add does not add files");

    let tagged = mint_json(&data, &["track", "tag", text(&files[0]), "--add", "Mood/Dark", "--remove", "Mood/Nope"]);
    assert_eq!(tagged.json()["command"], json!("track.tag"));
    assert_eq!(tagged.json()["error"]["param"], json!("/remove"));
    let catalog = mint_json(&data, &["run", "-c", "library.tags"]).result();
    assert!(!catalog.to_string().contains("Mood"), "a refused tag command created tags: {catalog}");

    let suggest = mint_json(&data, &["suggest", "--deck", "1"]);
    assert_eq!((suggest.code, suggest.json()["error"]["code"].clone()), (1, json!("no_app")));
    let headless = mint_json(&data, &["--headless", "suggest"]);
    assert_eq!(headless.json()["error"]["code"], json!("not_headless"));
}

#[test]
fn stems_setup_without_consent_prints_only_the_plan_with_json() {
    let dir = tempfile::tempdir().unwrap();
    let setup = mint_json(dir.path(), &["stems", "setup", "--model", "htdemucs"]);
    assert_eq!(setup.code, 1);
    assert_eq!(setup.stdout.lines().count(), 1, "{}", setup.stdout);
    let plan = setup.json();
    assert_eq!(plan["command"], json!("stems.setup.plan"), "no consent response is invented: {plan}");
    assert!(plan["result"]["steps"].as_array().unwrap().iter().any(|s| s["state"] == json!("needs_consent") && s["license"]["spdx"].is_string()));
    assert!(setup.stderr.is_empty(), "--json keeps stderr silent: {}", setup.stderr);
}

#[test]
fn track_edit_saves_regions_given_in_bars_from_the_first_downbeat() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let files = music(dir.path());
    mint_json(&data, &["analyze", text(&files[0])]).result();
    let shown = mint_json(&data, &["library", "show", text(&files[0])]).result();
    let analysis = &shown["tracks"][0]["analysis"];
    let (bpb, downbeat) = (analysis["beats_per_bar"].as_u64().unwrap(), analysis["downbeat_index"].as_u64().unwrap());

    let saved = mint_json(&data, &["track", "edit", text(&files[0]), "--name", "Loop intro", "--bars", "2:1", "--bars", "1:2"]).result();
    assert_eq!(saved["name"], json!("Loop intro"));
    assert_eq!(saved["regions"], json!([{"source_beat": downbeat + bpb, "beats": bpb}, {"source_beat": downbeat, "beats": 2 * bpb}]), "{saved}");
    let uid = saved["uid"].as_str().unwrap();

    let replaced = mint_json(&data, &["track", "edit", text(&files[0]), "--name", "Short", "--bars", "1:1", "--uid", uid]).result();
    assert_eq!((replaced["uid"].as_str(), replaced["name"].as_str()), (Some(uid), Some("Short")));

    let bad = mint_json(&data, &["track", "edit", text(&files[0]), "--name", "Bad", "--bars", "0:4"]);
    assert_eq!((bad.code, bad.json()["error"]["param"].as_str()), (2, Some("/edit/regions/0")));
}
