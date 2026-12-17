//! Provisioning: what is installed, and installing stem and analysis model weights and ONNX Runtime packs into the app data directory
//! with progress, sha256 verification, resumable downloads, cancel and atomic placement. Contract: `docs/stems.md`.
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::device;
use crate::error::ProvisionError;
use crate::fetch::{self, Location};
use crate::policy::os_order;
use crate::registry::{FileCheck, Registry};
use crate::runtime::{Packs, LIBRARY};
use crate::splitter::CancelToken;
use crate::types::{
    AnalysisModelStatus, Asset, AssetKind, License, ModelFile, ModelMeta, ModelState, ModelStatus, PackManifest, PackSource, PackState, PackStatus, Provider, ProvisionErrorCode as Code, ProvisionEvent,
    ProvisionEventKind, ProvisionStage, ProvisionStatus, Sources,
};

/// Staging directory inside the models and runtime directories, so placement is a rename on the same volume.
const DOWNLOADS: &str = ".downloads";
const MANIFEST: &str = "pack.json";
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const LOCK_PATIENCE: Duration = Duration::from_secs(1);

/// Where provisioned files live: `<data>/models` and `<data>/runtime/<provider>/`, the directories the splitter reads.
#[derive(Debug, Clone)]
pub struct DataDirs {
    pub models: PathBuf,
    pub runtime: PathBuf,
}

impl DataDirs {
    pub fn under(data: &Path) -> Self {
        Self { models: data.join("models"), runtime: data.join("runtime") }
    }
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
    let invalid = |why: String| ProvisionError::new(Code::ManifestInvalid, format!("{}: {why}", path.display()));
    let text = fs::read_to_string(path).map_err(|e| invalid(e.to_string()))?;
    let sources: Sources = serde_json::from_str(&text).map_err(|e| invalid(e.to_string()))?;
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

pub struct Provisioner {
    dirs: DataDirs,
    sources: Sources,
    registry: Registry,
}

impl Provisioner {
    pub fn new(dirs: DataDirs, sources: Sources) -> Result<Self, ProvisionError> {
        let registry = Registry::open(&dirs.models).map_err(|e| ProvisionError::new(Code::ManifestInvalid, e.message))?;
        Ok(Self { dirs, sources, registry })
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
            if !device::list(provider).iter().any(|d| !d.integrated) {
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
        let sink = RefCell::new(emit);
        let send = |kind: ProvisionEventKind| (sink.borrow_mut())(ProvisionEvent { job_id: job_id.to_owned(), kind });
        let reporter = Reporter { asset: asset.clone(), send: &send, total: RefCell::new(0), last: RefCell::new(HashMap::new()) };
        let result = match asset.kind {
            AssetKind::Model => self.install_model(&asset.id, options, cancel, &reporter),
            AssetKind::AnalysisModel => self.install_analysis(&asset.id, options, cancel, &reporter),
            AssetKind::RuntimePack => self.install_pack(&asset.id, cancel, &reporter),
        };
        match &result {
            Ok(already_installed) => send(ProvisionEventKind::Done { asset: asset.clone(), already_installed: *already_installed }),
            Err(e) if e.code == Code::Cancelled => send(ProvisionEventKind::Cancelled { asset: asset.clone() }),
            Err(e) => send(ProvisionEventKind::Failed { asset: asset.clone(), error_code: e.code, message: e.message.clone() }),
        }
        result.map(|_| ())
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
        PackStatus { source_configured: self.sources.runtime_packs.contains_key(&id), devices: device::list(provider).into_iter().map(|d| d.name).collect(), pack_id: id, provider, state, ort_version }
    }

    fn install_model(&self, model_id: &str, options: InstallOptions, cancel: &CancelToken, reporter: &Reporter) -> Result<bool, ProvisionError> {
        let meta = self.registry.get(model_id).map_err(|e| ProvisionError::new(Code::SourceMissing, e.message))?;
        for m in std::iter::once(meta).chain(self.stages(model_id)?) {
            consent(&m.name, &m.license, options)?;
        }
        self.install_weights(&self.stage_weights(model_id)?, cancel, reporter)
    }

    fn install_analysis(&self, id: &str, options: InstallOptions, cancel: &CancelToken, reporter: &Reporter) -> Result<bool, ProvisionError> {
        let meta = self.registry.analysis(id).map_err(|e| ProvisionError::new(Code::SourceMissing, e.message))?;
        consent(&meta.name, &meta.license, options)?;
        self.install_weights(&[self.analysis_weights(id)?], cancel, reporter)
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
        let provider = id
            .strip_suffix(&format!("-{}", std::env::consts::OS))
            .and_then(|p| p.parse::<Provider>().ok())
            .ok_or_else(|| ProvisionError::new(Code::ManifestInvalid, format!("'{id}' is not a runtime pack for {}; expected <provider>-{}", std::env::consts::OS, std::env::consts::OS)))?;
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

fn consent(name: &str, license: &License, options: InstallOptions) -> Result<(), ProvisionError> {
    if license.verified || options.accept_unverified_license {
        return Ok(());
    }
    Err(ProvisionError::new(Code::LicenseUnverified, format!("{name}: the license ({} as stated by the publisher) is not verified; installing needs the user's consent", license.spdx)))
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
