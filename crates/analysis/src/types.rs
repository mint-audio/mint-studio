//! Serde types of `analysis-result` (`docs/analysis.md`, `schemas/analysis-result.schema.json`).
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisResult {
    pub schema_version: u32,
    pub analysis_version: u32,
    pub track_hash: String,
    pub decode_sample_rate: u32,
    pub duration_seconds: f64,
    /// RFC 3339 UTC.
    pub analysed_at: String,
    /// `None` exactly when `grid` is `None`.
    pub bpm: Option<f64>,
    pub grid: Option<Grid>,
    pub key: Option<Key>,
    pub energy: f64,
    pub sections: Vec<Section>,
    pub loudness: Loudness,
    pub models: Models,
    /// Stem model whose voice stem set `has_voice`; absent without stems.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_model_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Dsp,
    Neural,
    User,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    /// Seconds from the start of the decoded PCM, strictly ascending, at least two.
    pub beats: Vec<f64>,
    pub downbeat_index: u32,
    pub beats_per_bar: u8,
    pub trust: f64,
    pub source: Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Major,
    Minor,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Pitch class, 0 = C.
    pub tonic: u8,
    pub mode: Mode,
    pub confidence: f64,
    pub source: Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// Index into `grid.beats`, a downbeat.
    pub start_beat: u32,
    /// Length in beats.
    pub beats: u32,
    pub kind: SectionKind,
    pub energy: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_voice: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loudness {
    pub integrated_lufs: Option<f64>,
    pub true_peak_db: f64,
    pub target_lufs: f64,
    pub gain_db: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRef {
    pub id: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Models {
    pub beats: Option<ModelRef>,
    pub key: Option<ModelRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FallbackPart {
    Beats,
    Key,
}

/// A neural part that was tried and fell back to DSP (`analysis.done.fallback_from`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fallback {
    pub part: FallbackPart,
    pub model_id: String,
    pub reason: String,
}

/// `^[0-9a-f]{64}$`, the stems cache's track hash.
pub fn is_track_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `^[a-z0-9][a-z0-9+._-]{0,63}$`, a stem model id.
pub fn is_model_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+._-".contains(b))
}
