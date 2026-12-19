//! The human form of responses: tables for tracks, commands, crates and suggestions; indented JSON otherwise.

use mint_studio_control::{ErrorBody, Registry, Scope};
use mint_studio_stems::types::ProvisionStatus;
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

/// A track's key: `?` when analysis found none to stand out, blank before it is analysed.
fn key(track: &Value) -> String {
    let value = &track["meta"]["key"];
    match (value["tonic"].as_u64(), value["mode"].as_str()) {
        (Some(tonic), Some(mode)) => format!("{}{}", NOTES[tonic as usize % 12], if mode == "minor" { "m" } else { "" }),
        _ if !track["analysis"].is_null() => "?".to_owned(),
        _ => String::new(),
    }
}

fn megabytes(bytes: &Value) -> String {
    bytes.as_u64().filter(|b| *b > 0).map(|b| format!("{} MB", (b + 500_000) / 1_000_000)).unwrap_or_default()
}

/// `stems.status`: the plain summary, then each model and runtime pack with its state.
fn stem_status(result: &Value) -> Option<String> {
    let status: ProvisionStatus = serde_json::from_value(result.clone()).ok()?;
    let mut rows = Vec::new();
    for (kind, list, id) in [("model", "models", "model_id"), ("analysis model", "analysis_models", "model_id"), ("runtime pack", "runtime_packs", "pack_id")] {
        for item in result[list].as_array().into_iter().flatten() {
            rows.push(vec![kind.to_owned(), text(&item[id]), text(&item["state"]), megabytes(&item["size_bytes"])]);
        }
    }
    Some(format!("{}\n\n{}", status.summary(), table(&["KIND", "ID", "STATE", "SIZE"], rows)))
}

/// `stems.setup.plan`: why this model, then each step with its state and download, and why a blocked step is.
fn setup_plan(result: &Value) -> String {
    let steps = result["steps"].as_array().map(Vec::as_slice).unwrap_or_default();
    let rows = steps.iter().map(|s| vec![text(&s["asset"]["kind"]).replace('_', " "), text(&s["asset"]["id"]), text(&s["state"]).replace('_', " "), megabytes(&s["remaining_bytes"])]).collect();
    let mut out = vec![text(&result["reason"]), String::new(), table(&["KIND", "ID", "STATE", "DOWNLOAD"], rows)];
    for step in steps.iter().filter(|s| s["state"] == "blocked") {
        let reason = step["blocked_reason"].as_str().map_or_else(|| text(&step["blocked_code"]), str::to_owned);
        out.push(format!("{} is blocked: {reason}", text(&step["asset"]["id"])));
    }
    out.join("\n")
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
        list.iter().map(|t| vec![text(&t["uid"]), text(&t["meta"]["title"]), text(&t["meta"]["artist"]), number(&t["meta"]["bpm"], 1), key(t), t["user"]["rating"].to_string()]).collect(),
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
    } else if let Some(text) = (command == "stems.status").then(|| stem_status(result)).flatten() {
        text
    } else if command == "stems.setup.plan" && result["steps"].is_array() {
        setup_plan(result)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track(key: Value, analysis: Value) -> Value {
        json!({"uid": "01ARZ3NDEKTSV4RRFFQ69G5FAV", "meta": {"title": "Fictional tune", "artist": "", "bpm": 120.0, "key": key}, "analysis": analysis, "user": {"rating": 0}})
    }

    #[test]
    fn the_key_column_tells_no_key_from_not_analysed() {
        assert_eq!(key(&track(json!({"tonic": 9, "mode": "minor"}), json!({"bpm": 120.0}))), "Am");
        assert_eq!(key(&track(Value::Null, json!({"bpm": 120.0}))), "?", "analysed, no key stood out");
        assert_eq!(key(&track(Value::Null, Value::Null)), "", "not analysed yet");
    }

    #[test]
    fn a_setup_plan_names_each_step_and_why_a_blocked_one_cannot_run() {
        let plan = json!({
            "reason": "No CUDA runtime pack is available; HT-Demucs (fp16 weights) runs on the CPU.",
            "steps": [
                {"asset": {"kind": "model", "id": "htdemucs"}, "state": "needs_consent", "remaining_bytes": 166_000_000},
                {"asset": {"kind": "runtime_pack", "id": "cpu-linux"}, "state": "blocked", "remaining_bytes": 0, "blocked_code": "source_missing",
                 "blocked_reason": "No download is published for the CPU runtime pack (cpu-linux) yet; choose a sources file or a runtime pack folder."}
            ]
        });
        let shown = result("stems.setup.plan", &plan, None);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines[0], "No CUDA runtime pack is available; HT-Demucs (fp16 weights) runs on the CPU.");
        assert!(lines.iter().any(|l| l.starts_with("model") && l.contains("htdemucs") && l.contains("needs consent") && l.ends_with("166 MB")), "{shown}");
        assert!(lines.iter().any(|l| l.starts_with("runtime pack") && l.contains("cpu-linux") && l.trim_end().ends_with("blocked")), "{shown}");
        assert_eq!(lines.last().unwrap(), &"cpu-linux is blocked: No download is published for the CPU runtime pack (cpu-linux) yet; choose a sources file or a runtime pack folder.");
    }
}
