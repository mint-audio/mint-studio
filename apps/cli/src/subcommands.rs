//! Each subcommand as its fixed registry commands (docs/control.md, The `mint` CLI table).

use std::path::Path;

use serde_json::{json, Map, Value};

use mint_studio_control::{Domain, ErrorBody, ErrorCode, Registry, Request};

use crate::cli::{BuildArgs, Cli, Command, CrateCommand, LibraryCommand, SetCommand, SourceCommand, StemsCommand, TrackCommand};
use crate::resolve::{self, is_uid};
use crate::session::{data_dir, Session};

/// Runs the command line; answers the exit code.
pub fn run(cli: Cli) -> u8 {
    let dir = data_dir(cli.data_dir.as_deref());
    if let Command::Mcp(args) = cli.command {
        return Session::serve_mcp(dir, cli.headless, args.allow_write, cli.allow_live, args.grants);
    }
    let mut session = Session::open(dir, cli.json, cli.headless, cli.allow_live, cli.detach);
    dispatch(&mut session, cli.command);
    session.exit_code()
}

fn invalid(message: impl Into<String>, param: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::InvalidParams, message).with_param(param)
}

/// A JSON argument; a malformed one is refused as `invalid_params` for `command`.
fn json_arg(session: &mut Session, command: &str, param: &str, text: &str) -> Option<Value> {
    match serde_json::from_str(text) {
        Ok(value) => Some(value),
        Err(e) => {
            session.refuse(command, invalid(format!("{param} is not JSON: {e}"), param));
            None
        }
    }
}

/// An object of the params that are set.
fn params(pairs: &[(&str, Option<Value>)]) -> Value {
    let mut out = Map::new();
    for (key, value) in pairs {
        if let Some(value) = value {
            out.insert((*key).to_owned(), value.clone());
        }
    }
    Value::Object(out)
}

fn some_if(flag: bool) -> Option<Value> {
    flag.then_some(json!(true))
}

fn tracks_or_refuse(session: &mut Session, command: &str, raws: &[String], add: bool) -> Option<Vec<String>> {
    match resolve::tracks(session, raws, add) {
        Ok(uids) => Some(uids),
        Err(error) => {
            session.refuse(command, error);
            None
        }
    }
}

fn crates_or_refuse(session: &mut Session, command: &str, raws: &[String]) -> Option<Vec<String>> {
    raws.iter().map(|raw| resolve::crate_uid(session, command, raw)).collect()
}

/// `field` or `field:desc` as a sort spec.
fn sort_spec(text: &str) -> Value {
    match text.split_once(':') {
        Some((field, dir)) => json!({"field": field, "dir": dir}),
        None => json!({"field": text, "dir": "asc"}),
    }
}

/// A rule tree from a group or a single rule.
fn rule_group(rule: Value) -> Value {
    if rule.get("rules").is_some() {
        rule
    } else {
        json!({"match": "all", "rules": [rule]})
    }
}

fn dispatch(session: &mut Session, command: Command) {
    match command {
        Command::Commands { namespace, text } => {
            session.call("app.commands", params(&[("namespace", namespace.map(Value::from)), ("text", text.map(Value::from))]));
        }
        Command::Describe { id } => {
            session.call("app.describe", json!({"id": id}));
        }
        Command::Library(sub) => library(session, sub),
        Command::Crate(sub) => crates(session, sub),
        Command::Track(sub) => track(session, sub),
        Command::Analyze(args) => {
            let what = if args.all {
                Some(("all", json!(true)))
            } else if let Some(raw) = &args.crate_ {
                resolve::crate_uid(session, "analysis.run", raw).map(|uid| ("crate", json!(uid)))
            } else {
                tracks_or_refuse(session, "analysis.run", &resolve::expand(&args.tracks), true).map(|uids| ("tracks", json!(uids)))
            };
            if let Some((key, value)) = what {
                let mut p = params(&[("jobs", args.jobs.map(Value::from)), ("force", some_if(args.force))]);
                p[key] = value;
                session.call("analysis.run", p);
            }
        }
        Command::Stems(sub) => stems(session, sub),
        Command::Source(sub) => {
            let (command, plugin_id, dir) = match sub {
                SourceCommand::Grant { plugin_id, dir } => ("library.source.grant", plugin_id, dir),
                SourceCommand::Revoke { plugin_id, dir } => ("library.source.revoke", plugin_id, dir),
            };
            let answered = session.call(command, json!({"plugin_id": plugin_id, "path": resolve::absolute(&dir)}));
            if command == "library.source.grant" && answered.is_some_and(|a| a["enabled"] == json!(false)) {
                session.note(&format!("{plugin_id} is off, so it does not read the folder yet: turn it on in the app, under Settings > Plugins."));
            }
        }
        Command::Suggest(args) => {
            let track = match &args.track {
                Some(raw) => match tracks_or_refuse(session, "library.suggest", std::slice::from_ref(raw), false) {
                    Some(uids) => uids.into_iter().next(),
                    None => return,
                },
                None => None,
            };
            let crate_uid = match &args.crate_ {
                Some(raw) => match resolve::crate_uid(session, "library.suggest", raw) {
                    Some(uid) => Some(uid),
                    None => return,
                },
                None => None,
            };
            session.call(
                "library.suggest",
                params(&[
                    ("track", track.map(Value::from)),
                    ("deck", args.deck.map(Value::from)),
                    ("crate", crate_uid.map(Value::from)),
                    ("limit", args.limit.map(Value::from)),
                    ("direction", args.direction.map(Value::from)),
                    ("bold", args.bold.map(Value::from)),
                    ("require_stems", some_if(args.require_stems)),
                ]),
            );
        }
        Command::Set(sub) => set(session, sub),
        Command::Render(args) => {
            let Some(track) = tracks_or_refuse(session, "export.track", std::slice::from_ref(&args.track), false).and_then(|t| t.into_iter().next()) else { return };
            let edit = match &args.edit {
                Some(raw) => match edit_uid(session, &track, raw) {
                    Some(uid) => Some(uid),
                    None => return,
                },
                None => None,
            };
            let rendered = session.call(
                "export.track",
                params(&[
                    ("track", Some(json!(track))),
                    ("edit", edit.map(Value::from)),
                    ("path", Some(json!(resolve::absolute(&args.output)))),
                    ("sample_rate", args.rate.and_then(|r| r.parse::<u64>().ok()).map(Value::from)),
                    ("bit_depth", args.bits.and_then(|b| b.parse::<u64>().ok()).map(Value::from)),
                ]),
            );
            if rendered.is_some_and(|r| r["stems"] == json!(false)) {
                session.note("Rendered from the full mix: the track has no stems, and no stem model and runtime are installed to make them. Run `mint stems setup` to render from stems.");
            }
        }
        Command::Run { command, dry_run } => run_one(session, &command, dry_run),
        Command::Script { file } => script(session, &file),
        Command::Mcp(_) => unreachable!("mint mcp is served before a session opens"),
    }
}

fn library(session: &mut Session, sub: LibraryCommand) {
    match sub {
        LibraryCommand::Scan { plugin_id, full } => {
            session.call("library.scan", params(&[("plugin_id", plugin_id.map(Value::from)), ("full", some_if(full))]));
        }
        LibraryCommand::Search { text, filter, sort, limit, crate_ } => {
            let mut query = json!({"limit": limit});
            if let Some(text) = text {
                query["text"] = json!(text);
            }
            if let Some(filter) = filter {
                let Some(rule) = json_arg(session, "library.search", "/query/filter", &filter) else { return };
                query["filter"] = rule_group(rule);
            }
            if let Some(sort) = sort {
                query["sort"] = json!([sort_spec(&sort)]);
            }
            if let Some(raw) = crate_ {
                let Some(uid) = resolve::crate_uid(session, "library.search", &raw) else { return };
                query["scope"] = json!({"crate": uid});
            }
            session.call("library.search", json!({"query": query}));
        }
        LibraryCommand::Show { tracks } => {
            if let Some(uids) = tracks_or_refuse(session, "track.show", &tracks, false) {
                session.call("track.show", json!({"uids": uids}));
            }
        }
        LibraryCommand::ImportRekordbox { xml, on_conflict, map, offset_ms, keep_analysis_grids, into } => {
            let mut path_map = Vec::new();
            for pair in &map {
                match pair.split_once('=') {
                    Some((from, to)) => path_map.push(json!({"from": from, "to": resolve::absolute(Path::new(to))})),
                    None => return session.refuse("library.import_rekordbox", invalid(format!("--map {pair} is not <from>=<to>"), "/path_map")),
                }
            }
            let into = match into {
                Some(raw) => match resolve::crate_uid(session, "library.import_rekordbox", &raw) {
                    Some(uid) => Some(json!(uid)),
                    None => return,
                },
                None => None,
            };
            session.call(
                "library.import_rekordbox",
                params(&[
                    ("path", Some(json!(resolve::absolute(&xml)))),
                    ("on_conflict", on_conflict.map(|c| json!(c.replace('-', "_")))),
                    ("path_map", (!path_map.is_empty()).then(|| json!(path_map))),
                    ("offset_ms", offset_ms.map(Value::from)),
                    ("grids", keep_analysis_grids.then(|| json!("keep_analysis"))),
                    ("into_folder", into),
                ]),
            );
        }
        LibraryCommand::ExportRekordbox { xml, crates, tags_to_comment } => {
            let Some(scope) = scope_of(session, "library.export_rekordbox", &crates) else { return };
            session.call("library.export_rekordbox", params(&[("path", Some(json!(resolve::absolute(&xml)))), ("scope", Some(scope)), ("tags_to_comment", some_if(tags_to_comment))]));
        }
        LibraryCommand::ExportClub { target, crates, profile, render_edits, skip_unsupported } => {
            let Some(scope) = scope_of(session, "export.club", &crates) else { return };
            session.call(
                "export.club",
                params(&[
                    ("target", Some(json!(resolve::absolute(&target)))),
                    ("scope", Some(scope)),
                    ("profile", profile.map(Value::from)),
                    ("render_edits", some_if(render_edits)),
                    ("skip_unsupported", some_if(skip_unsupported)),
                ]),
            );
        }
    }
}

/// `"all"`, or `{nodes}` of the named crates.
fn scope_of(session: &mut Session, command: &str, crates: &[String]) -> Option<Value> {
    if crates.is_empty() {
        return Some(json!("all"));
    }
    crates_or_refuse(session, command, crates).map(|nodes| json!({"nodes": nodes}))
}

/// The uid of the crate tree node at a path, creating missing folders (and the last node as `kind`) when `create`.
fn ensure_path(session: &mut Session, path: &str, kind: &str) -> Option<Value> {
    let tree = session.read("crate.create", "crate.list", json!({}))?;
    let mut nodes = tree["nodes"].as_array().cloned().unwrap_or_default();
    let names: Vec<&str> = path.split('/').filter(|n| !n.is_empty()).collect();
    let Some((last, folders)) = names.split_last() else {
        session.refuse("crate.create", invalid("the crate path is empty", "/name"));
        return None;
    };
    let mut parent = Value::Null;
    for (depth, name) in folders.iter().enumerate() {
        let sub = names[..=depth].join("/");
        match resolve::node_at(&nodes, &sub) {
            Ok(Some(node)) => parent = node["uid"].clone(),
            Ok(None) => {
                let created = session.call("crate.create", json!({"name": name, "kind": "folder", "parent": parent}))?;
                parent = created["uid"].clone();
                nodes.push(created);
            }
            Err(error) => {
                session.refuse("crate.create", error);
                return None;
            }
        }
    }
    Some(json!({"parent": parent, "name": last, "kind": kind}))
}

fn crates(session: &mut Session, sub: CrateCommand) {
    match sub {
        CrateCommand::List => {
            session.call("crate.list", json!({}));
        }
        CrateCommand::Create { path, folder } => {
            if let Some(p) = ensure_path(session, &path, if folder { "folder" } else { "crate" }) {
                session.call("crate.create", p);
            }
        }
        CrateCommand::Add { crate_, tracks } => membership(session, "crate.add", &crate_, &tracks),
        CrateCommand::Remove { crate_, tracks } => membership(session, "crate.remove", &crate_, &tracks),
        CrateCommand::Smart { path, rule, limit, sort } => {
            let Some(rule) = json_arg(session, "crate.create_smart", "/smart/rules", &rule) else { return };
            let mut smart = json!({"rules": rule_group(rule)});
            if let (Some(count), Some(sort)) = (limit, sort) {
                smart["limit"] = json!({"count": count, "sort": [sort_spec(&sort)]});
            }
            let Some(tree) = session.read("crate.create_smart", "crate.list", json!({})) else { return };
            let nodes = tree["nodes"].as_array().cloned().unwrap_or_default();
            match resolve::node_at(&nodes, &path) {
                Ok(Some(node)) => {
                    session.call("crate.rules", json!({"uid": node["uid"], "smart": smart}));
                }
                Ok(None) => {
                    if let Some(p) = ensure_path(session, &path, "smart") {
                        session.call("crate.create_smart", json!({"name": p["name"], "parent": p["parent"], "smart": smart}));
                    }
                }
                Err(error) => session.refuse("crate.create_smart", error),
            }
        }
        CrateCommand::Build(args) => build(session, args),
    }
}

fn membership(session: &mut Session, command: &str, crate_raw: &str, tracks: &[String]) {
    let Some(crate_uid) = resolve::crate_uid(session, command, crate_raw) else { return };
    if let Some(uids) = tracks_or_refuse(session, command, tracks, false) {
        session.call(command, json!({"crate": crate_uid, "tracks": uids}));
    }
}

fn build(session: &mut Session, args: BuildArgs) {
    let source = if !args.tracks.is_empty() {
        tracks_or_refuse(session, "crate.build", &args.tracks, false).map(|uids| ("tracks", json!(uids)))
    } else if let Some(query) = &args.query {
        json_arg(session, "crate.build", "/query", query).map(|q| ("query", q))
    } else {
        let seed = args.chain.as_deref().unwrap_or_default();
        let Some(seed) = tracks_or_refuse(session, "crate.build", &[seed.to_owned()], false).and_then(|t| t.into_iter().next()) else { return };
        let from = match &args.from {
            Some(raw) => match resolve::crate_uid(session, "crate.build", raw) {
                Some(uid) => Some(json!(uid)),
                None => return,
            },
            None => None,
        };
        Some((
            "chain",
            params(&[("seed", Some(json!(seed))), ("length", args.length.map(Value::from)), ("from_crate", from), ("direction", args.direction.map(Value::from)), ("bold", args.bold.map(Value::from))]),
        ))
    };
    let Some((key, value)) = source else { return };
    let Some(p) = ensure_path(session, &args.path, "crate") else { return };
    let mut p = json!({"name": p["name"], "parent": p["parent"]});
    p[key] = value;
    session.call("crate.build", p);
}

/// A `category/tag` name as its parts; anything else is refused at `pointer`.
fn tag_name<'a>(session: &mut Session, name: &'a str, pointer: &str) -> Option<(&'a str, &'a str)> {
    let parts = name.split_once('/');
    if parts.is_none() {
        session.refuse("track.tag", invalid(format!("{name} is not <category>/<tag>"), pointer));
    }
    parts
}

fn same(a: &Value, b: &str) -> bool {
    a.as_str().is_some_and(|a| a.to_lowercase() == b.to_lowercase())
}

/// The catalog's category named `category` and, in it, the tag named `tag`.
fn find_tag(catalog: &Value, category: &str, tag: &str) -> (Option<Value>, Option<String>) {
    let found = catalog["categories"].as_array().into_iter().flatten().find(|c| same(&c["name"], category)).cloned();
    let uid = found.as_ref().and_then(|c| c["tags"].as_array().into_iter().flatten().find(|t| same(&t["name"], tag))?["uid"].as_str().map(str::to_owned));
    (found, uid)
}

/// Tag uids of existing `category/tag` names (`--remove`); an unknown one is refused at `pointer`.
fn existing_tags(session: &mut Session, catalog: &Value, names: &[String], pointer: &str) -> Option<Vec<String>> {
    let mut uids = Vec::new();
    for name in names {
        let (category, tag) = tag_name(session, name, pointer)?;
        match find_tag(catalog, category, tag) {
            (_, Some(uid)) => uids.push(uid),
            (None, None) => {
                session.refuse("track.tag", ErrorBody::failed(Domain::Library, "not_found", format!("no tag category {category}")).with_param(pointer));
                return None;
            }
            (Some(_), None) => {
                session.refuse("track.tag", ErrorBody::failed(Domain::Library, "not_found", format!("no tag {name}")).with_param(pointer));
                return None;
            }
        }
    }
    Some(uids)
}

/// Tag uids of `category/tag` names (`--add`), creating missing categories and tags.
fn ensure_tags(session: &mut Session, mut catalog: Value, names: &[String]) -> Option<Vec<String>> {
    let mut uids = Vec::new();
    for name in names {
        let (category, tag) = tag_name(session, name, "/add")?;
        let category_uid = match find_tag(&catalog, category, tag) {
            (_, Some(uid)) => {
                uids.push(uid);
                continue;
            }
            (Some(found), None) => found["uid"].clone(),
            (None, None) => session.call("library.tag.category.create", json!({"name": category}))?["uid"].clone(),
        };
        let created = session.call("library.tag.create", json!({"category": category_uid, "name": tag}))?;
        uids.push(created["uid"].as_str().unwrap_or_default().to_owned());
        catalog = session.read("track.tag", "library.tags", json!({}))?;
    }
    Some(uids)
}

fn track(session: &mut Session, sub: TrackCommand) {
    match sub {
        TrackCommand::Tag { tracks, add, remove } => {
            let Some(uids) = tracks_or_refuse(session, "track.tag", &tracks, false) else { return };
            let Some(catalog) = session.read("track.tag", "library.tags", json!({})) else { return };
            // Every --remove name must exist before any --add tag is created.
            let Some(remove) = existing_tags(session, &catalog, &remove, "/remove") else { return };
            if add.iter().any(|name| tag_name(session, name, "/add").is_none()) {
                return;
            }
            let Some(add) = ensure_tags(session, catalog, &add) else { return };
            session.call("track.tag", json!({"uids": uids, "add": add, "remove": remove}));
        }
        TrackCommand::Rate { args } => {
            let (rating, tracks) = args.split_last().expect("clap requires two arguments");
            let Ok(rating) = rating.parse::<u8>().map_err(drop).and_then(|r| if r <= 5 { Ok(r) } else { Err(()) }) else {
                return session.refuse("track.rate", invalid(format!("{rating} is not a rating 0-5"), "/rating"));
            };
            if let Some(uids) = tracks_or_refuse(session, "track.rate", tracks, false) {
                session.call("track.rate", json!({"uids": uids, "rating": rating}));
            }
        }
        TrackCommand::Cues { track, set } => {
            let Some(uid) = tracks_or_refuse(session, "track.cues", &[track], false).and_then(|t| t.into_iter().next()) else { return };
            match set {
                None => {
                    session.call("track.cues", json!({"track": uid}));
                }
                Some(text) => {
                    let Some(mut cues) = json_arg(session, "track.cues.put", "/cues", &text) else { return };
                    if cues.is_array() {
                        cues = json!({"track": uid, "cues": cues});
                    } else if cues.get("track").is_none() {
                        cues["track"] = json!(uid);
                    }
                    session.call("track.cues.put", json!({"cues": cues}));
                }
            }
        }
        TrackCommand::Edit { track, name, bars, uid } => {
            const COMMAND: &str = "track.edit.put";
            let Some(track) = tracks_or_refuse(session, COMMAND, &[track], false).and_then(|t| t.into_iter().next()) else { return };
            let mut spans = Vec::with_capacity(bars.len());
            for (i, raw) in bars.iter().enumerate() {
                match bar_span(raw) {
                    Some(span) => spans.push(span),
                    None => return session.refuse(COMMAND, invalid(format!("--bars {raw} is not <first bar>:<bar count>, both from 1"), &format!("/edit/regions/{i}"))),
                }
            }
            let Some((beats_per_bar, downbeat)) = track_bars(session, COMMAND, &track) else { return };
            let regions: Vec<Value> = spans
                .iter()
                .map(|(first, count)| json!({"source_beat": downbeat + (first - 1) * beats_per_bar, "beats": count * beats_per_bar}))
                .collect();
            let edit = params(&[
                ("uid", uid.map(Value::from)),
                ("track", Some(json!(track))),
                ("name", Some(json!(name))),
                ("beats_per_bar", Some(json!(beats_per_bar))),
                ("regions", Some(json!(regions))),
            ]);
            session.call(COMMAND, json!({"edit": edit}));
        }
    }
}

/// `--bars <first>:<count>`, both from 1.
fn bar_span(raw: &str) -> Option<(u64, u64)> {
    let (first, count) = raw.split_once(':')?;
    let (first, count) = (first.trim().parse::<u64>().ok()?, count.trim().parse::<u64>().ok()?);
    (first >= 1 && count >= 1).then_some((first, count))
}

/// Where the bars of `track`'s effective grid start (docs/library.md, Edit lists): `(beats_per_bar, beat index of
/// the first downbeat)` of its grid override, else of its analysis.
fn track_bars(session: &mut Session, command: &str, track: &str) -> Option<(u64, u64)> {
    let grid = session.read(command, "track.grid", json!({"track": track}))?;
    if !grid.is_null() {
        return match (grid["beats_per_bar"].as_u64(), grid["downbeat_index"].as_u64()) {
            (Some(bpb), Some(downbeat)) if grid["beats"].is_array() => Some((bpb, downbeat)),
            _ => {
                let message = "the track's grid override is tempo markers, whose bars the CLI does not count; give the regions in source beats with track.edit.put";
                session.refuse(command, invalid(message, "/edit/regions"));
                None
            }
        };
    }
    let shown = session.read(command, "track.show", json!({"uids": [track]}))?;
    let analysis = &shown["tracks"][0]["analysis"];
    match (analysis["beats_per_bar"].as_u64(), analysis["downbeat_index"].as_u64()) {
        (Some(bpb), Some(downbeat)) => Some((bpb, downbeat)),
        _ => {
            session.refuse(command, ErrorBody::failed(Domain::Library, "invalid_argument", "the track has no beat grid to count bars on; analyse it first"));
            None
        }
    }
}

fn stems(session: &mut Session, sub: StemsCommand) {
    match sub {
        StemsCommand::Status => {
            session.call("stems.status", json!({}));
        }
        StemsCommand::Setup { model, analysis, accept_license } => {
            let request = params(&[("model_id", model.map(Value::from)), ("analysis", some_if(analysis))]);
            let Some(plan) = session.call("stems.setup.plan", request.clone()) else { return };
            for step in plan["steps"].as_array().into_iter().flatten() {
                if step["state"] != json!("needs_consent") {
                    continue;
                }
                let spdx = step["license"]["spdx"].clone();
                if !accept_license {
                    // The plan's response (printed above) carries the licence; nothing ran that could answer for it.
                    let url = step["license"]["url"].as_str().unwrap_or_default();
                    session.note(&format!("{} is licensed {} ({url}); Mint Studio has not verified this licence. Read it, then run again with --accept-license.", step["asset"]["id"].as_str().unwrap_or_default(), spdx.as_str().unwrap_or_default()));
                    session.fail(1);
                    return;
                }
                if session.call("stems.setup.consent", json!({"asset": step["asset"], "spdx": spdx})).is_none() {
                    return;
                }
            }
            if plan["steps"].as_array().into_iter().flatten().any(|step| step["state"] == json!("blocked")) {
                // The plan's response (printed above) says why each blocked step cannot run.
                session.note("Nothing was installed: a step is blocked (see the plan above). Resolve it, then run `mint stems setup` again.");
                session.fail(1);
                return;
            }
            session.call("stems.setup.install", request);
        }
        StemsCommand::Split(args) => {
            let what = match &args.crate_ {
                Some(raw) => resolve::crate_uid(session, "stems.split", raw).map(|uid| ("crate", json!(uid))),
                None => tracks_or_refuse(session, "stems.split", &resolve::expand(&args.tracks), true).map(|uids| ("tracks", json!(uids))),
            };
            if let Some((key, value)) = what {
                let mut p = params(&[("model_id", args.model.map(Value::from)), ("analyze", some_if(args.analyze))]);
                p[key] = value;
                session.call("stems.split", p);
            }
        }
    }
}

/// A set argument: a uid, or the name of exactly one set.
fn set_uid(session: &mut Session, command: &str, raw: &str) -> Option<String> {
    if is_uid(raw) {
        return Some(raw.to_owned());
    }
    let sets = session.read(command, "set.list", json!({}))?;
    let named: Vec<&Value> = sets["sets"].as_array().into_iter().flatten().filter(|s| s["name"] == json!(raw)).collect();
    match named.as_slice() {
        [one] => one["uid"].as_str().map(str::to_owned),
        [] => {
            session.refuse(command, ErrorBody::failed(Domain::Library, "not_found", format!("no set {raw}")));
            None
        }
        _ => {
            session.refuse(command, invalid(format!("more than one set is named {raw}; give its uid"), "/uid"));
            None
        }
    }
}

/// An edit list of a track by uid or name.
fn edit_uid(session: &mut Session, track: &str, raw: &str) -> Option<String> {
    if is_uid(raw) {
        return Some(raw.to_owned());
    }
    let lists = session.read("export.track", "track.edits", json!({"track": track}))?;
    let named: Vec<&Value> = lists["edit_lists"].as_array().into_iter().flatten().filter(|l| l["name"] == json!(raw)).collect();
    match named.as_slice() {
        [one] => one["uid"].as_str().map(str::to_owned),
        [] => {
            session.refuse("export.track", ErrorBody::failed(Domain::Library, "not_found", format!("the track has no edit list {raw}")));
            None
        }
        _ => {
            session.refuse("export.track", invalid(format!("more than one edit list is named {raw}; give its uid"), "/edit"));
            None
        }
    }
}

fn set(session: &mut Session, sub: SetCommand) {
    match sub {
        SetCommand::Plan(args) => {
            let what = match &args.crate_ {
                Some(raw) => resolve::crate_uid(session, "set.plan", raw).map(|uid| ("crate", json!(uid))),
                None => tracks_or_refuse(session, "set.plan", &args.tracks, false).map(|uids| ("tracks", json!(uids))),
            };
            let Some((key, value)) = what else { return };
            let options = match &args.options {
                Some(text) => match json_arg(session, "set.plan", "/options", text) {
                    Some(options) => Some(options),
                    None => return,
                },
                None => None,
            };
            let mut p = params(&[("name", Some(json!(args.name))), ("options", options), ("seed", args.seed.map(Value::from))]);
            p[key] = value;
            session.call("set.plan", p);
        }
        SetCommand::Show { set } => {
            if let Some(uid) = set_uid(session, "set.show", &set) {
                session.call("set.show", json!({"uid": uid}));
            }
        }
        SetCommand::Render { set, output, rate, bits } => {
            if let Some(uid) = set_uid(session, "export.set", &set) {
                session.call(
                    "export.set",
                    params(&[
                        ("uid", Some(json!(uid))),
                        ("path", Some(json!(resolve::absolute(&output)))),
                        ("sample_rate", rate.and_then(|r| r.parse::<u64>().ok()).map(Value::from)),
                        ("bit_depth", bits.and_then(|b| b.parse::<u64>().ok()).map(Value::from)),
                    ]),
                );
            }
        }
    }
}

/// `mint run -c '<command> [<params json>]'`.
fn run_one(session: &mut Session, text: &str, dry_run: bool) {
    let text = text.trim();
    let (command, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let params = match rest.trim() {
        "" => None,
        json => match json_arg(session, command, "", json) {
            Some(params) => Some(params),
            None => return,
        },
    };
    let detach = session.detach && Registry::shipped().get(command).is_some_and(|s| s.job);
    let response = session.send(Request { command: command.to_owned(), params, dry_run, detach, ..Request::default() });
    session.emit(&response);
}

/// `mint script <file | ->`: the file's requests (one per non-empty line, `#` comments) as one `app.script`.
fn script(session: &mut Session, file: &str) {
    let text = if file == "-" {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map(|_| text)
    } else {
        std::fs::read_to_string(file)
    };
    let text = match text {
        Ok(text) => text,
        Err(e) => return session.refuse("app.script", invalid(format!("{file}: {e}"), "/requests")),
    };
    let mut requests = Vec::new();
    let mut lines = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line_no = n as u32 + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(request) => {
                requests.push(request);
                lines.push(line_no);
            }
            Err(e) => return session.refuse("app.script", ErrorBody::new(ErrorCode::ScriptInvalid, format!("line {line_no}: not JSON: {e}")).with_line(line_no)),
        }
    }
    let mut response = session.send(Request::new("app.script", json!({"requests": requests})));
    // The executor counts requests; the file's own line numbers are what its author sees.
    if let Some(error) = response.error.as_mut() {
        if let Some(index) = error.line {
            error.line = (index as usize).checked_sub(1).and_then(|i| lines.get(i)).copied().or(Some(index));
        }
    }
    session.emit(&response);
}
