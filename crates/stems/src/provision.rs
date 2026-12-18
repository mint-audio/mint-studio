//! Provisioning: what is installed, and installing stem and analysis model weights and ONNX Runtime packs into the app data directory
//! with progress, sha256 verification, resumable downloads, cancel and atomic placement. Contract: `docs/stems.md`.
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::bench::BenchStore;
use crate::device::{self, Device};
use crate::error::ProvisionError;
use crate::fetch::{self, Location};
use crate::policy::os_order;
use crate::registry::{FileCheck, Registry};
use crate::runtime::{Packs, LIBRARY};
use crate::splitter::CancelToken;
use crate::types::{
    AnalysisModelStatus, Asset, AssetKind, BenchResult, BenchStatus, ConsentFile, Expected, License, LicenseConsent, LocalPackConsent, ModelFile, ModelMeta, ModelState, ModelStatus, PackManifest,
    PackSource, PackState, PackStatus, PlanStep, Provider, ProvisionErrorCode as Code, ProvisionEvent, ProvisionEventKind, ProvisionStage, ProvisionStatus, SetupPlan, Sources, StepState,
};

/// Staging directory inside the models and runtime directories, so placement is a rename on the same volume.
const DOWNLOADS: &str = ".downloads";
const MANIFEST: &str = "pack.json";
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const LOCK_PATIENCE: Duration = Duration::from_secs(1);
const CHUNK: usize = 1 << 20;
/// The stem model setup recommends when none is asked for.
pub const DEFAULT_MODEL: &str = "htdemucs";
/// Built-in sources: only locations whose sha256 is pinned in this repository (`stem-sources`).
const DEFAULT_SOURCES: &str = include_str!("../sources/default.json");

/// Where provisioned files live: `<data>/models` and `<data>/runtime/<provider>/`, the directories the splitter reads; the
/// stems cache with `bench.json` at `<data>/cache`; the user's setup consents in `<data>/consent.json`.
#[derive(Debug, Clone)]
pub struct DataDirs {
    pub models: PathBuf,
    pub runtime: PathBuf,
    pub cache: PathBuf,
    pub consent: PathBuf,
}

impl DataDirs {
    pub fn under(data: &Path) -> Self {
        Self { models: data.join("models"), runtime: data.join("runtime"), cache: data.join("cache"), consent: data.join("consent.json") }
    }
}

/// What first-run setup is planned for: a stem model (default [`DEFAULT_MODEL`]) and, with `analysis`, the beat and key models.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlanRequest<'a> {
    pub model_id: Option<&'a str>,
    pub analysis: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InstallOptions {
    /// The user accepted a stem or analysis model whose license is not verified (`license.verified: false`).
    pub accept_unverified_license: bool,
}

/// Pack id for a provider on this OS, e.g. `cuda-windows` (the ids of `packaging/runtime-packs/packs.json`).
pub fn pack_id(provider: Provider) -> String {
    format!("{provider}-{}", std::env::consts::OS)
}

/// Reads and checks a `stem-sources` file.
pub fn read_sources(path: &Path) -> Result<Sources, ProvisionError> {
    let text = fs::read_to_string(path).map_err(|e| ProvisionError::new(Code::ManifestInvalid, format!("{}: {e}", path.display())))?;
    parse_sources(&text, &path.display().to_string())
}

impl Sources {
    /// The built-in defaults with the user's sources file (if any) merged over them; the user's entry wins per id.
    pub fn effective(user_file: Option<&Path>) -> Result<Sources, ProvisionError> {
        let mut sources = parse_sources(DEFAULT_SOURCES, "built-in sources")?;
        if let Some(path) = user_file {
            let user = read_sources(path)?;
            sources.models.extend(user.models);
            sources.analysis_models.extend(user.analysis_models);
            sources.runtime_packs.extend(user.runtime_packs);
        }
        Ok(sources)
    }
}

fn parse_sources(text: &str, what: &str) -> Result<Sources, ProvisionError> {
    let invalid = |why: String| ProvisionError::new(Code::ManifestInvalid, format!("{what}: {why}"));
    let sources: Sources = serde_json::from_str(text).map_err(|e| invalid(e.to_string()))?;
    if sources.schema_version != 1 {
        return Err(invalid("unsupported schema_version".into()));
    }
    let weights = sources.models.values().chain(sources.analysis_models.values()).map(|m| &m.url);
    for location in weights.chain(sources.runtime_packs.values().map(|p| &p.manifest)) {
        Location::parse(location).map_err(|e| invalid(e.message))?;
    }
    if let Some((id, _)) = sources.runtime_packs.iter().find(|(_, p)| !is_sha256(&p.sha256)) {
        return Err(invalid(format!("runtime pack {id}: sha256 must be 64 lowercase hex characters")));
    }
    Ok(sources)
}

type Devices = Box<dyn Fn(Provider) -> Vec<Device> + Send + Sync>;

pub struct Provisioner {
    dirs: DataDirs,
    sources: Sources,
    registry: Registry,
    devices: Devices,
    /// Serialises read-modify-write of `consent.json` in this process.
    consent_lock: Mutex<()>,
}

impl Provisioner {
    pub fn new(dirs: DataDirs, sources: Sources) -> Result<Self, ProvisionError> {
        let registry = Registry::open(&dirs.models).map_err(|e| ProvisionError::new(Code::ManifestInvalid, e.message))?;
        Ok(Self { dirs, sources, registry, devices: Box::new(device::list), consent_lock: Mutex::new(()) })
    }

    /// Uses another view of the machine's devices (status, `required` and `plan` read it), e.g. a fixed set in tests.
    pub fn with_devices(mut self, devices: impl Fn(Provider) -> Vec<Device> + Send + Sync + 'static) -> Self {
        self.devices = Box::new(devices);
        self
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// What is installed and what is missing. Cheap: no hashing, no network.
    pub fn status(&self) -> ProvisionStatus {
        let models = self.registry.ids().filter_map(|id| self.model_status(id).ok()).collect();
        let analysis_models = self.registry.analysis_ids().filter_map(|id| self.analysis_status(id).ok()).collect();
        let runtime_packs = os_order().iter().map(|p| self.pack_status(*p)).collect();
        ProvisionStatus { schema_version: 1, os: std::env::consts::OS.to_owned(), models, analysis_models, runtime_packs }
    }

    /// What to install before `model_id` can split here: its weights unless verified, and a runtime pack unless one usable for it is
    /// present (the first GPU provider with a discrete device and a source, else CPU).
    pub fn required(&self, model_id: &str) -> Result<Vec<Asset>, ProvisionError> {
        let mut out = Vec::new();
        if self.model_status(model_id)?.state != ModelState::Installed {
            out.push(Asset::model(model_id));
        }
        let allowed = self.registry.providers(model_id).map_err(|e| ProvisionError::new(Code::ManifestInvalid, e.message))?;
        for provider in os_order().iter().copied().filter(|p| p.is_gpu() && allowed.contains(p)) {
            if !(self.devices)(provider).iter().any(|d| !d.integrated) {
                continue;
            }
            let status = self.pack_status(provider);
            if matches!(status.state, PackState::Installed | PackState::Unmanaged) {
                return Ok(out);
            }
            if status.source_configured {
                out.push(Asset::runtime_pack(&status.pack_id));
                return Ok(out);
            }
        }
        out.extend(self.cpu_pack_if_none());
        Ok(out)
    }

    /// What to install before beats and key can be analysed by model here: every analysis model unless verified, and the CPU
    /// pack unless any pack already provides a runtime library. Without them analysis falls back to DSP (ADR 0006).
    pub fn required_analysis(&self) -> Vec<Asset> {
        let mut out: Vec<Asset> = self.registry.analysis_ids().filter(|id| self.analysis_status(id).is_ok_and(|s| s.state != ModelState::Installed)).map(Asset::analysis_model).collect();
        out.extend(self.cpu_pack_if_none());
        out
    }

    fn cpu_pack_if_none(&self) -> Option<Asset> {
        Packs::new(&self.dirs.runtime).library(Provider::Cpu).is_none().then(|| Asset::runtime_pack(&pack_id(Provider::Cpu)))
    }

    /// Installs one asset, emitting `provision.*` events that end with exactly one of done, failed or cancelled.
    /// Cancel and failure keep verified downloads for a later resume and never place anything.
    pub fn install(&self, job_id: &str, asset: &Asset, options: InstallOptions, cancel: &CancelToken, emit: &mut dyn FnMut(ProvisionEvent)) -> Result<(), ProvisionError> {
        job(job_id, asset, emit, |reporter| match asset.kind {
            AssetKind::Model => self.install_model(&asset.id, options, cancel, reporter),
            AssetKind::AnalysisModel => self.install_analysis(&asset.id, options, cancel, reporter),
            AssetKind::RuntimePack => self.install_pack(&asset.id, cancel, reporter),
        })
    }

    /// Deletes the resumable downloads of an asset.
    pub fn discard(&self, asset: &Asset) -> Result<(), ProvisionError> {
        match asset.kind {
            AssetKind::Model => self.stage_weights(&asset.id)?.iter().try_for_each(|w| self.discard_weights(w.file)),
            AssetKind::AnalysisModel => self.discard_weights(self.analysis_weights(&asset.id)?.file),
            AssetKind::RuntimePack => {
                let downloads = self.dirs.runtime.join(DOWNLOADS);
                let _lock = lock(&downloads, &asset.id)?;
                remove_dir_if_exists(&downloads.join(&asset.id))
            }
        }
    }

    fn stages(&self, model_id: &str) -> Result<Vec<&ModelMeta>, ProvisionError> {
        self.registry.stages(model_id).map_err(|e| ProvisionError::new(Code::SourceMissing, e.message))
    }

    fn model_part(&self, file: &ModelFile) -> PathBuf {
        self.dirs.models.join(DOWNLOADS).join(format!("{}.part", file.sha256))
    }

    /// The weights of every stage of a stem model, each with the location from the sources, else from its own `file.url`.
    fn stage_weights(&self, model_id: &str) -> Result<Vec<Weights<'_>>, ProvisionError> {
        self.stages(model_id)?
            .into_iter()
            .map(|stage| Ok(Weights { id: &stage.id, file: weights(stage)?, source: self.sources.models.get(&stage.id).map(|s| s.url.as_str()) }))
            .collect()
    }

    fn analysis_weights(&self, id: &str) -> Result<Weights<'_>, ProvisionError> {
        let meta = self.registry.analysis(id).map_err(|e| ProvisionError::new(Code::SourceMissing, e.message))?;
        Ok(Weights { id: &meta.id, file: &meta.file, source: self.sources.analysis_models.get(id).map(|s| s.url.as_str()) })
    }

    fn discard_weights(&self, file: &ModelFile) -> Result<(), ProvisionError> {
        let _lock = lock(&self.dirs.models.join(DOWNLOADS), &file.sha256)?;
        remove_if_exists(&self.model_part(file))
    }

    fn model_status(&self, model_id: &str) -> Result<ModelStatus, ProvisionError> {
        let meta = self.registry.get(model_id).map_err(|e| ProvisionError::new(Code::SourceMissing, e.message))?;
        let (state, size_bytes, downloaded_bytes, source_configured) = self.weights_state(&self.stage_weights(model_id)?);
        Ok(ModelStatus { model_id: meta.id.clone(), name: meta.name.clone(), license: meta.license.clone(), state, size_bytes, downloaded_bytes, source_configured, pipeline: meta.pipeline.clone() })
    }

    fn analysis_status(&self, id: &str) -> Result<AnalysisModelStatus, ProvisionError> {
        let meta = self.registry.analysis(id).map_err(|e| ProvisionError::new(Code::SourceMissing, e.message))?;
        let (state, size_bytes, downloaded_bytes, source_configured) = self.weights_state(&[self.analysis_weights(id)?]);
        Ok(AnalysisModelStatus { model_id: meta.id.clone(), name: meta.name.clone(), task: meta.task, license: meta.license.clone(), state, size_bytes, downloaded_bytes, source_configured })
    }

    /// State, total size, bytes present and whether every file has a location; a pipeline is as far as its least provisioned stage.
    fn weights_state(&self, all: &[Weights]) -> (ModelState, u64, u64, bool) {
        let mut states = Vec::new();
        let (mut size_bytes, mut downloaded_bytes, mut source_configured) = (0, 0, true);
        for w in all {
            let file = w.file;
            let part = fs::metadata(self.model_part(file)).map_or(0, |m| m.len().min(file.size_bytes));
            let (state, have) = match self.registry.check(file) {
                FileCheck::Verified => (ModelState::Installed, file.size_bytes),
                FileCheck::Unchecked => (ModelState::Unchecked, file.size_bytes),
                _ if part > 0 => (ModelState::Partial, part),
                FileCheck::WrongSize(_) => (ModelState::Invalid, 0),
                FileCheck::Missing => (ModelState::Missing, 0),
            };
            states.push(state);
            size_bytes += file.size_bytes;
            downloaded_bytes += have;
            source_configured &= w.location().is_some();
        }
        let rank = |s: &ModelState| [ModelState::Missing, ModelState::Invalid, ModelState::Partial, ModelState::Unchecked, ModelState::Installed].iter().position(|x| x == s);
        let state = states.iter().copied().min_by_key(rank).unwrap_or(ModelState::Missing);
        (state, size_bytes, downloaded_bytes, source_configured)
    }

    fn pack_status(&self, provider: Provider) -> PackStatus {
        let id = pack_id(provider);
        let dir = self.dirs.runtime.join(provider.as_str());
        let installed = read_manifest(&dir.join(MANIFEST));
        let (state, ort_version) = match installed {
            Some(manifest) if files_in_place(&dir, &manifest) => (PackState::Installed, Some(manifest.ort_version)),
            Some(_) => (PackState::Invalid, None),
            None if dir.join(LIBRARY).is_file() => (PackState::Unmanaged, None),
            None if fs::read_dir(self.dirs.runtime.join(DOWNLOADS).join(&id)).is_ok_and(|mut d| d.next().is_some()) => (PackState::Partial, None),
            None => (PackState::Missing, None),
        };
        PackStatus { source_configured: self.sources.runtime_packs.contains_key(&id), devices: (self.devices)(provider).into_iter().map(|d| d.name).collect(), pack_id: id, provider, state, ort_version }
    }

    fn install_model(&self, model_id: &str, options: InstallOptions, cancel: &CancelToken, reporter: &Reporter) -> Result<bool, ProvisionError> {
        self.allowed(&Asset::model(model_id), options)?;
        self.install_weights(&self.stage_weights(model_id)?, cancel, reporter)
    }

    fn install_analysis(&self, id: &str, options: InstallOptions, cancel: &CancelToken, reporter: &Reporter) -> Result<bool, ProvisionError> {
        self.allowed(&Asset::analysis_model(id), options)?;
        self.install_weights(&[self.analysis_weights(id)?], cancel, reporter)
    }

    /// Every weights file of a model asset with the licence it is installed under and the asset its consent is stored as
    /// (a pipeline's stages are stored per stage).
    fn licensed_files(&self, asset: &Asset) -> Result<Vec<(Asset, &License, &ModelFile)>, ProvisionError> {
        match asset.kind {
            AssetKind::Model => self.stages(&asset.id)?.into_iter().map(|m| Ok((Asset::model(&m.id), &m.license, weights(m)?))).collect(),
            AssetKind::AnalysisModel => {
                let meta = self.registry.analysis(&asset.id).map_err(|e| ProvisionError::new(Code::SourceMissing, e.message))?;
                Ok(vec![(asset.clone(), &meta.license, &meta.file)])
            }
            AssetKind::RuntimePack => Err(ProvisionError::new(Code::ManifestInvalid, format!("{asset} has no licence to accept; a dropped pack is confirmed by its pack.json hash"))),
        }
    }

    /// The licence shown for an asset: the model's own (a pipeline's is the pipeline's).
    fn license_of(&self, asset: &Asset) -> Result<&License, ProvisionError> {
        let missing = |e: crate::SplitError| ProvisionError::new(Code::SourceMissing, e.message);
        match asset.kind {
            AssetKind::Model => Ok(&self.registry.get(&asset.id).map_err(missing)?.license),
            AssetKind::AnalysisModel => Ok(&self.registry.analysis(&asset.id).map_err(missing)?.license),
            AssetKind::RuntimePack => Err(ProvisionError::new(Code::ManifestInvalid, format!("{asset} has no licence"))),
        }
    }

    /// Whether an asset with an unverified licence still needs the user's consent: not accepted now and not stored in
    /// `consent.json` for the same weights.
    fn needs_consent(&self, asset: &Asset, accepted: bool) -> Result<bool, ProvisionError> {
        if accepted {
            return Ok(false);
        }
        let stored = self.read_consent().unwrap_or_default();
        let files = self.licensed_files(asset)?;
        let own = !self.license_of(asset)?.verified;
        let unconsented = files.iter().any(|(a, license, file)| (own || !license.verified) && !has_license(&stored, a, &file.sha256));
        Ok(unconsented)
    }

    fn allowed(&self, asset: &Asset, options: InstallOptions) -> Result<(), ProvisionError> {
        if !self.needs_consent(asset, options.accept_unverified_license)? {
            return Ok(());
        }
        let license = self.license_of(asset)?;
        Err(ProvisionError::new(Code::LicenseUnverified, format!("{asset}: the license ({} as stated by the publisher) is not verified; installing needs the user's consent", license.spdx)))
    }

    /// The stored licence consents that cover the asset's current weights (one per weights file; empty when none).
    pub fn consent(&self, asset: &Asset) -> Result<Vec<LicenseConsent>, ProvisionError> {
        if asset.kind == AssetKind::RuntimePack {
            return Ok(Vec::new());
        }
        let stored = self.read_consent()?;
        let files = self.licensed_files(asset)?;
        Ok(stored.licenses.into_iter().filter(|c| files.iter().any(|(a, _, f)| &c.asset == a && c.sha256 == f.sha256)).collect())
    }

    /// Records that the user accepted the asset's licence for its current weights (each stage of a pipeline), written
    /// atomically to `consent.json`. Returns the stored entries.
    pub fn record_consent(&self, asset: &Asset) -> Result<Vec<LicenseConsent>, ProvisionError> {
        let files = self.licensed_files(asset)?;
        let own = self.license_of(asset)?;
        let _guard = self.consent_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut stored = self.read_consent()?;
        let now = now();
        let mut recorded = Vec::new();
        for (a, license, file) in files {
            let license = if license.verified { own } else { license };
            stored.licenses.retain(|c| !(c.asset == a && c.sha256 == file.sha256));
            let entry = LicenseConsent { asset: a, spdx: license.spdx.clone(), url: license.url.clone(), sha256: file.sha256.clone(), accepted_at: now.clone() };
            stored.licenses.push(entry.clone());
            recorded.push(entry);
        }
        self.write_consent(&stored)?;
        Ok(recorded)
    }

    fn read_consent(&self) -> Result<ConsentFile, ProvisionError> {
        let path = &self.dirs.consent;
        match fs::read_to_string(path) {
            Ok(text) => {
                let file: ConsentFile = serde_json::from_str(&text).map_err(|e| ProvisionError::new(Code::ManifestInvalid, format!("{}: {e}", path.display())))?;
                if file.schema_version != 1 {
                    return Err(ProvisionError::new(Code::ManifestInvalid, format!("{}: unsupported schema_version", path.display())));
                }
                Ok(file)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ConsentFile::default()),
            Err(e) => Err(ProvisionError::io(path, e)),
        }
    }

    /// Temp file beside `consent.json`, flushed, then renamed over it.
    fn write_consent(&self, file: &ConsentFile) -> Result<(), ProvisionError> {
        let path = &self.dirs.consent;
        let dir = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir).map_err(|e| ProvisionError::io(dir, e))?;
        let temp = dir.join(format!(".consent-{}.tmp", std::process::id()));
        let text = serde_json::to_string_pretty(file).map_err(|e| ProvisionError::io(path, e))?;
        let mut out = File::create(&temp).map_err(|e| ProvisionError::io(&temp, e))?;
        out.write_all(text.as_bytes()).and_then(|_| out.sync_all()).map_err(|e| ProvisionError::io(&temp, e))?;
        drop(out);
        fs::rename(&temp, path).map_err(|e| ProvisionError::io(path, e))
    }

    /// What setup recommends here: the model, the provider it is expected to run on and why, and the assets to install in
    /// order with their state. No hashing, no network.
    pub fn plan(&self, request: &PlanRequest) -> Result<SetupPlan, ProvisionError> {
        let model_id = request.model_id.unwrap_or(DEFAULT_MODEL);
        let (expected, reason) = self.expected(model_id)?;
        let mut assets = self.required(model_id)?;
        if request.analysis {
            for asset in self.required_analysis() {
                if !assets.contains(&asset) {
                    assets.push(asset);
                }
            }
        }
        let steps = assets.into_iter().map(|asset| self.step(asset)).collect::<Result<Vec<_>, _>>()?;
        let download_bytes = steps.iter().filter(|s| s.state != StepState::Blocked).map(|s| s.remaining_bytes).sum();
        let benchmark_needed = expected.projected_rtf.is_none();
        Ok(SetupPlan { schema_version: 1, os: std::env::consts::OS.to_owned(), model_id: model_id.to_owned(), reason, expected, steps, download_bytes, benchmark_needed })
    }

    fn step(&self, asset: Asset) -> Result<PlanStep, ProvisionError> {
        let (remaining_bytes, available, license, unavailable) = match asset.kind {
            AssetKind::Model => {
                let status = self.model_status(&asset.id)?;
                let needs = self.needs_consent(&asset, false)?;
                let unavailable = format!("No download source is configured for {}; choose a sources file or the weights file.", status.name);
                (status.size_bytes - status.downloaded_bytes, status.source_configured || status.state == ModelState::Unchecked, needs.then_some(status.license), unavailable)
            }
            AssetKind::AnalysisModel => {
                let status = self.analysis_status(&asset.id)?;
                let needs = self.needs_consent(&asset, false)?;
                let unavailable = format!("No download source is configured for {}; choose a sources file or the model file.", status.name);
                (status.size_bytes - status.downloaded_bytes, status.source_configured || status.state == ModelState::Unchecked, needs.then_some(status.license), unavailable)
            }
            AssetKind::RuntimePack => {
                let provider = Provider::ALL.into_iter().find(|p| pack_id(*p) == asset.id).map_or("ONNX Runtime", pack_label);
                let unavailable = format!("No download is published for the {provider} runtime pack ({}) yet; choose a sources file or a runtime pack folder.", asset.id);
                (0, self.sources.runtime_packs.contains_key(&asset.id), None, unavailable)
            }
        };
        let (state, blocked_code, blocked_reason) = match (available, &license) {
            (false, _) => (StepState::Blocked, Some(Code::SourceMissing), Some(unavailable)),
            (true, Some(_)) => (StepState::NeedsConsent, None, None),
            (true, None) => (StepState::Ready, None, None),
        };
        Ok(PlanStep { asset, state, remaining_bytes, license, blocked_code, blocked_reason })
    }

    /// The first provider of the OS order that the model allows, with a discrete device that has the VRAM it needs (CUDA,
    /// DirectML) or CoreML, a runtime pack installed or with a source (as [`Provisioner::required`] counts it), and not
    /// blacklisted in `bench.json`; else CPU. The reason names what decided it.
    fn expected(&self, model_id: &str) -> Result<(Expected, String), ProvisionError> {
        let invalid = |e: crate::SplitError| ProvisionError::new(Code::SourceMissing, e.message);
        let meta = self.registry.get(model_id).map_err(invalid)?;
        let stages = self.registry.stages(model_id).map_err(invalid)?;
        let allowed = self.registry.providers(model_id).map_err(invalid)?;
        let needed = stages.iter().filter_map(|m| m.min_vram_mb).max().unwrap_or(0);
        let bench = BenchStore::new(self.dirs.cache.join("bench.json")).load().results;
        let name = &meta.name;
        let mut why: Option<String> = None;
        for provider in os_order().iter().copied().filter(|p| p.is_gpu()) {
            let devices = (self.devices)(provider);
            let Some(first) = devices.first() else { continue };
            if !allowed.contains(&provider) {
                why.get_or_insert(format!("{name} is not verified on {} ({}); it runs on the CPU.", label(provider), first.name));
                continue;
            }
            let ort = self.pack_ort_version(provider);
            for device in &devices {
                if device.integrated {
                    why.get_or_insert(format!("{} is integrated; {name} runs on the CPU.", device.name));
                    continue;
                }
                if provider != Provider::Coreml {
                    match device.vram_total_mb {
                        Some(vram) if vram >= needed => {}
                        Some(vram) => {
                            why.get_or_insert(format!("{} has {vram} MB VRAM and {name} needs {needed} MB; it runs on the CPU.", device.name));
                            continue;
                        }
                        None => {
                            why.get_or_insert(format!("The VRAM of {} is unknown and {name} needs {needed} MB; it runs on the CPU.", device.name));
                            continue;
                        }
                    }
                }
                let pack = self.pack_status(provider);
                if !matches!(pack.state, PackState::Installed | PackState::Unmanaged) && !pack.source_configured {
                    why.get_or_insert(format!("No {} runtime pack is available; {name} runs on the CPU.", label(provider)));
                    continue;
                }
                if let Some(failed) = stages.iter().find_map(|m| blacklisted(&bench, device, m, ort.as_deref())) {
                    let code = failed.error_code.map(|c| c.to_string()).unwrap_or_else(|| format!("{:?}", failed.status).to_lowercase());
                    why.get_or_insert(format!("{} failed its benchmark ({code}); {name} runs on the CPU.", device.name));
                    continue;
                }
                let reason = match device.vram_total_mb {
                    Some(vram) if provider != Provider::Coreml => format!("{} has {vram} MB VRAM, enough for {name} on {}.", device.name, label(provider)),
                    _ => format!("{name} runs on {} ({}).", label(provider), device.name),
                };
                return Ok((Expected { provider, device: device.name.clone(), projected_rtf: projected(&bench, device, &stages, ort.as_deref()) }, reason));
            }
        }
        let cpu = (self.devices)(Provider::Cpu).into_iter().next().unwrap_or_else(device::cpu_device);
        let projected_rtf = projected(&bench, &cpu, &stages, self.pack_ort_version(Provider::Cpu).as_deref());
        let reason = why.unwrap_or_else(|| format!("No discrete GPU with a usable provider; {name} runs on the CPU."));
        Ok((Expected { provider: Provider::Cpu, device: cpu.name, projected_rtf }, reason))
    }

    /// ONNX Runtime version of the pack a provider would load, from its `pack.json` (unknown for packs placed by hand).
    fn pack_ort_version(&self, provider: Provider) -> Option<String> {
        let library = Packs::new(&self.dirs.runtime).library(provider)?;
        read_manifest(&library.parent()?.join(MANIFEST)).map(|m| m.ort_version)
    }

    /// Reads a runtime pack folder chosen by the user: its `pack.json` (checked for this pack id and OS) and that file's
    /// sha256, which the user confirms before [`Provisioner::import_pack`].
    pub fn read_pack(&self, pack_id: &str, dir: &Path) -> Result<(PackManifest, String), ProvisionError> {
        read_pack_bytes(pack_id, dir).map(|(manifest, sha, _)| (manifest, sha))
    }

    /// Places weights the user chose by hand: the file is copied into the downloads directory while hashed, compared with
    /// the asset's pinned size and sha256, and renamed into place. Emits `provision.*` events (stage `verify` only).
    pub fn import_file(&self, job_id: &str, asset: &Asset, path: &Path, cancel: &CancelToken, emit: &mut dyn FnMut(ProvisionEvent)) -> Result<(), ProvisionError> {
        job(job_id, asset, emit, |reporter| {
            let all = match asset.kind {
                AssetKind::Model => self.stage_weights(&asset.id)?,
                AssetKind::AnalysisModel => vec![self.analysis_weights(&asset.id)?],
                AssetKind::RuntimePack => return Err(ProvisionError::new(Code::ManifestInvalid, format!("{asset} is a folder; use import_pack"))),
            };
            self.allowed(asset, InstallOptions::default())?;
            let len = fs::metadata(path).map_err(|e| ProvisionError::io(path, e))?.len();
            let candidates: Vec<&Weights> = all.iter().filter(|w| w.file.size_bytes == len).collect();
            let Some(first) = candidates.first() else {
                let sizes = all.iter().map(|w| w.file.size_bytes.to_string()).collect::<Vec<_>>().join(" or ");
                return Err(ProvisionError::new(Code::ChecksumMismatch, format!("{}: {len} bytes, expected {sizes}", path.display())));
            };
            let downloads = self.dirs.models.join(DOWNLOADS);
            let _locks = candidates.iter().map(|w| lock(&downloads, &w.file.sha256)).collect::<Result<Vec<_>, _>>()?;
            reporter.start(len, 0);
            let temp = downloads.join(format!("{}.import", first.file.sha256));
            let actual = copy_hashing(path, &temp, cancel, &mut |n| reporter.progress(ProvisionStage::Verify, n));
            let Some(matched) = actual.as_ref().ok().and_then(|sha| candidates.iter().find(|w| &w.file.sha256 == sha)) else {
                remove_if_exists(&temp)?;
                let actual = actual?;
                return Err(ProvisionError::new(Code::ChecksumMismatch, format!("{}: sha256 {actual}, expected {}", path.display(), first.file.sha256)));
            };
            let target = self.dirs.models.join(&matched.file.name);
            fs::rename(&temp, &target).map_err(|e| ProvisionError::io(&target, e))?;
            self.registry.record_verified(matched.file);
            Ok(false)
        })
    }

    /// Installs a runtime pack folder the user chose by hand. Refused unless `confirmed_manifest_sha256` is the sha256 of the
    /// folder's `pack.json` (`pack_unconfirmed`); every file is verified against `pack.json` while copied, the pack is placed
    /// atomically as for downloads, and the confirmation is recorded under `local_packs` in `consent.json`.
    pub fn import_pack(&self, job_id: &str, pack_id: &str, dir: &Path, confirmed_manifest_sha256: Option<&str>, cancel: &CancelToken, emit: &mut dyn FnMut(ProvisionEvent)) -> Result<(), ProvisionError> {
        job(job_id, &Asset::runtime_pack(pack_id), emit, |reporter| {
            let provider = pack_provider(pack_id)?;
            // The bytes that were hashed and parsed are the ones compared and placed, even if the folder changes meanwhile.
            let (manifest, sha, bytes) = read_pack_bytes(pack_id, dir)?;
            if confirmed_manifest_sha256 != Some(sha.as_str()) {
                return Err(ProvisionError::new(Code::PackUnconfirmed, format!("{}: the user has not confirmed pack.json with sha256 {sha}", dir.display())));
            }
            let downloads = self.dirs.runtime.join(DOWNLOADS);
            let _lock = lock(&downloads, pack_id)?;
            let target = self.dirs.runtime.join(provider.as_str());
            let already = fs::read(target.join(MANIFEST)).is_ok_and(|installed| installed == bytes) && files_in_place(&target, &manifest);
            if !already {
                reporter.start(manifest.files.iter().map(|f| f.size_bytes).sum(), 0);
                let staging = downloads.join(pack_id);
                let assembled = staging.join(provider.as_str());
                remove_dir_if_exists(&assembled)?;
                fs::create_dir_all(&assembled).map_err(|e| ProvisionError::io(&assembled, e))?;
                let mut base = 0;
                for file in &manifest.files {
                    let (from, to) = (dir.join(&file.name), assembled.join(&file.name));
                    let copied = match fs::metadata(&from) {
                        Ok(m) if m.len() == file.size_bytes => copy_hashing(&from, &to, cancel, &mut |n| reporter.progress(ProvisionStage::Verify, base + n)),
                        Ok(m) => Err(ProvisionError::new(Code::ChecksumMismatch, format!("{}: {} bytes, expected {}", from.display(), m.len(), file.size_bytes))),
                        Err(e) => Err(ProvisionError::new(Code::ChecksumMismatch, format!("{}: {e}", from.display()))),
                    };
                    let verified = copied.and_then(|actual| {
                        if actual == file.sha256 {
                            Ok(())
                        } else {
                            Err(ProvisionError::new(Code::ChecksumMismatch, format!("{}: sha256 {actual}, expected {}", from.display(), file.sha256)))
                        }
                    });
                    if let Err(e) = verified {
                        remove_dir_if_exists(&assembled)?;
                        return Err(e);
                    }
                    base += file.size_bytes;
                }
                let manifest_path = assembled.join(MANIFEST);
                fs::write(&manifest_path, &bytes).map_err(|e| ProvisionError::io(&manifest_path, e))?;
                place(&assembled, &target, &downloads.join(format!("{pack_id}.old")))?;
                remove_dir_if_exists(&staging)?;
            }
            let _guard = self.consent_lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut stored = self.read_consent()?;
            stored.local_packs.retain(|p| !(p.pack_id == pack_id && p.manifest_sha256 == sha));
            stored.local_packs.push(LocalPackConsent { pack_id: pack_id.to_owned(), manifest_sha256: sha, accepted_at: now() });
            self.write_consent(&stored)?;
            Ok(already)
        })
    }

    /// Downloads, verifies and renames into the models directory every file not verified yet; files placed by hand are hashed in
    /// place first. Returns whether nothing had to be downloaded.
    fn install_weights(&self, all: &[Weights], cancel: &CancelToken, reporter: &Reporter) -> Result<bool, ProvisionError> {
        let mut pending = Vec::new();
        for w in all {
            let check = self.registry.check(w.file);
            if !matches!(check, FileCheck::Verified) {
                pending.push((w, check));
            }
        }
        if let Some((w, _)) = pending.iter().find(|(w, c)| !matches!(c, FileCheck::Unchecked) && w.location().is_none()) {
            return Err(w.no_source());
        }
        if pending.is_empty() {
            return Ok(true);
        }
        let total = pending.iter().map(|(w, _)| w.file.size_bytes).sum();
        let resumed = pending.iter().map(|(w, _)| fs::metadata(self.model_part(w.file)).map_or(0, |m| m.len().min(w.file.size_bytes))).sum();
        reporter.start(total, resumed);
        let downloads = self.dirs.models.join(DOWNLOADS);
        let mut base = 0;
        let mut downloaded = false;
        for (w, check) in pending {
            let file = w.file;
            let _lock = lock(&downloads, &file.sha256)?;
            let target = self.dirs.models.join(&file.name);
            if matches!(check, FileCheck::Unchecked) {
                let actual = fetch::hash(&target, cancel, &mut |n| reporter.progress(ProvisionStage::Verify, base + n))?;
                if actual == file.sha256 {
                    self.registry.record_verified(file);
                    reporter.progress(ProvisionStage::Download, base + file.size_bytes);
                    base += file.size_bytes;
                    continue;
                }
            }
            let location = Location::parse(w.location().ok_or_else(|| w.no_source())?)?;
            let part = self.model_part(file);
            fetch::fetch(&location, &part, Some(file.size_bytes), cancel, &mut |n| reporter.progress(ProvisionStage::Download, base + n))?;
            verify(&part, &file.sha256, file.size_bytes, &location, cancel, &mut |n| reporter.progress(ProvisionStage::Verify, base + n))?;
            fs::rename(&part, &target).map_err(|e| ProvisionError::io(&target, e))?;
            self.registry.record_verified(file);
            base += file.size_bytes;
            downloaded = true;
        }
        Ok(!downloaded)
    }

    fn install_pack(&self, id: &str, cancel: &CancelToken, reporter: &Reporter) -> Result<bool, ProvisionError> {
        let provider = pack_provider(id)?;
        let source: &PackSource = self.sources.runtime_packs.get(id).ok_or_else(|| ProvisionError::new(Code::SourceMissing, format!("no source configured for runtime pack {id}")))?;
        let manifest_location = Location::parse(&source.manifest)?;
        let downloads = self.dirs.runtime.join(DOWNLOADS);
        let _lock = lock(&downloads, id)?;
        let staging = downloads.join(id);

        let manifest_part = staging.join(format!("{MANIFEST}.part"));
        remove_if_exists(&manifest_part)?;
        fetch::fetch(&manifest_location, &manifest_part, None, cancel, &mut |_| {})?;
        let bytes = fs::read(&manifest_part).map_err(|e| ProvisionError::io(&manifest_part, e))?;
        remove_if_exists(&manifest_part)?;
        let actual = crate::registry::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
        if actual != source.sha256 {
            return Err(ProvisionError::new(Code::ChecksumMismatch, format!("{manifest_location}: sha256 {actual}, expected {}", source.sha256)));
        }
        let manifest = parse_manifest(&bytes, id, provider).map_err(|why| ProvisionError::new(Code::ManifestInvalid, format!("{manifest_location}: {why}")))?;

        let target = self.dirs.runtime.join(provider.as_str());
        if fs::read(target.join(MANIFEST)).is_ok_and(|installed| installed == bytes) && files_in_place(&target, &manifest) {
            remove_dir_if_exists(&staging)?;
            return Ok(true);
        }
        let staged = |sha: &str| staging.join(sha);
        let present = |f: &crate::types::PackFile| fs::metadata(staged(&f.sha256)).ok().filter(|m| m.len() == f.size_bytes).map(|m| m.len()).or_else(|| fs::metadata(staged(&format!("{}.part", f.sha256))).ok().map(|m| m.len().min(f.size_bytes)));
        let total = manifest.files.iter().map(|f| f.size_bytes).sum();
        reporter.start(total, manifest.files.iter().filter_map(present).sum());
        let mut base = 0;
        for file in &manifest.files {
            let complete = staged(&file.sha256);
            if fs::metadata(&complete).is_ok_and(|m| m.len() == file.size_bytes) {
                // Renamed into place only after its sha256 matched.
                base += file.size_bytes;
                reporter.progress(ProvisionStage::Download, base);
                reporter.progress(ProvisionStage::Verify, base);
                continue;
            }
            let location = manifest_location.sibling(&file.name);
            let part = staged(&format!("{}.part", file.sha256));
            fetch::fetch(&location, &part, Some(file.size_bytes), cancel, &mut |n| reporter.progress(ProvisionStage::Download, base + n))?;
            verify(&part, &file.sha256, file.size_bytes, &location, cancel, &mut |n| reporter.progress(ProvisionStage::Verify, base + n))?;
            fs::rename(&part, &complete).map_err(|e| ProvisionError::io(&complete, e))?;
            base += file.size_bytes;
        }
        if cancel.is_cancelled() {
            return Err(ProvisionError::cancelled());
        }

        let assembled = staging.join(provider.as_str());
        remove_dir_if_exists(&assembled)?;
        fs::create_dir_all(&assembled).map_err(|e| ProvisionError::io(&assembled, e))?;
        let mut placed: HashMap<&str, PathBuf> = HashMap::new();
        for file in &manifest.files {
            let path = assembled.join(&file.name);
            match placed.get(file.sha256.as_str()) {
                Some(first) => fs::copy(first, &path).map(|_| ()),
                None => fs::rename(staged(&file.sha256), &path),
            }
            .map_err(|e| ProvisionError::io(&path, e))?;
            placed.insert(&file.sha256, path);
        }
        let manifest_path = assembled.join(MANIFEST);
        fs::write(&manifest_path, &bytes).map_err(|e| ProvisionError::io(&manifest_path, e))?;
        place(&assembled, &target, &downloads.join(format!("{id}.old")))?;
        remove_dir_if_exists(&staging)?;
        Ok(false)
    }
}

/// Swaps `assembled` in as `target` with renames on one volume; the old pack is restored if the swap fails.
fn place(assembled: &Path, target: &Path, old: &Path) -> Result<(), ProvisionError> {
    remove_dir_if_exists(old)?;
    let had_old = target.exists();
    if had_old {
        fs::rename(target, old).map_err(|e| ProvisionError::io(target, format!("{e} (is the runtime in use? restart the app and install again)")))?;
    }
    if let Err(e) = fs::rename(assembled, target) {
        if had_old {
            let _ = fs::rename(old, target);
        }
        return Err(ProvisionError::io(target, e));
    }
    if had_old {
        remove_dir_if_exists(old)?;
    }
    Ok(())
}

fn verify(part: &Path, sha256: &str, size: u64, location: &Location, cancel: &CancelToken, progress: &mut dyn FnMut(u64)) -> Result<(), ProvisionError> {
    let len = fs::metadata(part).map_err(|e| ProvisionError::io(part, e))?.len();
    let mismatch = |why: String| {
        let _ = fs::remove_file(part);
        Err(ProvisionError::new(Code::ChecksumMismatch, format!("{location}: {why}")))
    };
    if len != size {
        return mismatch(format!("{len} bytes, expected {size}"));
    }
    let actual = fetch::hash(part, cancel, progress)?;
    if actual != sha256 {
        return mismatch(format!("sha256 {actual}, expected {sha256}"));
    }
    Ok(())
}

fn parse_manifest(bytes: &[u8], id: &str, provider: Provider) -> Result<PackManifest, String> {
    let manifest: PackManifest = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if manifest.schema_version != 1 {
        return Err("unsupported schema_version".into());
    }
    if manifest.pack != id || manifest.provider != provider || manifest.os != std::env::consts::OS {
        return Err(format!("describes {} ({} on {}), not {id}", manifest.pack, manifest.provider, manifest.os));
    }
    let mut names = std::collections::HashSet::new();
    for file in &manifest.files {
        let safe = !file.name.is_empty() && file.name != MANIFEST && !file.name.starts_with('.') && file.name.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
        if !safe || !names.insert(file.name.to_ascii_lowercase()) {
            return Err(format!("unsafe or duplicate file name '{}'", file.name));
        }
        if !is_sha256(&file.sha256) {
            return Err(format!("{}: sha256 must be 64 lowercase hex characters", file.name));
        }
    }
    if !names.contains(&LIBRARY.to_ascii_lowercase()) {
        return Err(format!("lists no {LIBRARY}"));
    }
    Ok(manifest)
}

fn read_manifest(path: &Path) -> Option<PackManifest> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn files_in_place(dir: &Path, manifest: &PackManifest) -> bool {
    manifest.files.iter().all(|f| fs::metadata(dir.join(&f.name)).is_ok_and(|m| m.len() == f.size_bytes))
}

/// One weights file to install into the models directory: a stage of a stem model, or an analysis model.
struct Weights<'a> {
    id: &'a str,
    file: &'a ModelFile,
    /// The location from the sources file, which overrides `file.url`.
    source: Option<&'a str>,
}

impl Weights<'_> {
    fn location(&self) -> Option<&str> {
        self.source.or(self.file.url.as_deref())
    }

    fn no_source(&self) -> ProvisionError {
        ProvisionError::new(Code::SourceMissing, format!("no source configured for the weights of model {}", self.id))
    }
}

/// Runs one install job and emits its terminal event: done (with `already_installed` from `work`), failed or cancelled.
fn job(job_id: &str, asset: &Asset, emit: &mut dyn FnMut(ProvisionEvent), work: impl FnOnce(&Reporter) -> Result<bool, ProvisionError>) -> Result<(), ProvisionError> {
    let sink = RefCell::new(emit);
    let send = |kind: ProvisionEventKind| (sink.borrow_mut())(ProvisionEvent { job_id: job_id.to_owned(), kind });
    let reporter = Reporter { asset: asset.clone(), send: &send, total: RefCell::new(0), last: RefCell::new(HashMap::new()) };
    let result = work(&reporter);
    match &result {
        Ok(already_installed) => send(ProvisionEventKind::Done { asset: asset.clone(), already_installed: *already_installed }),
        Err(e) if e.code == Code::Cancelled => send(ProvisionEventKind::Cancelled { asset: asset.clone() }),
        Err(e) => send(ProvisionEventKind::Failed { asset: asset.clone(), error_code: e.code, message: e.message.clone() }),
    }
    result.map(|_| ())
}

/// The provider of a pack id for this OS (`cuda-windows` on Windows), else `manifest_invalid`.
fn pack_provider(id: &str) -> Result<Provider, ProvisionError> {
    let os = std::env::consts::OS;
    id.strip_suffix(&format!("-{os}"))
        .and_then(|p| p.parse::<Provider>().ok())
        .ok_or_else(|| ProvisionError::new(Code::ManifestInvalid, format!("'{id}' is not a runtime pack for {os}; expected <provider>-{os}")))
}

fn has_license(stored: &ConsentFile, asset: &Asset, sha256: &str) -> bool {
    stored.licenses.iter().any(|c| &c.asset == asset && c.sha256 == sha256)
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A pack folder's `pack.json`, checked for this pack id and OS, with its sha256 and the bytes that were hashed.
fn read_pack_bytes(pack_id: &str, dir: &Path) -> Result<(PackManifest, String, Vec<u8>), ProvisionError> {
    let provider = pack_provider(pack_id)?;
    let path = dir.join(MANIFEST);
    let bytes = fs::read(&path).map_err(|e| ProvisionError::new(Code::ManifestInvalid, format!("{}: {e}", path.display())))?;
    let manifest = parse_manifest(&bytes, pack_id, provider).map_err(|why| ProvisionError::new(Code::ManifestInvalid, format!("{}: {why}", path.display())))?;
    let sha = crate::registry::hex(&Sha256::digest(&bytes));
    Ok((manifest, sha, bytes))
}

impl ProvisionStatus {
    /// What a person reads first: whether a stem model and a runtime are installed, what that means for the decks, and the next
    /// step, one sentence per line.
    pub fn summary(&self) -> String {
        let usable = |state: ModelState| matches!(state, ModelState::Installed | ModelState::Unchecked);
        let mut lines = Vec::new();
        let installed: Vec<&str> = self.models.iter().filter(|m| usable(m.state)).map(|m| m.name.as_str()).collect();
        if installed.is_empty() {
            let default = self.models.iter().find(|m| m.model_id == DEFAULT_MODEL).or(self.models.first());
            let install = default.map_or(String::new(), |m| format!(" to install {} ({} MB)", m.name, (m.size_bytes + 500_000) / 1_000_000));
            lines.push(format!("No stem model installed. Decks play the full mix. Run `mint stems setup`{install}."));
        } else {
            lines.push(format!("Stem model installed: {}.", installed.join(", ")));
        }
        let ready = |p: &&PackStatus| matches!(p.state, PackState::Installed | PackState::Unmanaged);
        let runtimes: Vec<&str> = self.runtime_packs.iter().filter(ready).map(|p| p.pack_id.as_str()).collect();
        if !runtimes.is_empty() {
            lines.push(format!("ONNX Runtime installed: {}.", runtimes.join(", ")));
        } else if self.runtime_packs.iter().any(|p| p.source_configured) {
            lines.push("No ONNX Runtime pack installed; `mint stems setup` installs one.".to_owned());
        } else {
            lines.push(format!("No ONNX Runtime pack installed, and none is published for {} yet; choose a sources file or a runtime pack folder.", self.os));
        }
        for pack in self.runtime_packs.iter().filter(|p| p.provider.is_gpu() && !p.devices.is_empty() && !ready(p) && !p.source_configured) {
            lines.push(format!("{} found, but no {} runtime pack is published for {} yet; stems split on the CPU.", pack.devices.join(", "), label(pack.provider), self.os));
        }
        lines.join("\n")
    }
}

/// Name of a provider's runtime pack in a sentence ("the CPU runtime pack", "the CUDA runtime pack").
fn pack_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Cpu => "CPU",
        other => label(other),
    }
}

fn label(provider: Provider) -> &'static str {
    match provider {
        Provider::Cuda => "CUDA",
        Provider::Directml => "DirectML",
        Provider::Coreml => "CoreML",
        Provider::Cpu => "the CPU",
    }
}

/// A stored result for this device and model stage, current for its driver, weights and (when known) runtime.
fn current<'a>(results: &'a [BenchResult], device: &Device, meta: &ModelMeta, ort: Option<&str>) -> Option<&'a BenchResult> {
    let sha = meta.file.as_ref().map(|f| f.sha256.as_str()).unwrap_or_default();
    results.iter().find(|r| {
        r.provider == device.provider
            && r.device.name == device.name
            && r.device.index.unwrap_or(0) == device.index
            && r.model_id == meta.id
            && r.model_sha256 == sha
            && r.device.driver_version == device.driver_version
            && ort.is_none_or(|v| r.ort_version == v)
    })
}

/// A blacklist entry still in force; with the runtime version unknown, any entry for this driver and these weights counts.
fn blacklisted<'a>(results: &'a [BenchResult], device: &Device, meta: &ModelMeta, ort: Option<&str>) -> Option<&'a BenchResult> {
    current(results, device, meta, ort).filter(|r| r.blacklisted == Some(true))
}

/// Real-time factor of the whole model from `ok` results of every stage on the installed runtime.
fn projected(results: &[BenchResult], device: &Device, stages: &[&ModelMeta], ort: Option<&str>) -> Option<f64> {
    let ort = ort?;
    let rtfs: Option<Vec<f64>> = stages.iter().map(|m| current(results, device, m, Some(ort)).filter(|r| r.status == BenchStatus::Ok).and_then(|r| r.projected_rtf)).collect();
    rtfs.filter(|r| !r.is_empty() && r.iter().all(|x| *x > 0.0)).map(|r| 1.0 / r.iter().map(|x| 1.0 / x).sum::<f64>())
}

/// Copies `from` to `to` in 1 MB chunks while hashing, checking `cancel` between chunks; returns the sha256. A cancelled or
/// failed copy deletes `to`.
fn copy_hashing(from: &Path, to: &Path, cancel: &CancelToken, progress: &mut dyn FnMut(u64)) -> Result<String, ProvisionError> {
    let result = (|| {
        let mut input = File::open(from).map_err(|e| ProvisionError::io(from, e))?;
        let mut output = File::create(to).map_err(|e| ProvisionError::io(to, e))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; CHUNK];
        let mut done = 0u64;
        loop {
            if cancel.is_cancelled() {
                return Err(ProvisionError::cancelled());
            }
            let n = input.read(&mut buffer).map_err(|e| ProvisionError::io(from, e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
            output.write_all(&buffer[..n]).map_err(|e| ProvisionError::io(to, e))?;
            done += n as u64;
            progress(done);
        }
        output.sync_all().map_err(|e| ProvisionError::io(to, e))?;
        Ok(crate::registry::hex(&hasher.finalize()))
    })();
    if result.is_err() {
        // Best effort: the error says what went wrong; a leftover is replaced by the next import.
        let _ = fs::remove_file(to);
    }
    result
}

fn weights(meta: &ModelMeta) -> Result<&ModelFile, ProvisionError> {
    meta.file.as_ref().ok_or_else(|| ProvisionError::new(Code::ManifestInvalid, format!("model {} has no weights file", meta.id)))
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// `<dir>/<key>.lock`, held while one install touches that key; another holder makes this one fail with `install_busy`.
fn lock(dir: &Path, key: &str) -> Result<File, ProvisionError> {
    fs::create_dir_all(dir).map_err(|e| ProvisionError::io(dir, e))?;
    let path = dir.join(format!("{key}.lock"));
    let file = File::options().create(true).write(true).truncate(false).open(&path).map_err(|e| ProvisionError::io(&path, e))?;
    // A child process forked elsewhere in this process shares the lock until it execs, so a just-released lock can look held for a moment.
    let deadline = Instant::now() + LOCK_PATIENCE;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(TryLockError::WouldBlock) => return Err(ProvisionError::new(Code::InstallBusy, format!("{key} is being installed by another job"))),
            Err(TryLockError::Error(e)) => return Err(ProvisionError::io(&path, e)),
        }
    }
}

fn remove_if_exists(path: &Path) -> Result<(), ProvisionError> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ProvisionError::io(path, e)),
        _ => Ok(()),
    }
}

fn remove_dir_if_exists(path: &Path) -> Result<(), ProvisionError> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ProvisionError::io(path, e)),
        _ => Ok(()),
    }
}

/// `provision.started` and `provision.progress`: at most 10 a second per stage, monotonic, always the last one.
struct Reporter<'a> {
    asset: Asset,
    send: &'a dyn Fn(ProvisionEventKind),
    total: RefCell<u64>,
    last: RefCell<HashMap<ProvisionStage, (Instant, u64)>>,
}

impl Reporter<'_> {
    fn start(&self, total_bytes: u64, resumed_bytes: u64) {
        *self.total.borrow_mut() = total_bytes;
        (self.send)(ProvisionEventKind::Started { asset: self.asset.clone(), total_bytes, resumed_bytes });
    }

    fn progress(&self, stage: ProvisionStage, done: u64) {
        let total = *self.total.borrow();
        let done = done.min(total);
        let now = Instant::now();
        {
            let mut last = self.last.borrow_mut();
            if let Some((at, previous)) = last.get(&stage) {
                if done <= *previous || (done < total && now.duration_since(*at) < PROGRESS_INTERVAL) {
                    return;
                }
            }
            last.insert(stage, (now, done));
        }
        let fraction = if total == 0 { 1.0 } else { done as f64 / total as f64 };
        (self.send)(ProvisionEventKind::Progress { asset: self.asset.clone(), stage, done_bytes: done, total_bytes: total, fraction });
    }
}
