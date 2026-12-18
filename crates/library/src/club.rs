//! "Export for club" (docs/library.md, Export for club): copies the scope's audio to a folder or
//! stick, optionally renders edit lists through the host, and writes `rekordbox.xml` pointing at
//! the copies plus `export-report.json`. It never deletes anything on the target, and a second run
//! finds what the first copied (`up_to_date`).

use crate::audio::{music_facts, Codec};
use crate::error::{err, invalid, ErrorCode, LibraryError, Result};
use crate::grid::Beats;
use crate::grids::{grid_beats, load_grid};
use crate::host::{Host, RenderEdit};
use crate::jobs::{self, JobArg, JobCtl};
use crate::rekordbox::export::{self as rbx, ExportNode, PreparedTrack, TempoOut};
use crate::rekordbox::{ReportBuilder, ReportDirection};
use crate::tracks::{load_track, load_tracks, FILE_PLUGIN};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{ms_to_rfc3339, now_ms};
use crate::volume::{self, Volume};
use crate::Library;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// `club_export` `scope`: `"all"`, `{nodes}` or `{tracks}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "Value")]
pub enum ClubScope {
    All,
    Nodes(Vec<String>),
    Tracks(Vec<String>),
}

impl TryFrom<Value> for ClubScope {
    type Error = String;
    fn try_from(v: Value) -> std::result::Result<Self, String> {
        let list = |v: Value| serde_json::from_value::<Vec<String>>(v).map_err(|e| e.to_string());
        match v {
            Value::String(s) if s == "all" => Ok(ClubScope::All),
            Value::Object(mut m) if m.len() == 1 && m.contains_key("nodes") => list(m.remove("nodes").unwrap_or_default()).map(ClubScope::Nodes),
            Value::Object(mut m) if m.len() == 1 && m.contains_key("tracks") => list(m.remove("tracks").unwrap_or_default()).map(ClubScope::Tracks),
            _ => Err("scope is \"all\", {nodes} or {tracks}".into()),
        }
    }
}

impl From<ClubScope> for Value {
    fn from(s: ClubScope) -> Value {
        match s {
            ClubScope::All => Value::String("all".into()),
            ClubScope::Nodes(n) => serde_json::json!({ "nodes": n }),
            ClubScope::Tracks(t) => serde_json::json!({ "tracks": t }),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClubProfile {
    #[default]
    #[serde(rename = "cdj-safe")]
    CdjSafe,
    #[serde(rename = "any")]
    Any,
}

/// `club_export` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClubExport {
    pub target: String,
    pub scope: ClubScope,
    #[serde(default)]
    pub profile: ClubProfile,
    #[serde(default)]
    pub render_edits: bool,
    #[serde(default)]
    pub skip_unsupported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportItemAction {
    Copied,
    Rendered,
    UpToDate,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    SourceMissing,
    NotResolvable,
    SourceUnavailable,
    #[serde(rename = "file_too_large_fat32")]
    FileTooLargeFat32,
    FormatUnsupportedCdj,
    StemsMissing,
    RenderFailed,
    IoFailed,
    Cancelled,
}

/// `library-export-report` `$defs/warningCode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportWarningCode {
    FormatUnsupportedCdj,
    FormatLimitedCdj,
    SampleRateUnsupportedCdj,
    NameSanitized,
    PathTruncated,
    HotCueDemoted,
    CueDroppedByEdit,
    TagsNotExported,
    #[serde(rename = "filesystem_fat32")]
    FilesystemFat32,
    NoCues,
    NoGrid,
    ExistingXmlReplaced,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenderedFrom {
    pub model_id: String,
    pub sample_rate: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportItem {
    pub track: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_list: Option<String>,
    pub title: String,
    pub artist: String,
    pub action: ExportItemAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<SkipReason>,
    pub warnings: Vec<ExportWarningCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_from: Option<RenderedFrom>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportTotals {
    pub tracks: u64,
    pub copied: u64,
    pub rendered: u64,
    pub up_to_date: u64,
    pub skipped: u64,
    pub bytes_copied: u64,
    pub playlists: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportWarning {
    pub code: ExportWarningCode,
    pub message: String,
}

/// `library-export-report`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportReport {
    pub schema_version: u8,
    pub target: String,
    pub profile: ClubProfile,
    pub started_at: String,
    pub finished_at: String,
    pub xml: String,
    pub totals: ExportTotals,
    pub items: Vec<ExportItem>,
    pub warnings: Vec<ExportWarning>,
}

const FAT32_MAX: u64 = (4 << 30) - 1;
const MAX_REL_UTF16: usize = 240;
const MAX_NAME_UTF16: usize = 255;
const BASE: &str = "MintStudio";

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Cuts `s` to at most `max` UTF-16 units.
fn cut_utf16(s: &str, max: usize) -> String {
    let mut n = 0;
    s.chars()
        .take_while(|c| {
            n += c.len_utf16();
            n <= max
        })
        .collect()
}

/// A file or folder name every FAT32/exFAT/NTFS stick accepts. Returns it and whether it changed.
pub(crate) fn sanitize(name: &str) -> (String, bool) {
    let replaced: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let trimmed = replaced.trim_end_matches(['.', ' ']).to_owned();
    let out = if trimmed.is_empty() { "_".to_owned() } else { trimmed };
    let changed = out != name;
    (out, changed)
}

/// Relative target paths, unique without case, within the length limits.
struct Namer {
    used: HashSet<String>,
}

impl Namer {
    /// `MintStudio/<dir>/<artist dir>/<stem>.<ext>` (`artist_dir` absent for edits). An artist
    /// folder is cut so that at least 64 UTF-16 units remain for the file name.
    fn name(&mut self, dir: &str, artist_dir: Option<&str>, stem: &str, ext: &str, warnings: &mut Vec<ExportWarningCode>) -> String {
        let (stem, stem_changed) = sanitize(stem);
        let artist = artist_dir.map(sanitize);
        if stem_changed || artist.as_ref().is_some_and(|a| a.1) {
            warnings.push(ExportWarningCode::NameSanitized);
        }
        let mut truncated = false;
        let prefix = match artist {
            Some((a, _)) => {
                let fixed = utf16_len(&format!("{BASE}/{dir}//"));
                let max = MAX_NAME_UTF16.min(MAX_REL_UTF16 - 64 - fixed);
                let a = if utf16_len(&a) > max {
                    truncated = true;
                    sanitize(&cut_utf16(&a, max)).0
                } else {
                    a
                };
                format!("{BASE}/{dir}/{a}/")
            }
            None => format!("{BASE}/{dir}/"),
        };
        for n in 1.. {
            let tail = if n == 1 { format!(".{ext}") } else { format!(" ({n}).{ext}") };
            let room = MAX_NAME_UTF16.min(MAX_REL_UTF16 - utf16_len(&prefix)) - utf16_len(&tail);
            let stem = if utf16_len(&stem) > room {
                truncated = true;
                sanitize(&cut_utf16(&stem, room)).0
            } else {
                stem.clone()
            };
            let rel = format!("{prefix}{stem}{tail}");
            if self.used.insert(rel.to_lowercase()) {
                if truncated {
                    warnings.push(ExportWarningCode::PathTruncated);
                }
                return rel;
            }
        }
        unreachable!("1.. never ends")
    }
}

fn extension(path: &str) -> String {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).filter(|e| !e.is_empty()).unwrap_or_else(|| "bin".into())
}

/// Where a planned track's audio comes from.
enum Source {
    Local(String),
    Remote { plugin_id: String, track_id: String },
}

/// One track of the scope, planned before anything is written.
struct Planned {
    track: Track,
    source: Option<PathBuf>,
    skip: Option<SkipReason>,
    rel: Option<String>,
    size: u64,
    up_to_date: bool,
    warnings: Vec<ExportWarningCode>,
}

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// Same size and modification time (within FAT's 2 s).
fn same_file(src: &Path, dest: &Path, size: u64) -> bool {
    let Ok(md) = fs::metadata(dest) else { return false };
    if !md.is_file() || md.len() != size {
        return false;
    }
    match (mtime(src), md.modified().ok()) {
        (Some(a), Some(b)) => a.duration_since(b).or_else(|_| b.duration_since(a)).is_ok_and(|d| d <= Duration::from_secs(2)),
        _ => false,
    }
}

/// Copies byte for byte through `<dest>.part`, keeping the source's modification time.
fn copy_file(src: &Path, dest: &Path) -> io::Result<u64> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let part = part_path(dest);
    let mut from = fs::File::open(src)?;
    let mut to = fs::File::create(&part)?;
    let n = io::copy(&mut from, &mut to)?;
    if let Some(t) = mtime(src) {
        to.set_modified(t)?;
    }
    to.sync_all()?;
    drop(to);
    fs::rename(&part, dest)?;
    Ok(n)
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".part");
    dest.with_file_name(name)
}

/// The track's effective grid as beats and as the engine's `beat_grid`: its override, else the
/// analysis grid the host knows.
fn effective_grid(tx: &Tx, track: &Track, host: Option<&Arc<dyn Host>>) -> Result<Option<(Beats, BeatGrid)>> {
    if let Some(g) = load_grid(tx, &track.uid)? {
        let Some(beats) = grid_beats(&g, track.meta.duration_ms.map(|d| d as f64)) else { return Ok(None) };
        if beats.secs.len() < 2 {
            return Ok(None);
        }
        let bpm = g.bpm.or(track.meta.bpm).unwrap_or(60.0 / (beats.secs[1] - beats.secs[0]));
        let bg = BeatGrid {
            beats: beats.secs.clone(),
            bpm,
            downbeat_index: beats.first_downbeat().unwrap_or(0) as u32,
            beats_per_bar: Some(g.beats_per_bar),
        };
        return Ok(Some((beats, bg)));
    }
    let analysis = match (host, &track.content_hash) {
        (Some(h), Some(hash)) => h.analysis_grid(hash),
        _ => None,
    };
    Ok(analysis.filter(|bg| bg.beats.len() >= 2).map(|bg| (Beats::from_beats(&bg.beats, bg.downbeat_index, bg.beats_per_bar.unwrap_or(4)), bg)))
}

/// The cues and grid of an edit's render: every cue at its first occurrence in the regions,
/// cues in cut regions dropped, the grid rebuilt from the regions' beats.
pub(crate) fn map_edit(cues: &[Cue], beats: &Beats, regions: &[Region]) -> (Vec<Cue>, bool, Vec<TempoOut>, f64) {
    let mut starts = Vec::with_capacity(regions.len());
    let mut t = 0.0;
    let mut out_secs = Vec::new();
    let mut out_bib = Vec::new();
    for r in regions {
        let s = beats.ms_at_beat(r.source_beat as f64);
        let e = beats.ms_at_beat((r.source_beat + r.beats) as f64);
        starts.push((r, s, t));
        for x in 0..r.beats {
            out_secs.push((t + beats.ms_at_beat((r.source_beat + x) as f64) - s) / 1000.0);
            out_bib.push(beats.beat_in_bar(r.source_beat + x));
        }
        t += e - s;
    }
    let total_ms = t;
    out_secs.push(total_ms / 1000.0);
    out_bib.push(beats.beat_in_bar(regions.last().map_or(0, |r| r.source_beat + r.beats)));
    let mut dropped = false;
    let mut mapped = Vec::new();
    for c in cues {
        let b = beats.beat_at_ms(c.position_ms);
        let place = starts.iter().find(|(r, _, _)| b >= r.source_beat as f64 - 1e-6 && b < (r.source_beat + r.beats) as f64 - 1e-6);
        match place {
            Some((_, s, at)) => {
                let mut m = c.clone();
                m.position_ms = at + (c.position_ms - s);
                m.position_beats = None;
                mapped.push(m);
            }
            None => dropped = true,
        }
    }
    let out_beats = Beats { secs: out_secs, bib: out_bib, beats_per_bar: beats.beats_per_bar };
    let tempos = rbx::markers_from_beats(&out_beats).into_iter().map(|marker| TempoOut { marker, beats_per_bar: beats.beats_per_bar }).collect();
    (mapped, dropped, tempos, total_ms)
}

fn check_format(path: &Path, profile: ClubProfile, warnings: &mut Vec<ExportWarningCode>) -> bool {
    if profile == ClubProfile::Any {
        return true;
    }
    let (codec, rate) = music_facts(path);
    let supported = match codec {
        Codec::Mp3 | Codec::Aac | Codec::Wav | Codec::Aiff => true,
        Codec::Flac | Codec::Alac => {
            warnings.push(ExportWarningCode::FormatLimitedCdj);
            true
        }
        Codec::Other => {
            warnings.push(ExportWarningCode::FormatUnsupportedCdj);
            false
        }
    };
    if supported && rate.is_some_and(|r| r != 44_100 && r != 48_000) {
        warnings.push(ExportWarningCode::SampleRateUnsupportedCdj);
    }
    supported
}

pub(crate) fn start(lib: &Library, input: &ClubExport) -> Result<JobArg> {
    start_with(lib, input, volume::probe)
}

/// `club_export` with the volume probe given (tests stand in a full or FAT32 stick).
pub(crate) fn start_with(lib: &Library, input: &ClubExport, probe: fn(&Path) -> io::Result<Volume>) -> Result<JobArg> {
    let target = PathBuf::from(&input.target);
    if input.target.is_empty() || !target.is_absolute() || !volume::writable_dir(&target) {
        return err(ErrorCode::TargetInvalid, format!("{} is not a writable folder", input.target));
    }
    match &input.scope {
        ClubScope::Nodes(n) if n.is_empty() => return invalid("scope nodes is empty"),
        ClubScope::Tracks(t) if t.is_empty() || t.len() > 10_000 => return invalid("scope tracks names 1-10000 tracks"),
        _ => {}
    }
    let ctl = jobs::begin(lib, JobKind::ClubExport, &target.to_string_lossy(), None)?;
    let input = input.clone();
    jobs::spawn(lib, ctl, move |lib, ctl| run(lib, ctl, &input, &target, probe).map(Some))
}

fn run(lib: &Library, ctl: &JobCtl, input: &ClubExport, target: &Path, probe: fn(&Path) -> io::Result<Volume>) -> Result<String> {
    let started = now_ms();
    let host = lib.host();
    let vol = probe(target).map_err(|e| LibraryError::new(ErrorCode::TargetInvalid, format!("cannot read the target volume: {e}")))?;
    // Plan: what each track is, where it goes, whether it is there already.
    let (scope, tracks) = lib.read(|tx| {
        let scope = match &input.scope {
            ClubScope::All => rbx::scope_tracks(tx, None, None)?,
            ClubScope::Nodes(n) => rbx::scope_tracks(tx, Some(n), None)?,
            ClubScope::Tracks(t) => rbx::scope_tracks(tx, None, Some(t))?,
        };
        let mut tracks = Vec::with_capacity(scope.tracks.len());
        for chunk in scope.tracks.chunks(500) {
            tracks.extend(load_tracks(tx, chunk)?);
        }
        Ok((scope, tracks))
    })?;
    let mut namer = Namer { used: HashSet::new() };
    let mut planned = Vec::with_capacity(tracks.len());
    for track in tracks {
        let primary = track.locations.iter().find(|l| l.primary);
        let source = match primary {
            Some(l) if l.plugin_id == FILE_PLUGIN => Some(Source::Local(l.track_id.clone())),
            Some(l) => match &l.file {
                Some(f) => Some(Source::Local(f.path.clone())),
                None => Some(Source::Remote { plugin_id: l.plugin_id.clone(), track_id: l.track_id.clone() }),
            },
            None => None,
        };
        let resolved: std::result::Result<PathBuf, SkipReason> = match source {
            None => Err(SkipReason::SourceMissing),
            Some(Source::Local(p)) => {
                let p = PathBuf::from(p);
                if p.is_file() {
                    Ok(p)
                } else {
                    Err(SkipReason::SourceMissing)
                }
            }
            Some(Source::Remote { plugin_id, track_id }) => match &host {
                None => Err(SkipReason::SourceUnavailable),
                Some(h) => match h.resolve_file(&plugin_id, &track_id) {
                    Ok(p) if p.is_file() => Ok(p),
                    Ok(_) => Err(SkipReason::SourceMissing),
                    Err(e) if e.code == ErrorCode::NotResolvable => Err(SkipReason::NotResolvable),
                    Err(_) => Err(SkipReason::SourceUnavailable),
                },
            },
        };
        let mut p = Planned { track, source: None, skip: None, rel: None, size: 0, up_to_date: false, warnings: Vec::new() };
        match resolved {
            Err(reason) => p.skip = Some(reason),
            Ok(src) => {
                p.size = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
                let supported = check_format(&src, input.profile, &mut p.warnings);
                if !supported && input.skip_unsupported {
                    p.skip = Some(SkipReason::FormatUnsupportedCdj);
                } else if vol.fat32 && p.size > FAT32_MAX {
                    p.skip = Some(SkipReason::FileTooLargeFat32);
                } else {
                    let m = &p.track.meta;
                    let artist = if m.artist.trim().is_empty() { "Unknown Artist".to_owned() } else { m.artist.clone() };
                    let ext = extension(&src.to_string_lossy());
                    let rel = namer.name("Music", Some(&artist), &format!("{artist} - {}", m.title), &ext, &mut p.warnings);
                    p.up_to_date = same_file(&src, &target.join(&rel), p.size);
                    p.rel = Some(rel);
                }
                p.source = Some(src);
            }
        }
        if p.skip.is_some() {
            p.warnings.clear();
        }
        planned.push(p);
    }
    let needed: u64 = planned.iter().filter(|p| p.rel.is_some() && !p.up_to_date).map(|p| p.size).sum();
    let needed = needed + needed / 100;
    if vol.free_bytes < needed {
        return err(ErrorCode::NoSpace, format!("the target has {} bytes free; the export needs {needed}", vol.free_bytes));
    }

    // Copy, then render, item by item.
    let mut items: Vec<ExportItem> = Vec::new();
    let mut totals = ExportTotals { tracks: planned.len() as u64, ..ExportTotals::default() };
    let mut collection: Vec<(String, PreparedTrack)> = Vec::new();
    let mut with_tags = false;
    let names = lib.read(rbx::tag_names)?;
    let edit_lists: HashMap<String, Vec<EditList>> = if input.render_edits {
        lib.read(|tx| {
            let mut out = HashMap::new();
            for p in planned.iter().filter(|p| p.rel.is_some()) {
                let lists = tx.edits_list(&TrackArg { track: p.track.uid.clone() })?.edit_lists;
                if !lists.is_empty() {
                    out.insert(p.track.uid.clone(), lists);
                }
            }
            Ok(out)
        })?
    } else {
        HashMap::new()
    };
    let total_items = planned.len() + edit_lists.values().map(Vec::len).sum::<usize>();
    jobs::progress(lib, ctl, |pr| pr.total = Some(total_items as u64));
    let mut done = 0u64;
    let mut ids: HashMap<String, usize> = HashMap::new();
    for p in planned {
        let title = p.track.meta.title.clone();
        let artist = p.track.meta.artist.clone();
        let skipped = |reason: SkipReason, warnings: Vec<ExportWarningCode>| ExportItem {
            track: p.track.uid.clone(),
            edit_list: None,
            title: title.clone(),
            artist: artist.clone(),
            action: ExportItemAction::Skipped,
            target_path: None,
            reason: Some(reason),
            warnings,
            rendered_from: None,
        };
        let edits = edit_lists.get(&p.track.uid).cloned().unwrap_or_default();
        if ctl.cancelled() {
            items.push(skipped(SkipReason::Cancelled, Vec::new()));
            for e in &edits {
                items.push(ExportItem { edit_list: Some(e.uid.clone()), title: format!("{title} ({})", e.name), ..skipped(SkipReason::Cancelled, Vec::new()) });
            }
            continue;
        }
        let (Some(rel), Some(src), None) = (&p.rel, &p.source, p.skip) else {
            items.push(skipped(p.skip.unwrap_or(SkipReason::SourceMissing), p.warnings.clone()));
            done += 1;
            jobs::progress(lib, ctl, |pr| pr.done = done);
            continue;
        };
        let dest = target.join(rel);
        let action = if p.up_to_date {
            ExportItemAction::UpToDate
        } else {
            match copy_file(src, &dest) {
                Ok(n) => {
                    totals.bytes_copied += n;
                    ExportItemAction::Copied
                }
                Err(_) => {
                    items.push(skipped(SkipReason::IoFailed, Vec::new()));
                    done += 1 + edits.len() as u64;
                    for e in &edits {
                        items.push(ExportItem { edit_list: Some(e.uid.clone()), title: format!("{title} ({})", e.name), ..skipped(SkipReason::IoFailed, Vec::new()) });
                    }
                    jobs::progress(lib, ctl, |pr| pr.done = done);
                    continue;
                }
            }
        };
        let dest_str = dest.to_string_lossy().into_owned();
        let prepared = lib.read(|tx| rbx::prepare(tx, &load_track(tx, &p.track.uid)?, &dest_str, host.as_ref(), &names, false))?;
        let mut warnings = p.warnings.clone();
        if prepared.hot_cues_over_8 > 0 {
            warnings.push(ExportWarningCode::HotCueDemoted);
        }
        if prepared.cues.is_empty() {
            warnings.push(ExportWarningCode::NoCues);
        }
        if prepared.tempos.is_empty() {
            warnings.push(ExportWarningCode::NoGrid);
        }
        with_tags |= prepared.has_tags;
        items.push(ExportItem {
            track: p.track.uid.clone(),
            edit_list: None,
            title: title.clone(),
            artist: artist.clone(),
            action,
            target_path: Some(rel.clone()),
            reason: None,
            warnings,
            rendered_from: None,
        });
        match action {
            ExportItemAction::Copied => totals.copied += 1,
            _ => totals.up_to_date += 1,
        }
        ids.insert(p.track.uid.clone(), collection.len() + 1);
        collection.push((dest_str, prepared));
        let base_index = collection.len() - 1;
        done += 1;
        jobs::progress(lib, ctl, |pr| pr.done = done);

        for e in edits {
            let edit_title = format!("{title} ({})", e.name);
            let skip_edit = |reason: SkipReason| ExportItem { edit_list: Some(e.uid.clone()), title: edit_title.clone(), ..skipped(reason, Vec::new()) };
            done += 1;
            if ctl.cancelled() {
                items.push(skip_edit(SkipReason::Cancelled));
                continue;
            }
            let stems = match (&host, &p.track.content_hash) {
                (Some(h), Some(hash)) if p.track.flags.has_stems => h.stems(hash).map(|s| (h.clone(), hash.clone(), s)),
                _ => None,
            };
            let Some((h, hash, stems)) = stems else {
                items.push(skip_edit(SkipReason::StemsMissing));
                continue;
            };
            let grid = lib.read(|tx| effective_grid(tx, &p.track, Some(&h)))?;
            let Some((beats, beat_grid)) = grid else {
                items.push(skip_edit(SkipReason::RenderFailed));
                continue;
            };
            let mut ew = Vec::new();
            let artist_name = if artist.trim().is_empty() { "Unknown Artist" } else { artist.as_str() };
            let rel = namer.name("Edits", None, &format!("{artist_name} - {edit_title}"), "wav", &mut ew);
            let dest = target.join(&rel);
            let part = part_path(&dest);
            let rendered = dest.parent().map_or(Ok(()), fs::create_dir_all).map_err(LibraryError::from).and_then(|()| {
                h.render_edit(&RenderEdit {
                    track: p.track.uid.clone(),
                    content_hash: hash.clone(),
                    edit_list: e.clone(),
                    beat_grid: beat_grid.clone(),
                    sample_rate: stems.sample_rate,
                    output: part.clone(),
                })
            });
            if rendered.is_err() || !part.is_file() || fs::rename(&part, &dest).is_err() {
                items.push(skip_edit(SkipReason::RenderFailed));
                continue;
            }
            if input.profile == ClubProfile::CdjSafe && stems.sample_rate != 44_100 && stems.sample_rate != 48_000 {
                ew.push(ExportWarningCode::SampleRateUnsupportedCdj);
            }
            let (cues, dropped, tempos, total_ms) = map_edit(&collection[base_index].1.cues, &beats, &e.regions);
            if dropped {
                ew.push(ExportWarningCode::CueDroppedByEdit);
            }
            let dest_str = dest.to_string_lossy().into_owned();
            let base = &collection[base_index].1;
            let (marks, over_8, active) = rbx::marks_for(&cues);
            let size = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            let attrs = base
                .attrs
                .iter()
                .filter(|(k, _)| !matches!(*k, "Name" | "Kind" | "Size" | "TotalTime"))
                .cloned()
                .chain([("Name", edit_title.clone()), ("Kind", "WAV File".into()), ("Size", size.to_string()), ("TotalTime", (total_ms / 1000.0).round().to_string())])
                .collect();
            let edit_track = PreparedTrack { attrs, tempos, marks, hot_cues_over_8: over_8, active_loop: active, has_tags: base.has_tags, cues, grid_locked: false };
            items.push(ExportItem {
                track: p.track.uid.clone(),
                edit_list: Some(e.uid.clone()),
                title: edit_title.clone(),
                artist: artist.clone(),
                action: ExportItemAction::Rendered,
                target_path: Some(rel),
                reason: None,
                warnings: ew,
                rendered_from: Some(RenderedFrom { model_id: stems.model_id.clone(), sample_rate: stems.sample_rate }),
            });
            totals.rendered += 1;
            collection.push((dest_str, edit_track));
            jobs::progress(lib, ctl, |pr| pr.done = done);
        }
    }
    totals.skipped = items.iter().filter(|i| i.action == ExportItemAction::Skipped).count() as u64;

    // The XML and the report, for whatever was copied.
    let mut warnings = Vec::new();
    if vol.fat32 {
        warnings.push(ExportWarning { code: ExportWarningCode::FilesystemFat32, message: "Target is FAT32: files over 4 GiB are skipped.".into() });
    }
    if with_tags {
        warnings.push(ExportWarning { code: ExportWarningCode::TagsNotExported, message: "Tags are not exported: rekordbox XML has no My Tag.".into() });
    }
    let base = target.join(BASE);
    fs::create_dir_all(&base)?;
    let xml_path = base.join("rekordbox.xml");
    if xml_path.exists() {
        warnings.push(ExportWarning { code: ExportWarningCode::ExistingXmlReplaced, message: "An earlier MintStudio/rekordbox.xml was replaced.".into() });
    }
    let mut counts = ReportBuilder::new(ReportDirection::Export, String::new());
    let part = part_path(&xml_path);
    {
        let mut out = BufWriter::new(fs::File::create(&part)?);
        rbx::write_header(&mut out, collection.len())?;
        for (i, (path, p)) in collection.iter().enumerate() {
            rbx::write_track(&mut out, i + 1, path, p)?;
        }
        let nodes: Vec<ExportNode> = scope.nodes;
        rbx::write_playlists(&mut out, &nodes, &ids, &mut counts)?;
        out.into_inner().map_err(|e| LibraryError::new(ErrorCode::IoFailed, format!("cannot write rekordbox.xml: {e}")))?.sync_all()?;
    }
    fs::rename(&part, &xml_path)?;
    totals.playlists = counts.counts.playlists;
    let report = ExportReport {
        schema_version: 1,
        target: target.to_string_lossy().into_owned(),
        profile: input.profile,
        started_at: ms_to_rfc3339(started),
        finished_at: ms_to_rfc3339(now_ms()),
        xml: format!("{BASE}/rekordbox.xml"),
        totals,
        items,
        warnings,
    };
    let report_path = base.join("export-report.json");
    let part = part_path(&report_path);
    fs::write(&part, serde_json::to_vec_pretty(&report)?)?;
    fs::rename(&part, &report_path)?;
    Ok(report_path.to_string_lossy().into_owned())
}

impl Library {
    /// `club_export`: copies the scope's audio to `target/MintStudio/`, renders edit lists when
    /// asked, and writes `rekordbox.xml` and `export-report.json` there, as a job. A target that
    /// is not a writable folder is refused at once (`target_invalid`); too little free space
    /// fails the job (`no_space`) before anything is written.
    pub fn club_export(&self, input: &ClubExport) -> Result<JobArg> {
        start(self, input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitized_shortened_and_unique() {
        assert_eq!(sanitize("AC/DC: Live?"), ("AC_DC_ Live_".into(), true));
        assert_eq!(sanitize("Trailing. . "), ("Trailing".into(), true));
        assert_eq!(sanitize("..."), ("_".into(), true));
        assert_eq!(sanitize("Café"), ("Café".into(), false));
        let mut n = Namer { used: HashSet::new() };
        let mut w = Vec::new();
        let a = n.name("Music", Some("Nova Field"), "Nova Field - Glass Harbour", "flac", &mut w);
        assert_eq!(a, "MintStudio/Music/Nova Field/Nova Field - Glass Harbour.flac");
        assert!(w.is_empty());
        let b = n.name("Music", Some("nova field"), "nova field - glass harbour", "flac", &mut w);
        assert_eq!(b, "MintStudio/Music/nova field/nova field - glass harbour (2).flac");
        let long = "Ω".repeat(400);
        let mut w = Vec::new();
        let c = n.name("Music", Some("A"), &format!("A - {long}"), "mp3", &mut w);
        assert!(utf16_len(&c) <= MAX_REL_UTF16, "{}", utf16_len(&c));
        assert!(c.ends_with(".mp3"));
        assert_eq!(w, [ExportWarningCode::PathTruncated]);
        let mut w = Vec::new();
        let d = n.name("Music", Some(&"B".repeat(300)), "B - x", "mp3", &mut w);
        assert!(utf16_len(&d) <= MAX_REL_UTF16);
        assert!(d.ends_with("B - x.mp3"), "{d}");
        assert_eq!(w, [ExportWarningCode::PathTruncated]);
    }

    #[test]
    fn edits_map_cues_through_their_regions() {
        // 120 BPM from 0: beat i at i * 500 ms, 4/4.
        let secs: Vec<f64> = (0..64).map(|i| i as f64 * 0.5).collect();
        let beats = Beats::from_beats(&secs, 0, 4);
        let cue = |ms: f64| Cue { uid: crate::util::new_uid(), kind: CueKind::Memory, index: None, name: String::new(), colour: None, position_ms: ms, position_beats: None, loop_: None, active_loop: false };
        // Bars 4-5 twice, then bar 0: cues at bar 4 + 1 beat, in cut bar 2, and at bar 0.
        let regions = [Region { source_beat: 16, beats: 8 }, Region { source_beat: 16, beats: 8 }, Region { source_beat: 0, beats: 4 }];
        let (mapped, dropped, tempos, total) = map_edit(&[cue(8500.0), cue(4000.0), cue(250.0)], &beats, &regions);
        assert!(dropped);
        let at: Vec<f64> = mapped.iter().map(|c| c.position_ms).collect();
        assert_eq!(at, [500.0, 8250.0]);
        assert_eq!(total, 10_000.0);
        assert_eq!(tempos.len(), 1);
        assert!((tempos[0].marker.bpm - 120.0).abs() < 1e-9);
        assert_eq!(tempos[0].marker.beat_in_bar, 1);
    }

    fn library_with_files(dir: &Path, sizes: &[(&str, u64)]) -> Library {
        let lib = Library::open(&crate::OpenOptions { path: dir.join("library/library.db"), read_only: false }).unwrap();
        for (name, size) in sizes {
            let path = dir.join(name);
            let f = fs::File::create(&path).unwrap();
            // Sparse: a 5 GiB stand-in costs no disk.
            f.set_len(*size).unwrap();
            let file = FileFacts { path: path.to_string_lossy().into_owned(), size_bytes: *size };
            let track = crate::SourceTrack { id: (*name).into(), title: (*name).into(), artist: "Fictional".into(), ..crate::SourceTrack::default() };
            lib.tracks_ensure(&crate::EnsureTrack { plugin_id: "org.mint.source.local-files".into(), track, file: Some(file) }).unwrap();
        }
        lib
    }

    fn finish(lib: &Library, target: &Path, probe: fn(&Path) -> io::Result<Volume>) -> LibraryEvent {
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = events.clone();
        let _sub = lib.subscribe(move |e| sink.lock().unwrap().push(e.clone()));
        let input = ClubExport { target: target.to_string_lossy().into_owned(), scope: ClubScope::All, profile: ClubProfile::Any, render_edits: false, skip_unsupported: false };
        let job = start_with(lib, &input, probe).unwrap().job;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let end = events.lock().unwrap().iter().find(|e| matches!(e, LibraryEvent::Job { job: j, state, .. } if *j == job && *state != JobState::Running)).cloned();
            if let Some(e) = end {
                return e;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn too_little_space_fails_before_writing_anything() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("usb");
        fs::create_dir(&target).unwrap();
        let lib = library_with_files(dir.path(), &[("a.mp3", 1000), ("b.mp3", 1000)]);
        // 2000 bytes + 1 % = 2020 needed.
        let end = finish(&lib, &target, |_| Ok(Volume { free_bytes: 2019, fat32: false }));
        match end {
            LibraryEvent::Job { state: JobState::Failed, error: Some(e), report: None, .. } => assert_eq!(e.code, ErrorCode::NoSpace),
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        let end = finish(&lib, &target, |_| Ok(Volume { free_bytes: 2020, fat32: false }));
        assert!(matches!(end, LibraryEvent::Job { state: JobState::Done, .. }), "{end:?}");
    }

    #[test]
    fn fat32_skips_files_over_4_gib() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("usb");
        fs::create_dir(&target).unwrap();
        let lib = library_with_files(dir.path(), &[("long-mix.wav", 5 << 30), ("short.mp3", 1000)]);
        let end = finish(&lib, &target, |_| Ok(Volume { free_bytes: 10_000, fat32: true }));
        let LibraryEvent::Job { state: JobState::Done, report: Some(path), .. } = end else { panic!("{end:?}") };
        let r: ExportReport = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let by_title: HashMap<&str, (ExportItemAction, Option<SkipReason>)> = r.items.iter().map(|i| (i.title.as_str(), (i.action, i.reason))).collect();
        assert_eq!(by_title["long-mix.wav"], (ExportItemAction::Skipped, Some(SkipReason::FileTooLargeFat32)));
        assert_eq!(by_title["short.mp3"], (ExportItemAction::Copied, None));
        assert_eq!(r.warnings.iter().map(|w| w.code).collect::<Vec<_>>(), [ExportWarningCode::FilesystemFat32]);
    }
}
