//! Serde types matching the `library-*` schemas (docs/library.md). Field names, optionality and
//! enum spellings follow the schemas exactly; ranges and cross-field rules are checked by the
//! functions that accept them.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// `Option<Option<T>>` for "absent = keep, null = clear, value = set" inputs.
pub(crate) fn double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

// ---------------------------------------------------------------------------------------------
// Shared definitions (library-track $defs)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Major,
    Minor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub tonic: u8,
    pub mode: Mode,
}

/// The fixed track palette (rekordbox track colours), in palette order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Colour {
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Aqua,
    Blue,
    Purple,
}

impl Colour {
    pub const ALL: [Colour; 8] = [
        Colour::Pink,
        Colour::Red,
        Colour::Orange,
        Colour::Yellow,
        Colour::Green,
        Colour::Aqua,
        Colour::Blue,
        Colour::Purple,
    ];

    /// The exact palette RGB from the schema.
    pub fn rgb(self) -> u32 {
        match self {
            Colour::Pink => 0xFF007F,
            Colour::Red => 0xFF0000,
            Colour::Orange => 0xFFA500,
            Colour::Yellow => 0xFFFF00,
            Colour::Green => 0x00FF00,
            Colour::Aqua => 0x25FDE9,
            Colour::Blue => 0x0000FF,
            Colour::Purple => 0x660099,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Colour::Pink => "pink",
            Colour::Red => "red",
            Colour::Orange => "orange",
            Colour::Yellow => "yellow",
            Colour::Green => "green",
            Colour::Aqua => "aqua",
            Colour::Blue => "blue",
            Colour::Purple => "purple",
        }
    }

    pub(crate) fn index(self) -> i64 {
        Colour::ALL.iter().position(|c| *c == self).unwrap_or(0) as i64
    }

    pub(crate) fn from_index(i: i64) -> Option<Colour> {
        usize::try_from(i).ok().and_then(|i| Colour::ALL.get(i).copied())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stem {
    Voice,
    Drums,
    Bass,
    Rest,
}

// ---------------------------------------------------------------------------------------------
// library-track
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Identity {
    Provisional,
    Content,
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationStatus {
    Ok,
    Missing,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFacts {
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    pub plugin_id: String,
    pub track_id: String,
    pub status: LocationStatus,
    pub primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileFacts>,
    pub seen_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extra {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remixer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grouping: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
}

impl Extra {
    pub(crate) fn is_empty(&self) -> bool {
        self == &Extra::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub bpm: Option<f64>,
    pub key: Option<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork: Option<String>,
    /// The cover is inside the audio file's tags: fetch it with the primary location's source
    /// (plugin-api `track.artwork`). Excludes `artwork`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub artwork_embedded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm_hint: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Extra>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverrideField {
    Title,
    Artist,
    Album,
    Genre,
    Year,
    Label,
    Key,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisSummary {
    pub bpm: Option<f64>,
    pub key: Option<Key>,
    /// The analysis result's `key.confidence` (0–1); null exactly when `key` is.
    pub key_confidence: Option<f64>,
    pub energy: Option<f64>,
    pub loudness_lufs: Option<f64>,
    pub grid_trust: Option<f64>,
    pub beats_per_bar: Option<u8>,
    /// The analysis grid's `downbeat_index` (the index into its beats of the first downbeat);
    /// null exactly when `beats_per_bar` is.
    pub downbeat_index: Option<u32>,
    pub analyzed_at: String,
    pub analysis_version: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserFields {
    pub rating: u8,
    pub colour: Option<Colour>,
    pub comment: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stats {
    pub play_count: u64,
    pub last_played_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flags {
    pub has_stems: bool,
    pub has_cues: bool,
    pub has_edits: bool,
    pub grid_locked: bool,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub uid: String,
    pub identity: Identity,
    pub content_hash: Option<String>,
    pub locations: Vec<Location>,
    pub meta: Meta,
    pub overrides: Vec<OverrideField>,
    pub analysis: Option<AnalysisSummary>,
    pub user: UserFields,
    pub stats: Stats,
    pub flags: Flags,
    pub added_at: String,
    pub updated_at: String,
}

// ---------------------------------------------------------------------------------------------
// library-rule
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    All,
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleGroup {
    #[serde(rename = "match")]
    pub match_: Match,
    pub rules: Vec<RuleItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RuleItem {
    Group(RuleGroup),
    Rule(Rule),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextField {
    Title,
    Artist,
    Album,
    Genre,
    Label,
    Comment,
    FileName,
    AnyText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextOp {
    Contains,
    NotContains,
    Is,
    IsNot,
    StartsWith,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmptyField {
    Title,
    Artist,
    Album,
    Genre,
    Label,
    Comment,
    Year,
    Bpm,
    Key,
    Energy,
    Colour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmptyOp {
    IsEmpty,
    IsNotEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberField {
    Bpm,
    Energy,
    LoudnessLufs,
    DurationS,
    Year,
    Rating,
    PlayCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberOp {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BetweenOp {
    Between,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BpmField {
    Bpm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NearOp {
    Near,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BpmNear {
    pub bpm: f64,
    pub pct: f64,
    pub half_double: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyField {
    Key,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyOp {
    Is,
    IsNot,
    CompatibleWith,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagField {
    Tag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagOp {
    HasAny,
    HasAll,
    HasNone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColourField {
    Colour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetOp {
    In,
    NotIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateField {
    DateAdded,
    LastPlayed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaysOp {
    InLastDays,
    NotInLastDays,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateOp {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoolField {
    HasStems,
    HasCues,
    HasEdits,
    Analyzed,
    Missing,
    GridLocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsOp {
    Is,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceField {
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceOp {
    Is,
    IsNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrateField {
    Crate,
}

/// One rule. Variants are tried in schema order; each is closed (`deny_unknown_fields`) and its
/// field and op enums select exactly one variant for a valid rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Rule {
    Text { field: TextField, op: TextOp, value: String },
    Empty { field: EmptyField, op: EmptyOp },
    Number { field: NumberField, op: NumberOp, value: f64 },
    Range { field: NumberField, op: BetweenOp, value: [f64; 2] },
    BpmNear { field: BpmField, op: NearOp, value: BpmNear },
    Key { field: KeyField, op: KeyOp, value: Key },
    Tag { field: TagField, op: TagOp, value: Vec<String> },
    Colour { field: ColourField, op: SetOp, value: Vec<Colour> },
    DateInLast { field: DateField, op: DaysOp, value: u32 },
    Date { field: DateField, op: DateOp, value: String },
    Bool { field: BoolField, op: IsOp, value: bool },
    Source { field: SourceField, op: SourceOp, value: String },
    Crate { field: CrateField, op: SetOp, value: String },
}

// ---------------------------------------------------------------------------------------------
// library-query and library-page
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Scope {
    Crate {
        #[serde(rename = "crate")]
        crate_: String,
    },
    HistorySession {
        history_session: String,
    },
    Source {
        source: String,
    },
    Tracks {
        tracks: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    Relevance,
    Position,
    Title,
    Artist,
    Album,
    Genre,
    Label,
    Year,
    Bpm,
    Key,
    Energy,
    LoudnessLufs,
    Rating,
    Colour,
    DurationS,
    DateAdded,
    LastPlayed,
    PlayCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortSpec {
    pub field: SortField,
    pub dir: Dir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FacetField {
    Artist,
    Genre,
    Label,
    Year,
    Bpm,
    Key,
    Rating,
    Colour,
    Tag,
    Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<RuleGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<Vec<SortSpec>>,
    pub limit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facets: Option<Vec<FacetField>>,
}

impl Query {
    /// A first-page query with only a limit.
    pub fn new(limit: u32) -> Query {
        Query { text: None, filter: None, scope: None, sort: None, limit, cursor: None, facets: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FacetValue {
    pub value: Value,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub revision: u64,
    pub total: u64,
    pub tracks: Vec<Track>,
    pub next: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facets: Option<std::collections::BTreeMap<FacetField, Vec<FacetValue>>>,
}

// ---------------------------------------------------------------------------------------------
// library-crates
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Folder,
    Crate,
    Smart,
}

impl NodeKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            NodeKind::Folder => "folder",
            NodeKind::Crate => "crate",
            NodeKind::Smart => "smart",
        }
    }

    pub(crate) fn parse(s: &str) -> NodeKind {
        match s {
            "folder" => NodeKind::Folder,
            "smart" => NodeKind::Smart,
            _ => NodeKind::Crate,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmartLimit {
    pub count: u32,
    pub sort: Vec<SortSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Smart {
    pub rules: RuleGroup,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<SmartLimit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateNode {
    pub uid: String,
    pub parent: Option<String>,
    pub kind: NodeKind,
    pub name: String,
    pub position: u32,
    pub count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart: Option<Smart>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateTree {
    pub revision: u64,
    pub nodes: Vec<CrateNode>,
}

// ---------------------------------------------------------------------------------------------
// library-tags
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tag {
    pub uid: String,
    pub name: String,
    pub position: u32,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagCategory {
    pub uid: String,
    pub name: String,
    pub position: u32,
    pub tags: Vec<Tag>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagCatalog {
    pub categories: Vec<TagCategory>,
}

// ---------------------------------------------------------------------------------------------
// library-cues
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueKind {
    Cue,
    Hot,
    Loop,
    Memory,
}

impl CueKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            CueKind::Cue => "cue",
            CueKind::Hot => "hot",
            CueKind::Loop => "loop",
            CueKind::Memory => "memory",
        }
    }

    pub(crate) fn parse(s: &str) -> CueKind {
        match s {
            "cue" => CueKind::Cue,
            "hot" => CueKind::Hot,
            "loop" => CueKind::Loop,
            _ => CueKind::Memory,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CueLoop {
    pub length_ms: f64,
    pub length_beats: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub uid: String,
    pub kind: CueKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u8>,
    pub name: String,
    pub colour: Option<String>,
    pub position_ms: f64,
    pub position_beats: Option<f64>,
    #[serde(rename = "loop")]
    pub loop_: Option<CueLoop>,
    pub active_loop: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cues {
    pub track: String,
    pub cues: Vec<Cue>,
}

// ---------------------------------------------------------------------------------------------
// Engine protocol shapes the library reads and writes (engine-command / engine-event)
// ---------------------------------------------------------------------------------------------

/// The engine's `deck.load` `beat_grid` (also `deck.beatgrid.changed` `beat_grid`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeatGrid {
    pub beats: Vec<f64>,
    pub bpm: f64,
    pub downbeat_index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats_per_bar: Option<u8>,
}

/// `deck.cues.changed` `cue_point`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckMark {
    pub beat: Option<f64>,
    pub ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckHotCue {
    pub index: u8,
    pub beat: Option<f64>,
    pub ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckSavedLoop {
    pub index: u8,
    pub start_beat: f64,
    pub start_ms: f64,
    pub beats: f64,
}

/// The engine's `deck.cues.changed` event, whole or as its body: the envelope (`v`, `frame`, `event`) is accepted and ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckCuesChanged {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    pub deck: u8,
    pub cue_point: DeckMark,
    pub hot_cues: Vec<DeckHotCue>,
    pub saved_loops: Vec<DeckSavedLoop>,
}

/// `{ms}` position of `deck.load`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MsPosition {
    pub ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckLoadHotCue {
    pub index: u8,
    pub position: MsPosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckLoadSavedLoop {
    pub index: u8,
    pub start: MsPosition,
    pub beats: f64,
}

/// `cues_for_deck` output: `deck.load`'s `cue_point`, `hot_cues` and `saved_loops`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckCues {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue_point: Option<MsPosition>,
    pub hot_cues: Vec<DeckLoadHotCue>,
    pub saved_loops: Vec<DeckLoadSavedLoop>,
}

/// One edit-list region or captured source span: `{source_beat, beats}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub source_beat: u64,
    pub beats: u64,
}

/// `engine-clip-ref`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipRef {
    pub path: String,
    pub bpm: f64,
    pub beats: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f64>,
}

/// The engine's `clip.captured` event, whole or as its body: the envelope (`v`, `frame`, `event`) is accepted and ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipCaptured {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    pub seq: u64,
    pub client: Value,
    pub deck: u8,
    pub row: u8,
    pub column: u8,
    pub stems: Vec<Stem>,
    pub clip: ClipRef,
    pub source_regions: Vec<Region>,
    pub frames: u64,
}

// ---------------------------------------------------------------------------------------------
// library-grid and analysis-override
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridMarker {
    pub position_ms: f64,
    pub bpm: f64,
    pub beat_in_bar: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridOrigin {
    User,
    Analysis,
    Rekordbox,
}

impl GridOrigin {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            GridOrigin::User => "user",
            GridOrigin::Analysis => "analysis",
            GridOrigin::Rekordbox => "rekordbox",
        }
    }

    pub(crate) fn parse(s: &str) -> GridOrigin {
        match s {
            "analysis" => GridOrigin::Analysis,
            "rekordbox" => GridOrigin::Rekordbox,
            _ => GridOrigin::User,
        }
    }
}

/// `library-grid`. Exactly one form: `markers`, or `beats` + `bpm` + `downbeat_index`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    pub track: String,
    pub beats_per_bar: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<Vec<GridMarker>>,
    pub locked: bool,
    pub origin: GridOrigin,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downbeat_index: Option<u32>,
}

/// `grid_put` input: `library-grid` minus `updated_at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridInput {
    pub track: String,
    pub beats_per_bar: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<Vec<GridMarker>>,
    pub locked: bool,
    pub origin: GridOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downbeat_index: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OverrideGrid {
    Steady { bpm: f64, anchor_seconds: f64, beats_per_bar: u8 },
    Beats { beats: Vec<f64>, downbeat_index: u32, beats_per_bar: u8 },
    None,
}

/// `analysis-override`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalysisOverride {
    pub schema_version: u8,
    pub track_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<OverrideGrid>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub key: Option<Option<Key>>,
}

// ---------------------------------------------------------------------------------------------
// library-edit-list, library-clip, library-pad-preset
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditList {
    pub uid: String,
    pub track: String,
    pub name: String,
    pub position: u32,
    pub beats_per_bar: u8,
    pub regions: Vec<Region>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipFormat {
    Flac,
    Wav,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipOrigin {
    Captured,
    Imported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MixStems {
    Mix,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClipStems {
    Mix(MixStems),
    Stems(Vec<Stem>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipSource {
    pub track: String,
    pub content_hash: String,
    pub stems: ClipStems,
    pub source_regions: Vec<Region>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub uid: String,
    pub name: String,
    pub colour: Option<Colour>,
    pub file: String,
    pub format: ClipFormat,
    pub sample_rate: u32,
    pub channels: u8,
    pub frames: u64,
    /// The clip's tempo; null, like `beats`, while unknown (a clip re-registered after recovery
    /// until the DJ sets it with `clips_update`).
    pub bpm: Option<f64>,
    pub beats: Option<f64>,
    pub start_ms: f64,
    pub beats_per_bar: u8,
    pub key: Option<Key>,
    pub origin: ClipOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ClipSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_name: Option<String>,
    pub gain_db: f64,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchMode {
    Loop,
    Retrigger,
    Oneshot,
    Gate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quantize {
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "beat")]
    Beat,
    #[serde(rename = "bar")]
    Bar,
    #[serde(rename = "2bars")]
    TwoBars,
    #[serde(rename = "4bars")]
    FourBars,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    pub row: u8,
    pub column: u8,
    pub clip: String,
    pub launch_mode: LaunchMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantize: Option<Quantize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<Colour>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PadPreset {
    pub uid: String,
    pub name: String,
    pub quantize: Quantize,
    pub pads: Vec<Pad>,
    pub created_at: String,
    pub updated_at: String,
}

// ---------------------------------------------------------------------------------------------
// library-history and library-set
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Play {
    pub uid: String,
    pub track: String,
    pub deck: u8,
    pub started_at: String,
    pub played_ms: u64,
    pub counted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_list: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistorySession {
    pub uid: String,
    pub name: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub plays: Vec<Play>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibrarySet {
    pub uid: String,
    pub name: String,
    /// The `automix-arrangement`, stored verbatim.
    pub arrangement: Value,
    pub created_at: String,
    pub updated_at: String,
}

// ---------------------------------------------------------------------------------------------
// library-event
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackChanges {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Merged {
    pub from: String,
    pub into: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Crates,
    Tags,
    Cues,
    Grids,
    Edits,
    Clips,
    PadPresets,
    Sets,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Scan,
    Hash,
    RekordboxImport,
    RekordboxExport,
    ClubExport,
    ClipImport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobCounts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unchanged: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relinked: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventError {
    pub code: crate::ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoredFrom {
    pub file: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum LibraryEvent {
    #[serde(rename = "library.changed")]
    Changed {
        revision: u64,
        external: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracks: Option<TrackChanges>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        merged: Option<Vec<Merged>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        areas: Option<Vec<Area>>,
    },
    #[serde(rename = "library.job")]
    Job {
        job: String,
        kind: JobKind,
        state: JobState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        done: u64,
        total: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        counts: Option<JobCounts>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<EventError>,
    },
    #[serde(rename = "library.recovered")]
    Recovered { corrupt_copy: String, restored_from: Option<RestoredFrom> },
}

// ---------------------------------------------------------------------------------------------
// Small argument and result objects of the Rust API (docs/library.md, Rust API)
// ---------------------------------------------------------------------------------------------

/// `{uids}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Uids {
    pub uids: Vec<String>,
}

/// `{uid}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UidArg {
    pub uid: String,
}

/// `{track}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackArg {
    pub track: String,
}

/// `{}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

/// `{updated}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Updated {
    pub updated: u64,
}

/// `{removed}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Removed {
    pub removed: u64,
}

/// `{deleted}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deleted {
    pub deleted: u64,
}

/// `{tracks}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TracksOut {
    pub tracks: Vec<Track>,
}
