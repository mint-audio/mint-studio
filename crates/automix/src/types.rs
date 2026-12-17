//! The automix data model: serde types that serialise to `schemas/automix-request.schema.json` and
//! `schemas/automix-arrangement.schema.json`. Field order is the schema's, so serialisation is canonical.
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
    pub has_voice: bool,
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
    pub model_id: String,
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
}

impl Arrangement {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }
}
