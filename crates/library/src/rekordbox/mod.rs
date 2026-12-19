//! rekordbox `DJ_PLAYLISTS` XML import and export (docs/library.md, rekordbox XML).

pub(crate) mod export;
mod import;
mod key;
pub(crate) mod location;
mod xml;

use crate::error::{invalid, Result};
use crate::util::{ms_to_rfc3339, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `rekordbox_import` `on_conflict`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnConflict {
    #[default]
    Merge,
    PreferXml,
    KeepLibrary,
}

/// `rekordbox_import` `grids`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridsMode {
    #[default]
    Import,
    KeepAnalysis,
}

/// One `path_map` entry: a path prefix written by another machine and where it is here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathMap {
    pub from: String,
    pub to: String,
}

/// `rekordbox_import` input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RekordboxImport {
    pub path: String,
    #[serde(default)]
    pub on_conflict: OnConflict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_map: Option<Vec<PathMap>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_ms: Option<f64>,
    #[serde(default)]
    pub grids: GridsMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub into_folder: Option<String>,
}

/// `rekordbox_export` and `club_export` `scope`: `"all"`, `{nodes}` (crate tree nodes with their subtrees), `{tracks}` (no tree) or
/// `{set}` (a saved set: one playlist named after it, in its song order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "Value")]
pub enum ExportScope {
    All,
    Nodes(Vec<String>),
    Tracks(Vec<String>),
    Set(String),
}

impl TryFrom<Value> for ExportScope {
    type Error = String;
    fn try_from(v: Value) -> std::result::Result<Self, String> {
        let list = |v: Value| serde_json::from_value::<Vec<String>>(v).map_err(|e| e.to_string());
        match v {
            Value::String(s) if s == "all" => Ok(ExportScope::All),
            Value::Object(mut m) if m.len() == 1 && m.contains_key("nodes") => list(m.remove("nodes").unwrap_or_default()).map(ExportScope::Nodes),
            Value::Object(mut m) if m.len() == 1 && m.contains_key("tracks") => list(m.remove("tracks").unwrap_or_default()).map(ExportScope::Tracks),
            Value::Object(mut m) if m.len() == 1 && m.contains_key("set") => match m.remove("set") {
                Some(Value::String(uid)) => Ok(ExportScope::Set(uid)),
                _ => Err("scope set is a set uid".into()),
            },
            _ => Err("scope is \"all\", {nodes}, {tracks} or {set}".into()),
        }
    }
}

impl From<ExportScope> for Value {
    fn from(s: ExportScope) -> Value {
        match s {
            ExportScope::All => Value::String("all".into()),
            ExportScope::Nodes(nodes) => serde_json::json!({ "nodes": nodes }),
            ExportScope::Tracks(tracks) => serde_json::json!({ "tracks": tracks }),
            ExportScope::Set(set) => serde_json::json!({ "set": set }),
        }
    }
}

impl ExportScope {
    /// Refuses a scope that names nothing: no nodes, or no tracks (or more than 10 000).
    pub(crate) fn check(&self) -> crate::error::Result<()> {
        match self {
            ExportScope::Nodes(n) if n.is_empty() => crate::error::invalid("scope nodes is empty"),
            ExportScope::Tracks(t) if t.is_empty() || t.len() > 10_000 => crate::error::invalid("scope tracks names 1-10000 tracks"),
            _ => Ok(()),
        }
    }
}

/// `rekordbox_export` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RekordboxExport {
    pub path: String,
    pub scope: ExportScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags_to_comment: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportDirection {
    Import,
    Export,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RekordboxCounts {
    pub tracks: u64,
    pub tracks_created: u64,
    pub tracks_matched: u64,
    pub tracks_file_missing: u64,
    pub folders: u64,
    pub playlists: u64,
    pub playlist_entries: u64,
    pub hot_cues: u64,
    pub memory_cues: u64,
    pub loops: u64,
    pub memory_cues_deduplicated: u64,
    pub grids: u64,
}

/// What could not be carried over (`rekordbox-report` `lost[].what`), in schema order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LostWhat {
    FadeMarks,
    LoadMarks,
    #[serde(rename = "hot_cues_over_8")]
    HotCuesOver8,
    Tags,
    SmartCrateRules,
    EditLists,
    Clips,
    PadPresets,
    Sets,
    History,
    ActiveLoop,
    Energy,
    Loudness,
    Sections,
    Stems,
    CueBeats,
    GridLock,
    #[serde(rename = "non_4_4_meter")]
    Non44Meter,
    UnresolvedPlaylistEntries,
    RemoteTracks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lost {
    pub what: LostWhat,
    pub count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningCode {
    LocationUnparsable,
    FileMissing,
    DuplicateLocation,
    GridLocked,
    CueOutOfRange,
    RatingNonstandard,
    ColourNonstandard,
    KeyUnparsable,
    TempoUnordered,
    PlaylistEntryUnknown,
    DuplicateNameRenamed,
    HotCueIndexConflict,
    HotCueDemoted,
    MeterUnsupported,
    CuePointConflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportWarning {
    pub code: WarningCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xml_track_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
}

/// `rekordbox-report`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RekordboxReport {
    pub schema_version: u8,
    pub direction: ReportDirection,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    pub started_at: String,
    pub finished_at: String,
    pub counts: RekordboxCounts,
    pub lost: Vec<Lost>,
    pub warnings: Vec<ReportWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub into_folder: Option<String>,
}

/// Collects a report while a job runs.
pub(crate) struct ReportBuilder {
    pub direction: ReportDirection,
    pub file: String,
    pub product: Option<String>,
    pub started_ms: i64,
    pub counts: RekordboxCounts,
    pub lost: BTreeMap<LostWhat, u64>,
    pub warnings: Vec<ReportWarning>,
    pub into_folder: Option<String>,
}

impl ReportBuilder {
    pub fn new(direction: ReportDirection, file: String) -> ReportBuilder {
        ReportBuilder { direction, file, product: None, started_ms: now_ms(), counts: RekordboxCounts::default(), lost: BTreeMap::new(), warnings: Vec::new(), into_folder: None }
    }

    pub fn lose(&mut self, what: LostWhat, count: u64) {
        if count > 0 {
            *self.lost.entry(what).or_default() += count;
        }
    }

    pub fn warn(&mut self, code: WarningCode, message: impl Into<String>, xml_track_id: Option<&str>, track: Option<&str>) {
        self.warnings.push(ReportWarning { code, message: message.into(), xml_track_id: xml_track_id.map(str::to_owned), track: track.map(str::to_owned) });
    }

    pub fn finish(self) -> RekordboxReport {
        RekordboxReport {
            schema_version: 1,
            direction: self.direction,
            file: self.file,
            product: self.product,
            started_at: ms_to_rfc3339(self.started_ms),
            finished_at: ms_to_rfc3339(now_ms()),
            counts: self.counts,
            lost: self.lost.into_iter().map(|(what, count)| Lost { what, count }).collect(),
            warnings: self.warnings,
            into_folder: self.into_folder,
        }
    }
}

/// An absolute path given by the caller (relative paths are refused: jobs run on other threads).
pub(crate) fn absolute(path: &str, what: &str) -> Result<PathBuf> {
    let p = Path::new(path);
    if path.is_empty() || !p.is_absolute() {
        return invalid(format!("{what} must be an absolute path"));
    }
    Ok(p.to_path_buf())
}

/// Writes `value` as pretty JSON to `dir/<prefix>-<UTC timestamp>.json`, never replacing an
/// earlier report, and returns the path.
pub(crate) fn write_report<T: Serialize>(dir: &Path, prefix: &str, value: &T) -> Result<String> {
    std::fs::create_dir_all(dir)?;
    let ts = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let mut path = dir.join(format!("{prefix}-{ts}.json"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{prefix}-{ts}-{n}.json"));
        n += 1;
    }
    std::fs::write(&path, serde_json::to_vec_pretty(value)?)?;
    Ok(path.to_string_lossy().into_owned())
}

impl crate::Library {
    /// `rekordbox_import`: reads a `DJ_PLAYLISTS` file into the library as a job; the
    /// `rekordbox-report` path arrives on the `library.job` `done` event. A file that is not a
    /// well-formed document fails the job with `xml_invalid` and imports nothing.
    pub fn rekordbox_import(&self, input: &RekordboxImport) -> Result<crate::JobArg> {
        import::start(self, input)
    }

    /// `rekordbox_export`: writes the scope as `DJ_PLAYLISTS` XML to `path` as a job.
    pub fn rekordbox_export(&self, input: &RekordboxExport) -> Result<crate::JobArg> {
        export::start(self, input)
    }
}
