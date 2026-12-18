//! Track and crate arguments (docs/control.md, Track arguments): a library uid, or a file path looked up by location
//! then by content hash; a crate uid or a slash path of names from the root, matched case-insensitively.

use std::path::{Path, PathBuf};

use mint_studio_control::{ErrorBody, ErrorCode, Request};
use serde_json::{json, Value};

use crate::session::Session;

/// Audio files a directory argument of `analyze` and `stems split` contributes.
const AUDIO: [&str; 8] = ["wav", "aif", "aiff", "flac", "mp3", "m4a", "ogg", "opus"];

/// Whether `text` is a library uid (a ULID).
pub fn is_uid(text: &str) -> bool {
    text.len() == 26 && text.bytes().all(|b| b.is_ascii_digit() || (b.is_ascii_uppercase() && !matches!(b, b'I' | b'L' | b'O' | b'U')))
}

/// A path argument made absolute against the working directory, as the contract reads CLI paths; the app refuses
/// relative paths over the channel.
pub fn absolute(raw: &Path) -> String {
    std::path::absolute(raw).unwrap_or_else(|_| raw.to_path_buf()).to_string_lossy().into_owned()
}

/// Expands directories into the audio files below them (sorted); other arguments pass through.
pub fn expand(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for arg in args {
        let path = Path::new(arg);
        if !is_uid(arg) && path.is_dir() {
            let mut found = Vec::new();
            walk(path, &mut found);
            found.sort();
            out.extend(found.into_iter().map(|p| p.to_string_lossy().into_owned()));
        } else {
            out.push(arg.clone());
        }
    }
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| AUDIO.contains(&e.to_ascii_lowercase().as_str())) {
            out.push(path);
        }
    }
}

/// A track argument as a library uid: a uid as given, a file through `track.lookup`, or with `add` (`analyze`,
/// `stems split`) through `track.add`. Both run where every command runs (in the app when attached), so the CLI never
/// writes the library itself.
pub fn track(session: &Session, raw: &str, add: bool) -> Result<String, ErrorBody> {
    if is_uid(raw) {
        return Ok(raw.to_owned());
    }
    let command = if add { "track.add" } else { "track.lookup" };
    let response = session.send(Request::new(command, json!({"path": absolute(Path::new(raw))})));
    match (response.ok, response.result, response.error) {
        (true, Some(track), _) => track["uid"].as_str().map(str::to_owned).ok_or_else(|| ErrorBody::new(ErrorCode::Internal, format!("{command} answered no uid"))),
        (_, _, Some(error)) => Err(error),
        _ => Err(ErrorBody::new(ErrorCode::Internal, format!("{command} answered neither a track nor an error"))),
    }
}

/// Several track arguments; the first that does not resolve is the error.
pub fn tracks(session: &Session, raws: &[String], add: bool) -> Result<Vec<String>, ErrorBody> {
    let mut uids: Vec<String> = Vec::with_capacity(raws.len());
    for raw in raws {
        let uid = track(session, raw, add)?;
        if !uids.contains(&uid) {
            uids.push(uid);
        }
    }
    Ok(uids)
}

/// The node of the crate tree at a slash path, or `None` when a name along it is missing; ambiguous names are
/// `invalid_params`.
pub fn node_at<'a>(nodes: &'a [Value], path: &str) -> Result<Option<&'a Value>, ErrorBody> {
    let mut parent: Option<&Value> = None;
    for name in path.split('/').filter(|n| !n.is_empty()) {
        let parent_uid = parent.map(|p| p["uid"].clone()).unwrap_or(Value::Null);
        let matches: Vec<&Value> =
            nodes.iter().filter(|n| n["parent"] == parent_uid && n["name"].as_str().is_some_and(|s| s.to_lowercase() == name.to_lowercase())).collect();
        match matches.as_slice() {
            [] => return Ok(None),
            [one] => parent = Some(one),
            _ => return Err(ErrorBody::new(ErrorCode::InvalidParams, format!("{path}: more than one {name}")).with_param("/crate")),
        }
    }
    Ok(parent)
}

/// A crate argument as a uid; a crate that does not resolve is refused as `command`'s error.
pub fn crate_uid(session: &mut Session, command: &str, raw: &str) -> Option<String> {
    if is_uid(raw) {
        return Some(raw.to_owned());
    }
    let tree = session.read(command, "crate.list", json!({}))?;
    let nodes = tree["nodes"].as_array().cloned().unwrap_or_default();
    match node_at(&nodes, raw) {
        Ok(Some(node)) => node["uid"].as_str().map(str::to_owned),
        Ok(None) => {
            session.refuse(command, ErrorBody::failed(mint_studio_control::Domain::Library, "not_found", format!("no crate {raw}")));
            None
        }
        Err(error) => {
            session.refuse(command, error);
            None
        }
    }
}
