//! `src/bridge/TAURI_COMMANDS.md` against what the shell registers: every listed command is in `generate_handler!`, every
//! registered command is listed (or named below), every bridge call site names a registered command and passes the arguments
//! it takes, and the events the bridges listen to are the events the shell emits and the document lists.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Registered but outside the bridges the document covers: the documents store (`src/storage/documentStore.ts`), the
/// prep job cancel the UI does not call yet, and the automix check behind `automix_apply`.
const UNLISTED: [&str; 6] = ["document_list", "document_read", "document_write", "document_remove", "track_cancel", "automix_check"];

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn studio() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the studio app folder").to_path_buf()
}

/// The commands in the document's tables.
fn listed() -> BTreeSet<String> {
    read(&studio().join("src/bridge/TAURI_COMMANDS.md"))
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.split('`').next().map(str::to_owned))
        .collect()
}

/// The commands in `generate_handler!`, by their last path segment.
fn registered() -> BTreeSet<String> {
    let lib = include_str!("lib.rs");
    let start = lib.find("generate_handler![").expect("the handler list") + "generate_handler![".len();
    let end = start + lib[start..].find(']').expect("the handler list ends");
    lib[start..end].split(',').map(|item| item.trim().rsplit("::").next().unwrap_or_default().to_owned()).filter(|name| !name.is_empty()).collect()
}

/// Splits at top-level commas (outside `<>`, `()`, `[]` and `{}`).
fn top_level(text: &str) -> Vec<String> {
    let (mut depth, mut parts, mut part) = (0i32, Vec::new(), String::new());
    for c in text.chars() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut part));
                continue;
            }
            _ => {}
        }
        part.push(c);
    }
    parts.push(part);
    parts.into_iter().map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect()
}

fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in name.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Each `#[tauri::command]` function's webview arguments (camelCase, as Tauri reads them) and whether each is optional.
fn rust_arguments() -> BTreeMap<String, Vec<(String, bool)>> {
    let mut out = BTreeMap::new();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(&src).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = read(&path);
        for (at, _) in text.match_indices("#[tauri::command]") {
            let rest = &text[at..];
            let open = rest.find("fn ").expect("a command function") + 3;
            let name: String = rest[open..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let params_start = open + rest[open..].find('(').expect("its parameters") + 1;
            let mut depth = 1;
            let mut end = params_start;
            for (i, c) in rest[params_start..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    end = params_start + i;
                    break;
                }
            }
            let params = top_level(&rest[params_start..end])
                .into_iter()
                .filter_map(|param| {
                    let (name, kind) = param.split_once(':')?;
                    let kind = kind.trim();
                    let injected = kind.starts_with("State<") || kind == "AppHandle" || kind.starts_with("tauri::");
                    (!injected).then(|| (camel(name.trim()), kind.starts_with("Option<")))
                })
                .collect();
            out.insert(name, params);
        }
    }
    out
}

/// The top-level keys of the object literal starting at `text[0] == '{'`.
fn literal_keys(text: &str) -> Vec<String> {
    let mut depth = 0;
    let mut end = 0;
    for (i, c) in text.char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            end = i;
            break;
        }
    }
    top_level(&text[1..end])
        .into_iter()
        .map(|entry| {
            let key = entry.split(':').next().unwrap_or_default().trim();
            key.trim_start_matches("...").to_owned()
        })
        .collect()
}

/// The arguments each bridge call site passes: `Some(keys)` for an object literal or none at all, `None` for a variable.
fn call_sites(commands: &BTreeSet<String>) -> Vec<(String, PathBuf, Option<Vec<String>>)> {
    let mut out = Vec::new();
    for (file, text) in bridge_files() {
        for command in commands {
            let quoted = format!("\"{command}\"");
            for (at, _) in text.match_indices(&quoted) {
                let after = text[at + quoted.len()..].trim_start();
                let keys = match after.strip_prefix(',').map(str::trim_start) {
                    Some(rest) if rest.starts_with('{') => Some(literal_keys(rest)),
                    Some(rest) if rest.starts_with(')') => Some(vec![]),
                    Some(_) => None,
                    None if after.starts_with(')') => Some(vec![]),
                    None => continue,
                };
                out.push((command.clone(), file.clone(), keys));
            }
        }
    }
    out
}

#[test]
fn every_listed_command_is_registered_and_every_registered_one_listed() {
    let (listed, registered) = (listed(), registered());
    let missing: Vec<&String> = listed.iter().filter(|c| !registered.contains(*c)).collect();
    assert!(missing.is_empty(), "listed in TAURI_COMMANDS.md, not registered: {missing:?}");
    let unlisted: Vec<&String> = registered.iter().filter(|c| !listed.contains(*c) && !UNLISTED.contains(&c.as_str())).collect();
    assert!(unlisted.is_empty(), "registered, not in TAURI_COMMANDS.md: {unlisted:?}");
}

#[test]
fn bridge_call_sites_pass_the_arguments_each_command_takes() {
    let arguments = rust_arguments();
    let registered = registered();
    let sites = call_sites(&registered);
    assert!(sites.len() > 50, "the bridges' call sites were not found ({})", sites.len());
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (command, file, keys) in sites {
        let Some(keys) = keys else { continue };
        checked += 1;
        let params = arguments.get(&command).unwrap_or_else(|| panic!("{command} is registered but no #[tauri::command] fn has that name"));
        let unknown: Vec<&String> = keys.iter().filter(|k| !params.iter().any(|(p, _)| p == *k)).collect();
        let absent: Vec<&String> = params.iter().filter(|(p, optional)| !optional && !keys.contains(p)).map(|(p, _)| p).collect();
        if !unknown.is_empty() || !absent.is_empty() {
            wrong.push(format!("{command} in {}: passes {keys:?}, takes {params:?}", file.display()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(checked > 80, "only {checked} call sites had readable arguments");
}

#[test]
fn argument_lists_are_read_from_literals() {
    assert_eq!(literal_keys("{ id: pluginId, node: node ?? null, cursor }) more"), ["id", "node", "cursor"]);
    assert_eq!(literal_keys("{ input: { job_id: jobId, asset }, ...rest }"), ["input", "rest"]);
    let arguments = rust_arguments();
    assert_eq!(arguments["hardware_learn_assign"], [("device".to_owned(), false), ("mapping".to_owned(), false), ("control".to_owned(), false), ("replace".to_owned(), false)]);
    assert_eq!(arguments["automix_apply"].last(), Some(&("loadLeadMs".to_owned(), true)));
}

/// The bridge sources the checks read: every non-test, non-mock `.ts` file under `src/bridge` and `src/storage`.
fn bridge_files() -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    let mut folders = vec![studio().join("src/bridge"), studio().join("src/storage")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if path.is_dir() && name != "mock" {
                folders.push(path);
            } else if name.ends_with(".ts") && !name.ends_with(".test.ts") && !name.starts_with("mock") {
                let text = read(&path);
                files.push((path, text));
            }
        }
    }
    files
}

/// The command names prefixes of the shell's commands.
const PREFIXES: [&str; 13] = ["analysis_", "automix_", "control_", "document_", "engine_", "hardware_", "library_", "plugins_", "setup_", "source_", "suggest_", "system_", "track_"];

/// The functions the bridges invoke shell commands through (`invoke`, and their `call` and `run` wrappers).
const INVOKERS: [&str; 3] = ["invoke", "call", "run"];

/// Quoted `"<area>://<name>"` literals in `text`.
fn quoted(text: &str, keep: impl Fn(&str) -> bool) -> BTreeSet<String> {
    text.split('"').skip(1).step_by(2).filter(|s| keep(s)).map(str::to_owned).collect()
}

fn is_event(name: &str) -> bool {
    name.split_once("://").is_some_and(|(area, rest)| !area.is_empty() && area.chars().all(|c| c.is_ascii_lowercase()) && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase()))
}

fn is_command(name: &str) -> bool {
    PREFIXES.iter().any(|p| name.starts_with(p)) && name.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

/// The command names `text` passes first to an invoker: `invoke("x"`, `call<T>("x"`, `this.run("x"`.
fn invoked(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (at, _) in text.match_indices("(\"") {
        let Some(name) = text[at + 2..].split('"').next().filter(|name| is_command(name)) else { continue };
        let mut before = text[..at].trim_end();
        if let Some(open) = before.strip_suffix('>').and_then(|head| head.rfind('<')) {
            before = &before[..open];
        }
        if INVOKERS.iter().any(|invoker| before.strip_suffix(invoker).is_some_and(|head| !head.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))) {
            out.insert(name.to_owned());
        }
    }
    out
}

#[test]
fn invoked_commands_are_read_from_invoker_calls_only() {
    let text = r#"invoke("track_prepare", {}); call<Grid>("library_grid_get", {}); this.run("setup_status"); new LibraryError("source_missing"); rerun("track_x");"#;
    assert_eq!(invoked(text), BTreeSet::from(["track_prepare".to_owned(), "library_grid_get".to_owned(), "setup_status".to_owned()]));
}

#[test]
fn every_command_a_bridge_names_is_registered() {
    let registered = registered();
    let mut unknown = Vec::new();
    for (path, text) in bridge_files() {
        for name in invoked(&text) {
            if !registered.contains(&name) {
                unknown.push(format!("{name} in {}", path.display()));
            }
        }
    }
    assert!(unknown.is_empty(), "the bridges invoke commands the shell does not register: {unknown:?}");
}

#[test]
fn the_bridges_listen_to_exactly_the_events_the_shell_emits_and_the_document_lists() {
    let listened: BTreeSet<String> = bridge_files().iter().flat_map(|(_, text)| quoted(text, is_event)).collect();
    let mut emitted = BTreeSet::new();
    for entry in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "rs") && path.file_name().is_some_and(|n| n != "command_parity.rs") {
            let text = read(&path);
            for (at, _) in text.match_indices("emit(\"") {
                let rest = &text[at + "emit(\"".len()..];
                if let Some(name) = rest.split('"').next().filter(|n| is_event(n)) {
                    emitted.insert(name.to_owned());
                }
            }
        }
    }
    let documented: BTreeSet<String> = read(&studio().join("src/bridge/TAURI_COMMANDS.md"))
        .lines()
        .filter_map(|line| line.strip_prefix("Events: "))
        .flat_map(|events| events.split('`').skip(1).step_by(2).filter(|name| is_event(name)).map(str::to_owned).collect::<Vec<_>>())
        .collect();
    assert_eq!(listened, emitted, "events the bridges listen to (left) against those the shell emits (right)");
    assert_eq!(documented, emitted, "events TAURI_COMMANDS.md lists (left) against those the shell emits (right)");
}

#[test]
fn the_main_window_is_granted_every_registered_command_and_no_other() {
    let capability: serde_json::Value = serde_json::from_str(include_str!("../capabilities/default.json")).expect("the capability reads");
    let granted: BTreeSet<String> = capability["permissions"]
        .as_array()
        .expect("its permissions")
        .iter()
        .filter_map(|p| p.as_str()?.strip_prefix("allow-").map(|name| name.replace('-', "_")))
        .collect();
    assert_eq!(granted, registered());
}
