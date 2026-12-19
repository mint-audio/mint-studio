//! rekordbox XML export (docs/library.md, rekordbox XML), and the pieces "Export for club" reuses:
//! the scope's crate tree and track order, one prepared `TRACK` per library track, and the writer.

use super::xml::{escape, open_tag};
use super::{key, location, ExportScope, LostWhat, ReportBuilder, ReportDirection, RekordboxExport, WarningCode};
use crate::cues::load_cues;
use crate::error::{not_found, LibraryError, Result};
use crate::grid::Beats;
use crate::grids::{grid_beats, load_grid};
use crate::host::Host;
use crate::jobs::{self, JobCtl};
use crate::tracks::{load_tracks, FILE_PLUGIN};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{file_name_of, fold, parse_rfc3339};
use crate::{ErrorCode, Library};
use chrono::{Local, TimeZone};
use rusqlite::OptionalExtension;
use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

const CHUNK: usize = 500;

/// A crate tree node as exported.
pub(crate) enum ExportNode {
    Folder { name: String, children: Vec<ExportNode> },
    Playlist { name: String, tracks: Vec<String> },
}

/// What a scope exports: the crate tree part and every track in export order (first appearance
/// in the tree, then the rest by artist, title and path).
pub(crate) struct ScopeTracks {
    pub nodes: Vec<ExportNode>,
    pub tracks: Vec<String>,
    pub smart_crates: u64,
    pub whole_library: bool,
}

/// A saved set as one playlist: its songs' library tracks in song order (a song played twice is
/// listed twice), each found by its source location, else by its content hash. A song whose
/// track is not in the library refuses the export (`not_found`) rather than leave a gap.
fn set_tracks(tx: &Tx, uid: &str) -> Result<ScopeTracks> {
    let found: Option<(String, String)> =
        tx.conn().query_row("SELECT name, arrangement FROM sets WHERE uid = ?1", [uid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((name, arrangement)) = found else { return not_found(format!("no set {uid}")) };
    let arrangement: serde_json::Value =
        serde_json::from_str(&arrangement).map_err(|e| LibraryError::new(ErrorCode::Corrupt, format!("set {uid} is unreadable: {e}")))?;
    let mut playlist = Vec::new();
    let mut missing = 0;
    for song in arrangement["songs"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let by_location: Option<String> = tx
            .conn()
            .prepare_cached("SELECT track FROM track_locations WHERE plugin_id = ?1 AND track_id = ?2 LIMIT 1")?
            .query_row([song["track"]["plugin_id"].as_str().unwrap_or_default(), song["track"]["track_id"].as_str().unwrap_or_default()], |r| r.get(0))
            .optional()?;
        let track = match by_location {
            Some(t) => Some(t),
            None => tx
                .conn()
                .prepare_cached("SELECT uid FROM tracks WHERE content_hash = ?1 LIMIT 1")?
                .query_row([song["track_hash"].as_str().unwrap_or_default()], |r| r.get(0))
                .optional()?,
        };
        match track {
            Some(t) => playlist.push(t),
            None => missing += 1,
        }
    }
    if missing > 0 {
        return not_found(format!("{missing} song(s) of the set \"{name}\" are not in the library; add them first"));
    }
    let mut seen = HashSet::new();
    let tracks = playlist.iter().filter(|t| seen.insert((*t).clone())).cloned().collect();
    Ok(ScopeTracks { nodes: vec![ExportNode::Playlist { name, tracks: playlist }], tracks, smart_crates: 0, whole_library: false })
}

/// The track's local file: the primary location's, else the first other location that has one
/// (`ok` before `missing`), so a source location without a known path whose track also has an
/// `app.mint.studio.file` location (as after a merge) still exports.
pub(crate) fn local_file(track: &Track) -> Option<String> {
    let path = |l: &Location| if l.plugin_id == FILE_PLUGIN { Some(l.track_id.clone()) } else { l.file.as_ref().map(|f| f.path.clone()) };
    let primary = track.locations.iter().filter(|l| l.primary);
    let ok = track.locations.iter().filter(|l| !l.primary && l.status == LocationStatus::Ok);
    let rest = track.locations.iter().filter(|l| !l.primary && l.status != LocationStatus::Ok);
    primary.chain(ok).chain(rest).find_map(path)
}

/// The tracks of a crate (hand order) or smart crate (evaluated now, in its order).
fn node_tracks(tx: &Tx, node: &CrateNode) -> Result<Vec<String>> {
    match node.kind {
        NodeKind::Crate => Ok(tx
            .conn()
            .prepare_cached("SELECT track FROM crate_entries WHERE crate = ?1 ORDER BY position")?
            .query_map([&node.uid], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?),
        NodeKind::Smart => {
            let mut out = Vec::new();
            let mut q = Query { scope: Some(Scope::Crate { crate_: node.uid.clone() }), ..Query::new(500) };
            loop {
                let page = tx.tracks_query(&q)?;
                out.extend(page.tracks.into_iter().map(|t| t.uid));
                match page.next {
                    Some(next) => q.cursor = Some(next),
                    None => return Ok(out),
                }
            }
        }
        NodeKind::Folder => Ok(Vec::new()),
    }
}

/// Resolves a scope: `All`, crate tree `nodes` (each with its subtree, ancestors as folders), plain
/// `tracks` (no tree), or a saved `set` (one playlist named after it, in its song order).
pub(crate) fn scope_tracks(tx: &Tx, scope: &ExportScope) -> Result<ScopeTracks> {
    let (nodes, tracks) = match scope {
        ExportScope::All => (None, None),
        ExportScope::Nodes(n) => (Some(n.as_slice()), None),
        ExportScope::Tracks(t) => (None, Some(t.as_slice())),
        ExportScope::Set(uid) => return set_tracks(tx, uid),
    };
    let tree = tx.crates_tree()?.nodes;
    let mut children: HashMap<Option<String>, Vec<&CrateNode>> = HashMap::new();
    for n in &tree {
        children.entry(n.parent.clone()).or_default().push(n);
    }
    let by_uid: HashMap<&str, &CrateNode> = tree.iter().map(|n| (n.uid.as_str(), n)).collect();
    let whole_library = nodes.is_none() && tracks.is_none();
    let (selected, included): (HashSet<String>, HashSet<String>) = match (nodes, tracks) {
        (_, Some(_)) => (HashSet::new(), HashSet::new()),
        (None, None) => {
            let all: HashSet<String> = tree.iter().map(|n| n.uid.clone()).collect();
            (all.clone(), all)
        }
        (Some(list), None) => {
            let mut selected = HashSet::new();
            let mut included = HashSet::new();
            for uid in list {
                let Some(node) = by_uid.get(uid.as_str()) else { return not_found(format!("no crate {uid}")) };
                let mut stack = vec![node.uid.clone()];
                while let Some(u) = stack.pop() {
                    if let Some(kids) = children.get(&Some(u.clone())) {
                        stack.extend(kids.iter().map(|k| k.uid.clone()));
                    }
                    included.insert(u.clone());
                    selected.insert(u);
                }
                let mut parent = node.parent.clone();
                while let Some(p) = parent {
                    included.insert(p.clone());
                    parent = by_uid.get(p.as_str()).and_then(|n| n.parent.clone());
                }
            }
            (selected, included)
        }
    };
    let mut smart_crates = 0;
    let mut order: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    fn build(
        tx: &Tx,
        parent: Option<String>,
        children: &HashMap<Option<String>, Vec<&CrateNode>>,
        selected: &HashSet<String>,
        included: &HashSet<String>,
        order: &mut Vec<String>,
        seen: &mut HashSet<String>,
        smart: &mut u64,
    ) -> Result<Vec<ExportNode>> {
        let mut out = Vec::new();
        for n in children.get(&parent).map(Vec::as_slice).unwrap_or_default() {
            if !included.contains(&n.uid) {
                continue;
            }
            match n.kind {
                NodeKind::Folder => {
                    let kids = build(tx, Some(n.uid.clone()), children, selected, included, order, seen, smart)?;
                    out.push(ExportNode::Folder { name: n.name.clone(), children: kids });
                }
                _ if selected.contains(&n.uid) => {
                    if n.kind == NodeKind::Smart {
                        *smart += 1;
                    }
                    let tracks = node_tracks(tx, n)?;
                    for t in &tracks {
                        if seen.insert(t.clone()) {
                            order.push(t.clone());
                        }
                    }
                    out.push(ExportNode::Playlist { name: n.name.clone(), tracks });
                }
                _ => {}
            }
        }
        Ok(out)
    }
    let nodes = build(tx, None, &children, &selected, &included, &mut order, &mut seen, &mut smart_crates)?;
    match tracks {
        Some(list) => {
            for uid in list {
                let uid = tx.resolve(uid)?;
                if seen.insert(uid.clone()) {
                    order.push(uid);
                }
            }
        }
        None if whole_library => {
            let mut rest: Vec<(String, String, String, String)> = Vec::new();
            let mut stmt = tx.conn().prepare(
                "SELECT t.uid, t.eff_artist, t.eff_title, coalesce(l.path, CASE WHEN l.plugin_id = ?1 THEN l.track_id END, '')
                 FROM tracks t LEFT JOIN track_locations l ON l.track = t.uid AND l.\"primary\" = 1",
            )?;
            for row in stmt.query_map([FILE_PLUGIN], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))? {
                let (uid, artist, title, path) = row?;
                if !seen.contains(&uid) {
                    rest.push((fold(&artist), fold(&title), path, uid));
                }
            }
            rest.sort();
            order.extend(rest.into_iter().map(|r| r.3));
        }
        None => {}
    }
    Ok(ScopeTracks { nodes, tracks: order, smart_crates, whole_library })
}

/// One `TEMPO`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TempoOut {
    pub marker: GridMarker,
    pub beats_per_bar: u8,
}

/// One `POSITION_MARK`.
#[derive(Debug, Clone)]
pub(crate) struct MarkOut {
    pub kind: u8,
    pub num: i64,
    pub start_ms: f64,
    pub end_ms: Option<f64>,
    pub name: String,
    pub colour: Option<String>,
}

/// A library track ready to write as a `TRACK` (without `TrackID` and `Location`).
pub(crate) struct PreparedTrack {
    pub attrs: Vec<(&'static str, String)>,
    pub tempos: Vec<TempoOut>,
    pub marks: Vec<MarkOut>,
    pub hot_cues_over_8: u64,
    pub active_loop: bool,
    pub has_tags: bool,
    pub cues: Vec<Cue>,
    pub grid_locked: bool,
}

/// Markers that reproduce a beat list: a new marker wherever a beat deviates more than 2 ms from
/// the running constant tempo of the current one.
pub(crate) fn markers_from_beats(beats: &Beats) -> Vec<GridMarker> {
    let s = &beats.secs;
    let n = s.len();
    let mut out = Vec::new();
    if n < 2 {
        return out;
    }
    let mut start = 0;
    loop {
        let mut end = start + 1;
        while end + 1 < n {
            let period = (s[end] - s[start]) / (end - start) as f64;
            let predicted = s[start] + (end + 1 - start) as f64 * period;
            if (s[end + 1] - predicted).abs() > 0.002 {
                break;
            }
            end += 1;
        }
        let period = (s[end] - s[start]) / (end - start) as f64;
        out.push(GridMarker { position_ms: s[start] * 1000.0, bpm: 60.0 / period, beat_in_bar: beats.bib[start] });
        if end + 1 >= n {
            return out;
        }
        start = end;
    }
}

/// The `TEMPO` list of a track: its markers-form override, else markers derived from its
/// beats-form override, else from the analysis grid the host knows.
fn tempos(tx: &Tx, track: &Track, host: Option<&Arc<dyn Host>>) -> Result<(Vec<TempoOut>, bool)> {
    let duration = track.meta.duration_ms.map(|d| d as f64);
    if let Some(g) = load_grid(tx, &track.uid)? {
        let bpb = g.beats_per_bar;
        let markers = match &g.markers {
            Some(m) => m.clone(),
            None => grid_beats(&g, duration).map(|b| markers_from_beats(&b)).unwrap_or_default(),
        };
        return Ok((markers.into_iter().map(|marker| TempoOut { marker, beats_per_bar: bpb }).collect(), g.locked));
    }
    let analysis = match (host, &track.content_hash) {
        (Some(h), Some(hash)) => h.analysis_grid(hash),
        _ => None,
    };
    Ok(match analysis {
        Some(bg) if bg.beats.len() >= 2 => {
            let bpb = bg.beats_per_bar.unwrap_or(4);
            let beats = Beats::from_beats(&bg.beats, bg.downbeat_index, bpb);
            (markers_from_beats(&beats).into_iter().map(|marker| TempoOut { marker, beats_per_bar: bpb }).collect(), false)
        }
        _ => (Vec::new(), false),
    })
}

/// The marks of a cue list (docs/library.md, POSITION_MARK export).
pub(crate) fn marks_for(cues: &[Cue]) -> (Vec<MarkOut>, u64, bool) {
    let mut out = Vec::new();
    let mut memory = Vec::new();
    let mut over_8 = 0;
    let hot_slots: HashSet<u8> = cues.iter().filter(|c| c.kind == CueKind::Hot).filter_map(|c| c.index).filter(|i| *i <= 8).collect();
    let mark = |c: &Cue, kind: u8, num: i64| MarkOut {
        kind,
        num,
        start_ms: c.position_ms,
        end_ms: c.loop_.map(|l| c.position_ms + l.length_ms),
        name: c.name.clone(),
        colour: c.colour.clone(),
    };
    let mut hot: Vec<&Cue> = cues.iter().filter(|c| c.kind == CueKind::Hot).collect();
    hot.sort_by_key(|c| c.index);
    for c in hot {
        let i = c.index.unwrap_or(1);
        if i <= 8 {
            out.push(mark(c, 0, i64::from(i) - 1));
        } else {
            over_8 += 1;
            memory.push(mark(c, 0, -1));
        }
    }
    let mut loops: Vec<&Cue> = cues.iter().filter(|c| c.kind == CueKind::Loop).collect();
    loops.sort_by_key(|c| c.index);
    for c in loops {
        let i = c.index.unwrap_or(1);
        if hot_slots.contains(&i) {
            memory.push(mark(c, 4, -1));
        } else {
            out.push(mark(c, 4, i64::from(i) - 1));
        }
    }
    for c in cues.iter().filter(|c| c.kind == CueKind::Memory) {
        memory.push(mark(c, if c.loop_.is_some() { 4 } else { 0 }, -1));
    }
    memory.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    if let Some(c) = cues.iter().find(|c| c.kind == CueKind::Cue) {
        out.push(mark(c, 3, -1));
        if !memory.iter().any(|m| m.kind == 0 && (m.start_ms - c.position_ms).abs() <= 1.0) {
            out.push(MarkOut { kind: 0, num: -1, start_ms: c.position_ms, end_ms: None, name: String::new(), colour: None });
        }
    }
    out.extend(memory);
    let active = cues.iter().any(|c| c.active_loop);
    (out, over_8, active)
}

/// `Kind` from a file extension.
pub(crate) fn kind_of(path: &str) -> Option<&'static str> {
    let ext = file_name_of(path).rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp3" => "MP3 File",
        "m4a" | "mp4" | "aac" => "M4A File",
        "wav" => "WAV File",
        "aif" | "aiff" => "AIFF File",
        "flac" => "FLAC File",
        _ => return None,
    })
}

fn fmt3(v: f64) -> String {
    let s = format!("{v:.3}");
    if s == "-0.000" {
        "0.000".into()
    } else {
        s
    }
}

/// Prepares one track. `file` is the file `Kind` and `Size` describe.
pub(crate) fn prepare(tx: &Tx, track: &Track, file: &str, host: Option<&Arc<dyn Host>>, tag_names: &HashMap<String, String>, tags_to_comment: bool) -> Result<PreparedTrack> {
    let m = &track.meta;
    let extra = m.extra.clone().unwrap_or_default();
    let artist = if m.artist.trim().is_empty() { crate::UNKNOWN_ARTIST.to_owned() } else { m.artist.clone() };
    let mut a: Vec<(&'static str, String)> = vec![("Name", m.title.clone()), ("Artist", artist)];
    let opt = |a: &mut Vec<(&'static str, String)>, k: &'static str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            a.push((k, v));
        }
    };
    opt(&mut a, "Composer", extra.composer.clone());
    opt(&mut a, "Album", m.album.clone());
    opt(&mut a, "Grouping", extra.grouping.clone());
    opt(&mut a, "Genre", m.genre.clone());
    opt(&mut a, "Kind", kind_of(file).map(str::to_owned));
    let size = std::fs::metadata(file).ok().filter(|md| md.is_file()).map(|md| md.len()).or_else(|| {
        track.locations.iter().find(|l| l.primary).and_then(|l| l.file.as_ref()).map(|f| f.size_bytes)
    });
    opt(&mut a, "Size", size.map(|s| s.to_string()));
    opt(&mut a, "TotalTime", m.duration_ms.map(|d| ((d as f64) / 1000.0).round().to_string()));
    opt(&mut a, "DiscNumber", extra.disc_number.map(|n| n.to_string()));
    opt(&mut a, "TrackNumber", extra.track_number.map(|n| n.to_string()));
    opt(&mut a, "Year", m.year.map(|y| y.to_string()));
    opt(&mut a, "AverageBpm", m.bpm.map(|b| format!("{b:.2}")));
    let added = parse_rfc3339(&track.added_at, "added_at")?;
    opt(&mut a, "DateAdded", Local.timestamp_millis_opt(added).single().map(|d| d.format("%Y-%m-%d").to_string()));
    let mut comment = if track.user.comment.is_empty() { m.source_comment.clone().unwrap_or_default() } else { track.user.comment.clone() };
    let tags: Vec<&str> = track.user.tags.iter().filter_map(|t| tag_names.get(t).map(String::as_str)).collect();
    if tags_to_comment && !tags.is_empty() {
        comment.push_str(&format!(" /* {} */", tags.join(" / ")));
    }
    opt(&mut a, "Comments", Some(comment.trim().to_owned()));
    a.push(("PlayCount", track.stats.play_count.to_string()));
    a.push(("Rating", (u32::from(track.user.rating) * 51).to_string()));
    opt(&mut a, "Remixer", extra.remixer.clone());
    opt(&mut a, "Tonality", m.key.map(|k| key::format(k).to_owned()));
    opt(&mut a, "Label", m.label.clone());
    opt(&mut a, "Mix", extra.mix.clone());
    opt(&mut a, "Colour", track.user.colour.map(|c| format!("0x{:06X}", c.rgb())));
    let (tempos, grid_locked) = tempos(tx, track, host)?;
    let cues = load_cues(tx, &track.uid)?;
    let (marks, hot_cues_over_8, active_loop) = marks_for(&cues);
    Ok(PreparedTrack { attrs: a, tempos, marks, hot_cues_over_8, active_loop, has_tags: !track.user.tags.is_empty(), cues, grid_locked })
}

/// Tag uid → name.
pub(crate) fn tag_names(tx: &Tx) -> Result<HashMap<String, String>> {
    Ok(tx.tags_catalog()?.categories.into_iter().flat_map(|c| c.tags).map(|t| (t.uid, t.name)).collect())
}

/// Counts what the written marks hold.
pub(crate) fn count_marks(report: &mut ReportBuilder, p: &PreparedTrack) {
    for m in &p.marks {
        match (m.kind, m.num) {
            (0, n) if n >= 0 => report.counts.hot_cues += 1,
            (0, _) => report.counts.memory_cues += 1,
            (4, _) => report.counts.loops += 1,
            _ => {}
        }
    }
    if !p.tempos.is_empty() {
        report.counts.grids += 1;
    }
}

pub(crate) fn write_header(out: &mut impl Write, entries: usize) -> std::io::Result<()> {
    writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>")?;
    writeln!(out, "<DJ_PLAYLISTS Version=\"1.0.0\">")?;
    writeln!(out, "  <PRODUCT Name=\"Mint Studio\" Version=\"{}\" Company=\"Mint\"/>", env!("CARGO_PKG_VERSION"))?;
    writeln!(out, "  <COLLECTION Entries=\"{entries}\">")
}

/// Writes one `TRACK` with its `TrackID` and the `Location` of `path`.
pub(crate) fn write_track(out: &mut impl Write, id: usize, path: &str, p: &PreparedTrack) -> std::io::Result<()> {
    let mut attrs: Vec<(&str, String)> = vec![("TrackID", id.to_string())];
    for (k, v) in &p.attrs {
        attrs.push((k, v.clone()));
        if *k == "Rating" {
            attrs.push(("Location", location::encode(path)));
        }
    }
    open_tag(out, 4, "TRACK", &attrs)?;
    if p.tempos.is_empty() && p.marks.is_empty() {
        return writeln!(out, "/>");
    }
    writeln!(out, ">")?;
    for t in &p.tempos {
        let m = t.marker;
        writeln!(out, "      <TEMPO Inizio=\"{}\" Bpm=\"{:.2}\" Metro=\"{}/4\" Battito=\"{}\"/>", fmt3(m.position_ms / 1000.0), m.bpm, t.beats_per_bar, m.beat_in_bar)?;
    }
    for m in &p.marks {
        write!(out, "      <POSITION_MARK Name=\"{}\" Type=\"{}\" Start=\"{}\"", escape(&m.name), m.kind, fmt3(m.start_ms / 1000.0))?;
        if let Some(end) = m.end_ms {
            write!(out, " End=\"{}\"", fmt3(end / 1000.0))?;
        }
        write!(out, " Num=\"{}\"", m.num)?;
        if let Some(c) = m.colour.as_deref().and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()) {
            write!(out, " Red=\"{}\" Green=\"{}\" Blue=\"{}\"", (c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff)?;
        }
        writeln!(out, "/>")?;
    }
    writeln!(out, "    </TRACK>")
}

/// Writes `</COLLECTION>`, the `PLAYLISTS` tree (entries limited to tracks with an id) and the
/// end of the document.
pub(crate) fn write_playlists(out: &mut impl Write, nodes: &[ExportNode], ids: &HashMap<String, usize>, report: &mut ReportBuilder) -> std::io::Result<()> {
    writeln!(out, "  </COLLECTION>")?;
    writeln!(out, "  <PLAYLISTS>")?;
    fn node(out: &mut impl Write, n: &ExportNode, depth: usize, ids: &HashMap<String, usize>, report: &mut ReportBuilder) -> std::io::Result<()> {
        match n {
            ExportNode::Folder { name, children } => {
                report.counts.folders += 1;
                open_tag(out, depth, "NODE", &[("Type", "0".into()), ("Name", name.clone()), ("Count", children.len().to_string())])?;
                if children.is_empty() {
                    return writeln!(out, "/>");
                }
                writeln!(out, ">")?;
                for c in children {
                    node(out, c, depth + 2, ids, report)?;
                }
                writeln!(out, "{:depth$}</NODE>", "", depth = depth)
            }
            ExportNode::Playlist { name, tracks } => {
                report.counts.playlists += 1;
                let keys: Vec<usize> = tracks.iter().filter_map(|t| ids.get(t).copied()).collect();
                report.counts.playlist_entries += keys.len() as u64;
                open_tag(out, depth, "NODE", &[("Name", name.clone()), ("Type", "1".into()), ("KeyType", "0".into()), ("Entries", keys.len().to_string())])?;
                if keys.is_empty() {
                    return writeln!(out, "/>");
                }
                writeln!(out, ">")?;
                for k in keys {
                    writeln!(out, "{:indent$}<TRACK Key=\"{k}\"/>", "", indent = depth + 2)?;
                }
                writeln!(out, "{:depth$}</NODE>", "", depth = depth)
            }
        }
    }
    writeln!(out, "    <NODE Type=\"0\" Name=\"ROOT\" Count=\"{}\">", nodes.len())?;
    for n in nodes {
        node(out, n, 6, ids, report)?;
    }
    writeln!(out, "    </NODE>")?;
    writeln!(out, "  </PLAYLISTS>")?;
    writeln!(out, "</DJ_PLAYLISTS>")
}

/// Records what the export cannot carry for the tracks written.
pub(crate) fn lose_for_track(report: &mut ReportBuilder, tx: &Tx, track: &Track, p: &PreparedTrack, tags_to_comment: bool) -> Result<()> {
    if p.has_tags && !tags_to_comment {
        report.lose(LostWhat::Tags, 1);
    }
    if p.hot_cues_over_8 > 0 {
        report.lose(LostWhat::HotCuesOver8, p.hot_cues_over_8);
        report.warn(WarningCode::HotCueDemoted, format!("Hot cues 9-16 of \"{}\" were written as memory cues", track.meta.title), None, Some(&track.uid));
    }
    if p.active_loop {
        report.lose(LostWhat::ActiveLoop, 1);
    }
    if p.grid_locked {
        report.lose(LostWhat::GridLock, 1);
    }
    report.lose(LostWhat::CueBeats, p.cues.iter().filter(|c| c.position_beats.is_some()).count() as u64);
    if let Some(a) = &track.analysis {
        report.lose(LostWhat::Energy, u64::from(a.energy.is_some()));
        report.lose(LostWhat::Loudness, u64::from(a.loudness_lufs.is_some()));
    }
    report.lose(LostWhat::Stems, u64::from(track.flags.has_stems));
    let edits: i64 = tx.conn().query_row("SELECT count(*) FROM edit_lists WHERE track = ?1", [&track.uid], |r| r.get(0))?;
    report.lose(LostWhat::EditLists, edits as u64);
    Ok(())
}

/// Library-wide things a whole-library export leaves out.
pub(crate) fn lose_library_wide(report: &mut ReportBuilder, tx: &Tx) -> Result<()> {
    for (what, table) in [(LostWhat::Clips, "clips"), (LostWhat::PadPresets, "pad_presets"), (LostWhat::Sets, "sets"), (LostWhat::History, "history_sessions")] {
        let n: i64 = tx.conn().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        report.lose(what, n as u64);
    }
    Ok(())
}

pub(crate) fn start(lib: &Library, input: &RekordboxExport) -> Result<jobs::JobArg> {
    let path = super::absolute(&input.path, "path")?;
    input.scope.check()?;
    // An unknown crate, track or set is refused before the job starts.
    lib.read(|tx| scope_tracks(tx, &input.scope).map(drop))?;
    let ctl = jobs::begin(lib, JobKind::RekordboxExport, &path.to_string_lossy(), None)?;
    let input = input.clone();
    jobs::spawn(lib, ctl, move |lib, ctl| run(lib, ctl, &input, &path).map(Some))
}

fn run(lib: &Library, ctl: &JobCtl, input: &RekordboxExport, path: &Path) -> Result<String> {
    let mut report = ReportBuilder::new(ReportDirection::Export, path.to_string_lossy().into_owned());
    let host = lib.host();
    let tags_to_comment = input.tags_to_comment.unwrap_or(false);
    let part = path.with_extension("xml.part");
    lib.read(|tx| {
        report = ReportBuilder::new(ReportDirection::Export, path.to_string_lossy().into_owned());
        let scope = scope_tracks(tx, &input.scope)?;
        report.lose(LostWhat::SmartCrateRules, scope.smart_crates);
        if scope.whole_library {
            lose_library_wide(&mut report, tx)?;
        }
        let names = tag_names(tx)?;
        // Which tracks have a local file decides the entry count, so load them first, a chunk at
        // a time.
        let mut local: Vec<String> = Vec::with_capacity(scope.tracks.len());
        for chunk in scope.tracks.chunks(CHUNK) {
            for t in load_tracks(tx, chunk)? {
                if local_file(&t).is_some() {
                    local.push(t.uid);
                } else {
                    report.lose(LostWhat::RemoteTracks, 1);
                }
            }
        }
        jobs::progress(lib, ctl, |p| p.total = Some(local.len() as u64));
        let file = std::fs::File::create(&part).map_err(|e| LibraryError::new(ErrorCode::IoFailed, format!("cannot write {}: {e}", part.display())))?;
        let mut out = BufWriter::new(file);
        write_header(&mut out, local.len())?;
        let mut ids: HashMap<String, usize> = HashMap::with_capacity(local.len());
        for chunk in local.chunks(CHUNK) {
            if ctl.cancelled() {
                return Err(LibraryError::new(ErrorCode::Cancelled, "cancelled"));
            }
            for t in load_tracks(tx, chunk)? {
                let Some(file) = local_file(&t) else { continue };
                let p = prepare(tx, &t, &file, host.as_ref(), &names, tags_to_comment)?;
                let id = ids.len() + 1;
                write_track(&mut out, id, &file, &p)?;
                ids.insert(t.uid.clone(), id);
                report.counts.tracks += 1;
                if !Path::new(&file).is_file() {
                    report.counts.tracks_file_missing += 1;
                }
                count_marks(&mut report, &p);
                lose_for_track(&mut report, tx, &t, &p, tags_to_comment)?;
            }
            jobs::progress(lib, ctl, |p| p.done = ids.len() as u64);
        }
        write_playlists(&mut out, &scope.nodes, &ids, &mut report)?;
        out.into_inner().map_err(|e| LibraryError::new(ErrorCode::IoFailed, format!("cannot write {}: {e}", part.display())))?.sync_all()?;
        Ok(())
    })
    .inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    std::fs::rename(&part, path)?;
    let report = report.finish();
    super::write_report(&lib.paths().dir.join("reports"), "rekordbox-export", &report)
}
