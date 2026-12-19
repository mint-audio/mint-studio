//! The automix data model: serde types that serialise to `schemas/automix-request.schema.json`,
//! `schemas/automix-arrangement.schema.json`, `schemas/automix-suggest-request.schema.json` and
//! `schemas/automix-suggestions.schema.json`. Field order is the schema's, so serialisation is canonical.
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

/// The `schema_version` constant; only version 1 exists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SchemaVersion;

impl Serialize for SchemaVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(1)
    }
}

impl<'de> Deserialize<'de> for SchemaVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            1 => Ok(Self),
            other => Err(de::Error::custom(format!("schema_version {other} is not supported, expected 1"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackRef {
    pub plugin_id: String,
    pub track_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vibe {
    Smooth,
    Build,
    Party,
    Wind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bold {
    Subtle,
    Club,
    Wild,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stay {
    Short,
    Medium,
    Long,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub vibe: Vibe,
    pub bold: Bold,
    pub stay: Stay,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    pub lead: bool,
    pub max_decks: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_lead_ms: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Major,
    Minor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub tonic: u8,
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StemState {
    Ready,
    Pending,
    Absent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stems {
    pub state: StemState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SectionKind {
    Intro,
    Verse,
    Build,
    Chorus,
    Drop,
    Break,
    Bridge,
    Outro,
    Other,
}

/// A stretch of a track, in track beats.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub start_beat: f64,
    pub end_beat: f64,
    pub kind: SectionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<f64>,
    /// Absent when the analysis had no voice stem: the stretch counts as partly sung.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_voice: Option<bool>,
}

/// One analysed track, as the Rust core builds it from a source plugin, the analysis and the stem cache.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub track: TrackRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    pub track_hash: String,
    pub duration_seconds: f64,
    pub bpm: f64,
    pub beats: Vec<f64>,
    pub downbeat_index: u32,
    pub beats_per_bar: u8,
    pub key: Option<Key>,
    pub energy: f64,
    pub stems: Stems,
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: SchemaVersion,
    pub seed: u64,
    pub options: Options,
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Arrangement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Preview>,
}

/// `request.preview`: plan only the change from `from` into `to` (docs/automix.md, Transition preview).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub from: TrackRef,
    pub to: TrackRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TransitionKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_beat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_beat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift_semitones: Option<i8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_bpm: Option<f64>,
    pub lead_bars: u8,
    pub tail_bars: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Auto,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stem {
    Voice,
    Drums,
    Bass,
    Rest,
}

impl Stem {
    pub const ALL: [Stem; 4] = [Stem::Voice, Stem::Drums, Stem::Bass, Stem::Rest];

    pub fn name(self) -> &'static str {
        match self {
            Stem::Voice => "voice",
            Stem::Drums => "drums",
            Stem::Bass => "bass",
            Stem::Rest => "rest",
        }
    }
}

/// Track beats per mix beat: 2 when the song counts two of its beats for one of the mix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counting {
    Half,
    One,
    Two,
}

impl Counting {
    pub fn value(self) -> f64 {
        match self {
            Counting::Half => 0.5,
            Counting::One => 1.0,
            Counting::Two => 2.0,
        }
    }
}

impl Serialize for Counting {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Counting::Half => serializer.serialize_f64(0.5),
            Counting::One => serializer.serialize_u8(1),
            Counting::Two => serializer.serialize_u8(2),
        }
    }
}

impl<'de> Deserialize<'de> for Counting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(deserializer)?;
        if value == 0.5 {
            Ok(Counting::Half)
        } else if value == 1.0 {
            Ok(Counting::One)
        } else if value == 2.0 {
            Ok(Counting::Two)
        } else {
            Err(de::Error::custom(format!("counting {value} is not 0.5, 1 or 2")))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempoPoint {
    pub beat: f64,
    pub bpm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp_beats: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Song {
    pub id: String,
    pub track: TrackRef,
    pub track_hash: String,
    /// The stem split the song plays; absent when it plays its full mix (a mix-only load) because its stems are not
    /// ready. Such a song has only a `rest` lane, and only cuts and fades go into or out of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    pub at_beat: f64,
    pub start_beat: f64,
    pub beats: f64,
    pub counting: Counting,
    pub shift_semitones: i8,
    pub locked: bool,
    pub origin: Origin,
}

impl Song {
    /// The track beat that plays at a mix beat.
    pub fn track_beat(&self, mix_beat: f64) -> f64 {
        self.start_beat + (mix_beat - self.at_beat) * self.counting.value()
    }

    pub fn end_beat(&self) -> f64 {
        self.at_beat + self.beats
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lane {
    pub id: String,
    pub song: String,
    pub stem: Stem,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: String,
    pub lane: String,
    pub at_beat: f64,
    pub beats: f64,
    pub gain: f64,
    pub rise: f64,
    pub fall: f64,
    pub muted: bool,
    pub locked: bool,
    pub origin: Origin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransitionKind {
    Swap,
    Tease,
    Drop,
    Fade,
    Cut,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub id: String,
    pub kind: TransitionKind,
    pub from_song: String,
    pub to_song: String,
    pub at_beat: f64,
    pub beats: f64,
    pub locked: bool,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub at_beat: f64,
    pub title: String,
    pub song: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    StemsMissing,
    LockConflict,
    NoFit,
    TempoFar,
    KeyFar,
    GridUnreliable,
    TempoOutOfRange,
    LoadLeadShort,
    DecksExceeded,
    PartOutsideSong,
    InvalidArrangement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub code: Code,
    pub severity: Severity,
    pub message: String,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackRef>,
}

impl Diagnostic {
    pub(crate) fn new(code: Code, severity: Severity, message: impl Into<String>) -> Self {
        Self { code, severity, message: message.into(), reference: None, track: None }
    }

    pub(crate) fn about(mut self, reference: &str) -> Self {
        self.reference = Some(reference.to_string());
        self
    }

    pub(crate) fn of_track(mut self, track: &TrackRef) -> Self {
        self.track = Some(track.clone());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arrangement {
    pub schema_version: SchemaVersion,
    pub id: String,
    pub revision: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_revision: Option<u32>,
    pub seed: u64,
    pub options: Options,
    pub beats_per_bar: u8,
    pub tempo: Vec<TempoPoint>,
    pub total_beats: f64,
    pub songs: Vec<Song>,
    pub lanes: Vec<Lane>,
    pub parts: Vec<Part>,
    pub transitions: Vec<Transition>,
    pub scenes: Vec<Scene>,
    pub excluded: Vec<TrackRef>,
    pub diagnostics: Vec<Diagnostic>,
    /// True only on a transition preview; serialised as `preview: true` then and left out otherwise.
    #[serde(default, skip_serializing_if = "is_false", deserialize_with = "only_true")]
    pub preview: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The schema's `preview: const true`: the field is absent or true, never false.
fn only_true<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    if bool::deserialize(deserializer)? {
        Ok(true)
    } else {
        Err(de::Error::custom("preview is present only as true"))
    }
}

impl Arrangement {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }
}

/// What `suggest` reads of one track: a request track without its beat times.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facts {
    pub track: TrackRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    pub track_hash: String,
    pub duration_seconds: f64,
    pub bpm: f64,
    pub downbeat_index: u32,
    pub beats_per_bar: u8,
    pub key: Option<Key>,
    pub energy: f64,
    pub stems: Stems,
    pub sections: Vec<Section>,
}

impl Facts {
    /// The facts of a request track: everything but its beat times.
    pub fn of(track: &Track) -> Facts {
        Facts {
            track: track.track.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            track_hash: track.track_hash.clone(),
            duration_seconds: track.duration_seconds,
            bpm: track.bpm,
            downbeat_index: track.downbeat_index,
            beats_per_bar: track.beats_per_bar,
            key: track.key,
            energy: track.energy,
            stems: track.stems.clone(),
            sections: track.sections.clone(),
        }
    }
}

/// One of the tracks just played; the last of `current` is the outgoing track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Current {
    pub facts: Facts,
    pub shift_semitones: i8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Any,
    Keep,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestOptions {
    pub limit: u16,
    pub direction: Direction,
    pub bold: Bold,
    pub max_shift_semitones: u8,
    pub require_stems: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_bpm: Option<f64>,
}

/// The whole input of `suggest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestRequest {
    pub schema_version: SchemaVersion,
    pub current: Vec<Current>,
    pub candidates: Vec<Facts>,
    pub options: SuggestOptions,
}

/// Each part of a score is a gap: 0 fits perfectly, 1 not at all.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoreParts {
    pub tempo: f64,
    pub key: f64,
    pub energy: f64,
    pub vocal: f64,
    pub artist: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempoFit {
    pub own_bpm: f64,
    pub change_percent: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    Same,
    Relative,
    Adjacent,
    Diagonal,
    EnergyBoost,
    Far,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyFit {
    pub relation: Relation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_camelot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_camelot: Option<String>,
    #[serde(rename = "move", default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<i8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnergyFit {
    pub delta: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VocalFit {
    pub outgoing_sung: f64,
    pub incoming_sung: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitionAdvice {
    pub kind: TransitionKind,
    pub bars: u8,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    pub rank: u32,
    pub track: TrackRef,
    pub track_hash: String,
    pub score: f64,
    pub parts: ScoreParts,
    pub counting: Counting,
    pub shift_semitones: i8,
    pub tempo: TempoFit,
    pub key: KeyFit,
    pub energy: EnergyFit,
    pub vocal: VocalFit,
    pub transition: TransitionAdvice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipCode {
    Current,
    Duplicate,
    StemsMissing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skipped {
    pub track: TrackRef,
    pub code: SkipCode,
}

/// The output of `suggest`: the best follow-ups first, and the candidates left out in input order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestions {
    pub schema_version: SchemaVersion,
    pub from: TrackRef,
    pub master_bpm: f64,
    pub suggestions: Vec<Suggestion>,
    pub skipped: Vec<Skipped>,
}
