//! The human form of responses: tables for tracks, commands, crates and suggestions; indented JSON otherwise.

use mint_studio_control::{ErrorBody, Registry, Scope};
use serde_json::Value;

const NOTES: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

pub fn error(error: &ErrorBody) -> String {
    let code = serde_json::to_value(error.code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let mut text = format!("error: {code}");
    if let (Some(domain), Some(domain_code)) = (&error.domain, &error.domain_code) {
        let domain = serde_json::to_value(domain).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        text.push_str(&format!(" ({domain}: {domain_code})"));
    }
    if let Some(line) = error.line {
        text.push_str(&format!(" at line {line}"));
    }
    if let Some(param) = error.param.as_deref().filter(|p| !p.is_empty()) {
        text.push_str(&format!(" at {param}"));
    }
    format!("{text}: {}", error.message)
}

fn key(value: &Value) -> String {
    match (value["tonic"].as_u64(), value["mode"].as_str()) {
        (Some(tonic), Some(mode)) => format!("{}{}", NOTES[tonic as usize % 12], if mode == "minor" { "m" } else { "" }),
        _ => String::new(),
    }
}

fn number(value: &Value, decimals: usize) -> String {
    value.as_f64().map(|n| format!("{n:.decimals$}")).unwrap_or_default()
}

fn text(value: &Value) -> String {
    value.as_str().map(str::to_owned).unwrap_or_default()
}

/// Rows under a header, columns padded to their widest cell.
fn table(header: &[&str], rows: Vec<Vec<String>>) -> String {
    let mut widths: Vec<usize> = header.iter().map(|h| h.chars().count()).collect();
    for row in &rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let line = |cells: Vec<String>| cells.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}")).collect::<Vec<_>>().join("  ").trim_end().to_owned();
    let mut out = vec![line(header.iter().map(|h| h.to_string()).collect())];
    out.extend(rows.into_iter().map(line));
    out.join("\n")
}

fn tracks(list: &[Value]) -> String {
    table(
        &["UID", "TITLE", "ARTIST", "BPM", "KEY", "RATING"],
        list.iter().map(|t| vec![text(&t["uid"]), text(&t["meta"]["title"]), text(&t["meta"]["artist"]), number(&t["meta"]["bpm"], 1), key(&t["meta"]["key"]), t["user"]["rating"].to_string()]).collect(),
    )
}

pub fn result(command: &str, result: &Value, job: Option<&str>) -> String {
    let body = if let Some(list) = result["tracks"].as_array().filter(|l| l.first().is_some_and(|t| t.get("meta").is_some())) {
        let mut out = tracks(list);
        if let Some(total) = result["total"].as_u64() {
            out.push_str(&format!("\n{} of {total}", list.len()));
        }
        out
    } else if let Some(list) = result["commands"].as_array().filter(|_| command == "app.commands") {
        table(&["ID", "LABEL", "SCOPE", "EFFECT"], list.iter().map(|c| vec![text(&c["id"]), text(&c["label"]), text(&c["scope"]), text(&c["effect"])]).collect())
    } else if let Some(nodes) = result["nodes"].as_array().filter(|_| command == "crate.list") {
        let mut out = Vec::new();
        tree(nodes, &Value::Null, 0, &mut out);
        out.join("\n")
    } else if let Some(list) = result["suggestions"].as_array() {
        table(
            &["RANK", "UID", "TRACK", "SCORE", "SHIFT"],
            list.iter().map(|s| vec![s["rank"].to_string(), text(&s["uid"]), text(&s["track"]["track_id"]), number(&s["score"], 3), s["shift_semitones"].to_string()]).collect(),
        )
    } else if result.is_null() || engine_ack(command, result) {
        String::new()
    } else {
        serde_json::to_string_pretty(result).expect("JSON serializes")
    };
    match job {
        Some(job) => format!("job {job}\n{body}").trim_end().to_owned(),
        None => body,
    }
}

/// An engine command's acknowledgement (`{applied_frame, late?}`): applied is all it says, so like other commands
/// that answer nothing it prints nothing.
fn engine_ack(command: &str, result: &Value) -> bool {
    Registry::shipped().get(command).is_some_and(|spec| spec.scope == Scope::Engine) && result.get("applied_frame").is_some()
}

fn tree(nodes: &[Value], parent: &Value, depth: usize, out: &mut Vec<String>) {
    let mut children: Vec<&Value> = nodes.iter().filter(|n| &n["parent"] == parent).collect();
    children.sort_by_key(|n| n["position"].as_u64());
    for node in children {
        let marker = match node["kind"].as_str() {
            Some("folder") => "/",
            Some("smart") => " *",
            _ => "",
        };
        out.push(format!("{}{}{}  ({}, {})", "  ".repeat(depth), text(&node["name"]), marker, node["count"], text(&node["uid"])));
        tree(nodes, &node["uid"], depth + 1, out);
    }
}
