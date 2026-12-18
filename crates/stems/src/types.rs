//! Serde types of the stems contract (`docs/stems.md`, `schemas/stem-*.schema.json`).
use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Cuda,
    Directml,
    Coreml,
    Cpu,
}

impl Provider {
    pub const ALL: [Provider; 4] = [Provider::Cuda, Provider::Directml, Provider::Coreml, Provider::Cpu];

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Cuda => "cuda",
            Provider::Directml => "directml",
            Provider::Coreml => "coreml",
            Provider::Cpu => "cpu",
        }
    }

    pub fn is_gpu(self) -> bool {
        self != Provider::Cpu
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for Provider {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Provider::ALL.into_iter().find(|p| p.as_str() == s).ok_or_else(|| format!("unknown provider '{s}'"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    ProviderLoadFailed,
    ProviderTimeout,
    ProviderCrashed,
    OutOfMemory,
    ModelMissing,
    ModelVerificationFailed,
    ModelIncompatible,
    DecodeFailed,
    GpuBusy,
    CacheIoFailed,
    Cancelled,
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = serde_json::to_value(self).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        f.write_str(&text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Load,
    Split,
    Encode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StemName {
    Voice,
    Drums,
    Bass,
    Rest,
}

pub const STEM_NAMES: [StemName; 4] = [StemName::Voice, StemName::Drums, StemName::Bass, StemName::Rest];

impl StemName {
    pub fn as_str(self) -> &'static str {
        match self {
            StemName::Voice => "voice",
            StemName::Drums => "drums",
            StemName::Bass => "bass",
            StemName::Rest => "rest",
        }
    }
}

// ---- stem-model ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct License {
    pub spdx: String,
    pub verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelFile {
    pub name: String,
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelMeta {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub name: String,
    pub license: License,
    pub stems: Vec<StemName>,
    #[serde(default)]
    pub rest_derived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<ModelFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_samples: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_hop_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub providers: Option<Vec<Provider>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_vram_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_ram_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<Vec<String>>,
}

// ---- stem-cache-meta ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layout {
    StereoPerStem,
    EightChannel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    Flac,
    Wav,
}

impl AudioFormat {
    pub fn extension(self) -> &'static str {
        match self {
            AudioFormat::Flac => "flac",
            AudioFormat::Wav => "wav",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheMeta {
    pub schema_version: u32,
    pub track_hash: String,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    pub model_sha256: String,
    pub layout: Layout,
    pub format: AudioFormat,
    pub files: Vec<String>,
    pub decode_sample_rate: u32,
    pub sample_rate: u32,
    pub duration_seconds: f64,
    pub provider: Provider,
    pub device: String,
    pub ort_version: String,
    pub hop_percent: u8,
    pub split_seconds: f64,
    pub rtf: f64,
    pub created_at: String,
}

// ---- stem-benchmark ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchDevice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    pub name: String,
    pub driver_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_total_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrated: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BenchStatus {
    Ok,
    Failed,
    Timeout,
    Crashed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchResult {
    pub provider: Provider,
    pub device: BenchDevice,
    pub ort_version: String,
    pub model_id: String,
    pub model_sha256: String,
    pub status: BenchStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub timeout_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_chunk_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steady_chunk_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_rtf: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_vram_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blacklisted: Option<bool>,
    pub measured_at: String,
}

/// `<cache>/bench.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchFile {
    pub schema_version: u32,
    pub results: Vec<BenchResult>,
}

impl Default for BenchFile {
    fn default() -> Self {
        Self { schema_version: 1, results: Vec::new() }
    }
}

// ---- stem-event ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FallbackFrom {
    pub provider: Provider,
    pub error_code: ErrorCode,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum EventKind {
    #[serde(rename = "stems.started")]
    Started {
        track_hash: String,
        model_id: String,
        provider: Provider,
        device: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fallback_from: Option<FallbackFrom>,
    },
    #[serde(rename = "stems.progress")]
    Progress {
        stage: Stage,
        fraction: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        eta_seconds: Option<f64>,
    },
    #[serde(rename = "stems.done")]
    Done {
        track_hash: String,
        model_id: String,
        cached: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rtf: Option<f64>,
    },
    #[serde(rename = "stems.failed")]
    Failed { error_code: ErrorCode, message: String },
    #[serde(rename = "stems.cancelled")]
    Cancelled,
    /// A batch job paused at a chunk boundary for a deck load.
    #[serde(rename = "stems.suspended")]
    Suspended { reason: SuspendReason, session_kept: bool },
    #[serde(rename = "stems.resumed")]
    Resumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuspendReason {
    DeckLoad,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub job_id: String,
    #[serde(flatten)]
    pub kind: EventKind,
}

impl Event {
    pub fn is_terminal(&self) -> bool {
        matches!(self.kind, EventKind::Done { .. } | EventKind::Failed { .. } | EventKind::Cancelled)
    }
}

// ---- stem-sources ----

/// Where model weights and runtime packs come from. Locations are `https://` URLs, loopback `http://` URLs, `file://` URLs or absolute paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sources {
    pub schema_version: u32,
    /// Overrides the model's own `file.url`, per single-model id.
    #[serde(default)]
    pub models: BTreeMap<String, ModelSource>,
    /// Per pack id (`cuda-windows`, `cpu-linux`, …): the pack's `pack.json`; its files sit beside it.
    #[serde(default)]
    pub runtime_packs: BTreeMap<String, PackSource>,
    /// Per analysis model id; overrides the model's own `file.url`.
    #[serde(default)]
    pub analysis_models: BTreeMap<String, ModelSource>,
}

impl Default for Sources {
    fn default() -> Self {
        Self { schema_version: 1, models: BTreeMap::new(), runtime_packs: BTreeMap::new(), analysis_models: BTreeMap::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSource {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackSource {
    pub manifest: String,
    /// sha256 of `pack.json`, which in turn pins every file of the pack.
    pub sha256: String,
}

// ---- stem-analysis-model ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisTask {
    Beats,
    Key,
}

/// An ONNX model of track analysis (beats, key), installed by the provisioner and run through [`crate::session::open`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisModelMeta {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub name: String,
    pub task: AnalysisTask,
    pub license: License,
    pub file: ModelFile,
    /// Execution providers verified to run this model.
    pub providers: Vec<Provider>,
    /// Where the model and its weights come from.
    pub upstream: String,
}

// ---- stem-runtime-pack ----

/// `pack.json` of a runtime pack, written by `packaging/runtime-packs/build-pack.mjs`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackManifest {
    pub schema_version: u32,
    pub pack: String,
    pub provider: Provider,
    pub os: String,
    pub ort_version: String,
    pub files: Vec<PackFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackFile {
    pub name: String,
    pub sha256: String,
    pub size_bytes: u64,
}

// ---- stem-provision-status ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Model,
    AnalysisModel,
    RuntimePack,
}

/// Something the provisioner installs: a model (a pipeline installs its stages) or a runtime pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub kind: AssetKind,
    pub id: String,
}

impl Asset {
    pub fn model(id: &str) -> Self {
        Self { kind: AssetKind::Model, id: id.to_owned() }
    }

    pub fn analysis_model(id: &str) -> Self {
        Self { kind: AssetKind::AnalysisModel, id: id.to_owned() }
    }

    pub fn runtime_pack(id: &str) -> Self {
        Self { kind: AssetKind::RuntimePack, id: id.to_owned() }
    }
}

impl fmt::Display for Asset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            AssetKind::Model => write!(f, "model {}", self.id),
            AssetKind::AnalysisModel => write!(f, "analysis model {}", self.id),
            AssetKind::RuntimePack => write!(f, "runtime pack {}", self.id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelState {
    /// Size and sha256 checked.
    Installed,
    /// The file has the right size but its sha256 was not checked yet; installing checks it without downloading.
    Unchecked,
    /// A resumable download exists.
    Partial,
    /// A file with the wrong size is in place; installing replaces it.
    Invalid,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelStatus {
    pub model_id: String,
    pub name: String,
    pub license: License,
    pub state: ModelState,
    pub size_bytes: u64,
    pub downloaded_bytes: u64,
    /// Every weights file has a location (from the model or the sources).
    pub source_configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisModelStatus {
    pub model_id: String,
    pub name: String,
    pub task: AnalysisTask,
    pub license: License,
    pub state: ModelState,
    pub size_bytes: u64,
    pub downloaded_bytes: u64,
    pub source_configured: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackState {
    /// `pack.json` present and every listed file has its size.
    Installed,
    /// A runtime library without `pack.json` (placed by hand); used but not managed.
    Unmanaged,
    /// `pack.json` present but files are missing or have the wrong size; installing replaces the pack.
    Invalid,
    Partial,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackStatus {
    pub pack_id: String,
    pub provider: Provider,
    pub state: PackState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ort_version: Option<String>,
    pub source_configured: bool,
    /// Devices of this provider on this machine; an empty list means the pack would be useless here.
    pub devices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProvisionStatus {
    pub schema_version: u32,
    pub os: String,
    pub models: Vec<ModelStatus>,
    pub analysis_models: Vec<AnalysisModelStatus>,
    pub runtime_packs: Vec<PackStatus>,
}

// ---- stem-provision-event ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvisionStage {
    Download,
    Verify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvisionErrorCode {
    /// No location is configured for the asset.
    SourceMissing,
    /// The source cannot be reached (offline, DNS, refused connection, timeout).
    SourceUnreachable,
    /// The source answered but with an error (HTTP status, missing file).
    SourceFailed,
    /// `curl`, used for HTTP downloads, is not on PATH.
    DownloaderMissing,
    ChecksumMismatch,
    /// The model's license is not verified and the user did not accept that.
    LicenseUnverified,
    /// `pack.json` is malformed, for another pack or OS, or names an unsafe file.
    ManifestInvalid,
    /// Another install of the same asset is running.
    InstallBusy,
    InstallIoFailed,
    Cancelled,
    /// A dropped runtime pack folder whose `pack.json` hash the user did not confirm.
    PackUnconfirmed,
}

impl fmt::Display for ProvisionErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = serde_json::to_value(self).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        f.write_str(&text)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ProvisionEventKind {
    #[serde(rename = "provision.started")]
    Started { asset: Asset, total_bytes: u64, resumed_bytes: u64 },
    #[serde(rename = "provision.progress")]
    Progress { asset: Asset, stage: ProvisionStage, done_bytes: u64, total_bytes: u64, fraction: f64 },
    #[serde(rename = "provision.done")]
    Done { asset: Asset, already_installed: bool },
    #[serde(rename = "provision.failed")]
    Failed { asset: Asset, error_code: ProvisionErrorCode, message: String },
    #[serde(rename = "provision.cancelled")]
    Cancelled { asset: Asset },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProvisionEvent {
    pub job_id: String,
    #[serde(flatten)]
    pub kind: ProvisionEventKind,
}

// ---- stem-first-run ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Selected {
    pub provider: Provider,
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_rtf: Option<f64>,
}

/// Outcome of the first-run benchmark: what a split of this model would use, and every measurement behind it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirstRun {
    pub schema_version: u32,
    pub model_id: String,
    pub selected: Selected,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<FallbackFrom>,
    pub results: Vec<BenchResult>,
    /// Wall time of the whole first run.
    pub seconds: f64,
}

// ---- stem-setup-plan ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Ready,
    NeedsConsent,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanStep {
    pub asset: Asset,
    pub state: StepState,
    /// Bytes still to fetch; 0 for a runtime pack until its `pack.json` is fetched.
    pub remaining_bytes: u64,
    /// The licence to show: always for `needs_consent`, and for a `blocked` step whose licence still needs consent before a manual drop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<License>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_code: Option<ProvisionErrorCode>,
    /// For a `blocked` step: one plain sentence saying what is unavailable and what the user can do instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Expected {
    pub provider: Provider,
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_rtf: Option<f64>,
}

/// What first-run setup recommends for this machine, computed without hashing or network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetupPlan {
    pub schema_version: u32,
    pub os: String,
    pub model_id: String,
    pub reason: String,
    pub expected: Expected,
    pub steps: Vec<PlanStep>,
    pub download_bytes: u64,
    pub benchmark_needed: bool,
}

// ---- stem-consent ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LicenseConsent {
    pub asset: Asset,
    pub spdx: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// sha256 of the weights the consent was given for; other weights ask again.
    pub sha256: String,
    pub accepted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalPackConsent {
    pub pack_id: String,
    pub manifest_sha256: String,
    pub accepted_at: String,
}

/// `<app_data>/consent.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConsentFile {
    pub schema_version: u32,
    pub licenses: Vec<LicenseConsent>,
    pub local_packs: Vec<LocalPackConsent>,
}

impl Default for ConsentFile {
    fn default() -> Self {
        Self { schema_version: 1, licenses: Vec::new(), local_packs: Vec::new() }
    }
}

// ---- stem-batch-request, stem-batch-event ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchItem {
    pub item_id: String,
    pub input: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchRequest {
    pub schema_version: u32,
    pub batch_id: String,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hop_percent: Option<u8>,
    pub items: Vec<BatchItem>,
}

/// Items finished so far; `split + cached + failed` items are done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BatchCounts {
    pub total: usize,
    pub split: usize,
    pub cached: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum BatchEventKind {
    #[serde(rename = "batch.started")]
    Started { model_id: String, total: usize },
    #[serde(rename = "batch.progress")]
    Progress {
        item_id: String,
        #[serde(flatten)]
        counts: BatchCounts,
    },
    #[serde(rename = "batch.done")]
    Done {
        #[serde(flatten)]
        counts: BatchCounts,
    },
    #[serde(rename = "batch.failed")]
    Failed {
        #[serde(flatten)]
        counts: BatchCounts,
        error_code: ErrorCode,
        message: String,
    },
    #[serde(rename = "batch.cancelled")]
    Cancelled {
        #[serde(flatten)]
        counts: BatchCounts,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchEvent {
    pub batch_id: String,
    #[serde(flatten)]
    pub kind: BatchEventKind,
}

impl BatchEvent {
    pub fn is_terminal(&self) -> bool {
        matches!(self.kind, BatchEventKind::Done { .. } | BatchEventKind::Failed { .. } | BatchEventKind::Cancelled { .. })
    }
}
