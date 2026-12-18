//! First-run provisioning of stem models, analysis models and ONNX Runtime packs (`docs/stems.md`, App setup): the
//! `setup_*` commands over the stems crate's `Provisioner`. Installs and imports run on their own threads, report on
//! `setup://event` (`stem-provision-event`, exactly one terminal event per job) and stop on `setup_cancel`. Paths the
//! webview names are honoured only when the user chose them in a system dialog.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mint_studio_stems::engine::{benchmark_all, first_run};
use mint_studio_stems::provision::{read_sources, DataDirs, InstallOptions, PlanRequest, Provisioner};
use mint_studio_stems::splitter::CancelToken;
use mint_studio_stems::types::{Asset, AssetKind, BenchResult, FirstRun, LicenseConsent, PackManifest, Provider, ProvisionErrorCode, ProvisionEvent, ProvisionStatus, SetupPlan, Sources};
use mint_studio_stems::{ProvisionError, SplitError};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::picks::Picks;
use crate::prep::Splitter;
use crate::AppState;

pub type EmitSetup = Arc<dyn Fn(&ProvisionEvent) + Send + Sync>;

/// A rejection: a provisioning code (`stem-provision-event` `error_code`, or `cancelled`) or a stem error code.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SetupFailure {
    pub code: String,
    pub message: String,
}

impl From<ProvisionError> for SetupFailure {
    fn from(e: ProvisionError) -> Self {
        SetupFailure { code: e.code.to_string(), message: e.message }
    }
}

impl From<SplitError> for SetupFailure {
    fn from(e: SplitError) -> Self {
        SetupFailure { code: e.code.to_string(), message: e.message }
    }
}

fn failure(code: ProvisionErrorCode, message: impl Into<String>) -> SetupFailure {
    ProvisionError::new(code, message).into()
}

pub struct SetupService {
    dirs: DataDirs,
    /// The user's sources file, copied in by `setup_use_sources`; merged over the built-in sources when present.
    user_sources: PathBuf,
    provisioner: Mutex<Option<Arc<Provisioner>>>,
    jobs: Mutex<HashMap<String, CancelToken>>,
    splitter: Arc<Splitter>,
    emit: EmitSetup,
}

impl SetupService {
    pub fn new(dirs: DataDirs, user_sources: PathBuf, splitter: Arc<Splitter>, emit: EmitSetup) -> Self {
        SetupService { dirs, user_sources, provisioner: Mutex::new(None), jobs: Mutex::default(), splitter, emit }
    }

    /// The provisioner over the current sources, opened on first use (it reads the model registry).
    pub fn provisioner(&self) -> Result<Arc<Provisioner>, SetupFailure> {
        let mut held = self.provisioner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(provisioner) = held.as_ref() {
            return Ok(provisioner.clone());
        }
        let user = self.user_sources.is_file().then_some(self.user_sources.as_path());
        let opened = Arc::new(Provisioner::new(self.dirs.clone(), Sources::effective(user)?)?);
        *held = Some(opened.clone());
        Ok(opened)
    }

    pub fn status(&self) -> Result<ProvisionStatus, SetupFailure> {
        Ok(self.provisioner()?.status())
    }

    pub fn plan(&self, model_id: Option<&str>, analysis: bool) -> Result<SetupPlan, SetupFailure> {
        Ok(self.provisioner()?.plan(&PlanRequest { model_id, analysis })?)
    }

    /// The stored acceptance covering the asset's current weights, or `None`.
    pub fn consent(&self, asset: &Asset) -> Result<Option<LicenseConsent>, SetupFailure> {
        let stored = self.provisioner()?.consent(asset)?;
        Ok(own_entry(stored, asset))
    }

    /// The licence the user is shown for a stem or analysis model.
    fn license_spdx(&self, asset: &Asset) -> Result<String, SetupFailure> {
        let status = self.status()?;
        let found = match asset.kind {
            AssetKind::Model => status.models.iter().find(|m| m.model_id == asset.id).map(|m| m.license.spdx.clone()),
            AssetKind::AnalysisModel => status.analysis_models.iter().find(|m| m.model_id == asset.id).map(|m| m.license.spdx.clone()),
            AssetKind::RuntimePack => return Err(failure(ProvisionErrorCode::ManifestInvalid, format!("{asset} has no licence to accept"))),
        };
        found.ok_or_else(|| failure(ProvisionErrorCode::SourceMissing, format!("{asset} is not in the model registry")))
    }

    /// Records the user's acceptance of the licence they were shown (`spdx`), which must still be the asset's.
    pub fn record_consent(&self, asset: &Asset, spdx: &str) -> Result<LicenseConsent, SetupFailure> {
        let current = self.license_spdx(asset)?;
        if current != spdx {
            return Err(failure(ProvisionErrorCode::LicenseUnverified, format!("{asset} is licensed {current}, not {spdx}; read the licence again")));
        }
        let stored = self.provisioner()?.record_consent(asset)?;
        own_entry(stored, asset).ok_or_else(|| failure(ProvisionErrorCode::InstallIoFailed, format!("the consent for {asset} was not stored")))
    }

    pub fn discard(&self, asset: &Asset) -> Result<(), SetupFailure> {
        Ok(self.provisioner()?.discard(asset)?)
    }

    /// Reads a runtime pack folder: its `pack.json` and that file's sha256, for the user to confirm.
    pub fn inspect_pack(&self, dir: &Path) -> Result<(PackManifest, String), SetupFailure> {
        let text = std::fs::read_to_string(dir.join("pack.json")).map_err(|e| failure(ProvisionErrorCode::ManifestInvalid, format!("{}: {e}", dir.join("pack.json").display())))?;
        let pack_id = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["pack"].as_str().map(str::to_owned));
        let pack_id = pack_id.ok_or_else(|| failure(ProvisionErrorCode::ManifestInvalid, format!("{}: pack.json names no pack", dir.display())))?;
        Ok(self.provisioner()?.read_pack(&pack_id, dir)?)
    }

    /// Takes another sources file: it is checked, copied into the app data and used from now on.
    pub fn use_sources(&self, path: &Path) -> Result<(), SetupFailure> {
        read_sources(path)?;
        if let Some(parent) = self.user_sources.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ProvisionError::io(parent, e))?;
        }
        let temp = self.user_sources.with_extension("json.tmp");
        std::fs::copy(path, &temp).map_err(|e| ProvisionError::io(&temp, e))?;
        std::fs::rename(&temp, &self.user_sources).map_err(|e| ProvisionError::io(&self.user_sources, e))?;
        *self.provisioner.lock().unwrap_or_else(|p| p.into_inner()) = None;
        Ok(())
    }

    /// Verifies the model and benchmarks every eligible provider (stored results are reused).
    pub fn first_run(&self, model_id: &str, cancel: &CancelToken) -> Result<FirstRun, SetupFailure> {
        let engine = self.splitter.engine().map_err(|e| SetupFailure { code: e.code, message: e.message })?;
        Ok(first_run(&engine, model_id, cancel)?)
    }

    /// Benchmarks one provider again; `force` re-runs stored results.
    pub fn benchmark(&self, model_id: &str, provider: Provider, force: bool) -> Result<Vec<BenchResult>, SetupFailure> {
        let engine = self.splitter.engine().map_err(|e| SetupFailure { code: e.code, message: e.message })?;
        Ok(benchmark_all(&engine, model_id, Some(provider), force, &|| false)?.into_iter().map(|(result, _)| result).collect())
    }

    /// Runs one provisioning job here: registered for `cancel`, its events to the webview and to `also`. Answers once
    /// the job's terminal event is out.
    pub fn run_job(&self, job_id: &str, cancel: CancelToken, also: &mut dyn FnMut(&ProvisionEvent), work: impl FnOnce(&Provisioner, &CancelToken, &mut dyn FnMut(ProvisionEvent)) -> Result<(), ProvisionError>) -> Result<(), SetupFailure> {
        let provisioner = self.provisioner()?;
        {
            let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
            if jobs.contains_key(job_id) {
                return Err(failure(ProvisionErrorCode::InstallBusy, format!("job {job_id} is already running")));
            }
            jobs.insert(job_id.to_owned(), cancel.clone());
        }
        let emit = self.emit.clone();
        let outcome = work(&provisioner, &cancel, &mut |event| {
            emit(&event);
            also(&event);
        });
        self.jobs.lock().unwrap_or_else(|p| p.into_inner()).remove(job_id);
        outcome.map_err(SetupFailure::from)
    }

    /// Starts a job on its own thread; its outcome arrives as `setup://event`.
    fn spawn_job(self: &Arc<Self>, job_id: String, work: impl FnOnce(&Provisioner, &CancelToken, &mut dyn FnMut(ProvisionEvent)) -> Result<(), ProvisionError> + Send + 'static) -> Result<(), SetupFailure> {
        if self.jobs.lock().unwrap_or_else(|p| p.into_inner()).contains_key(&job_id) {
            return Err(failure(ProvisionErrorCode::InstallBusy, format!("job {job_id} is already running")));
        }
        self.provisioner()?;
        let service = self.clone();
        std::thread::Builder::new()
            .name(format!("mint-setup {job_id}"))
            .spawn(move || {
                // A refusal before the job starts has no terminal event of its own; the crate's job wrapper sends one otherwise.
                if let Err(e) = service.run_job(&job_id, CancelToken::default(), &mut |_| {}, work) {
                    eprintln!("setup job {job_id}: {}: {}", e.code, e.message);
                }
            })
            .map(drop)
            .map_err(|e| failure(ProvisionErrorCode::InstallIoFailed, format!("could not start the job: {e}")))
    }

    pub fn cancel(&self, job_id: &str) {
        if let Some(token) = self.jobs.lock().unwrap_or_else(|p| p.into_inner()).get(job_id) {
            token.cancel();
        }
    }
}

/// The entry recorded for the asset itself (a pipeline also stores one per stage), else the first.
fn own_entry(stored: Vec<LicenseConsent>, asset: &Asset) -> Option<LicenseConsent> {
    let own = stored.iter().position(|c| &c.asset == asset);
    let mut stored = stored;
    match own {
        Some(i) => Some(stored.swap_remove(i)),
        None => stored.into_iter().next(),
    }
}

/// A path the user chose in a dialog this session (a file, or one inside a chosen folder).
fn chosen_file(picks: &Picks, path: &str) -> Result<PathBuf, SetupFailure> {
    let file = Path::new(path);
    if !picks.readable(file) {
        return Err(failure(ProvisionErrorCode::InstallIoFailed, format!("{path} is not a file you chose")));
    }
    crate::picks::canonical(file).ok_or_else(|| failure(ProvisionErrorCode::InstallIoFailed, format!("{path} does not exist")))
}

/// A folder the user chose in a dialog this session (or one inside it).
fn chosen_folder(picks: &Picks, path: &str) -> Result<PathBuf, SetupFailure> {
    let dir = Path::new(path);
    if !picks.readable(dir) {
        return Err(failure(ProvisionErrorCode::InstallIoFailed, format!("{path} is not a folder you chose")));
    }
    crate::picks::canonical(dir).filter(|d| d.is_dir()).ok_or_else(|| failure(ProvisionErrorCode::InstallIoFailed, format!("{path} is not a folder")))
}

async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T, SetupFailure> + Send + 'static) -> Result<T, SetupFailure> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| failure(ProvisionErrorCode::InstallIoFailed, format!("the setup call stopped: {e}")))?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanInput {
    model_id: Option<String>,
    #[serde(default)]
    analysis: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetInput {
    asset: Asset,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsentInput {
    asset: Asset,
    spdx: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallInput {
    job_id: String,
    asset: Asset,
    #[serde(default)]
    accept_unverified_license: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportFileInput {
    job_id: String,
    asset: Asset,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirInput {
    dir: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportPackInput {
    job_id: String,
    pack_id: String,
    dir: String,
    confirmed_manifest_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobInput {
    job_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathInput {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelInput {
    model_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkInput {
    model_id: String,
    provider: Provider,
    #[serde(default)]
    force: bool,
}

/// `stem-runtime-pack` preview of a dropped pack folder.
#[derive(Serialize)]
pub struct PackPreview {
    manifest: PackManifest,
    manifest_sha256: String,
}

#[tauri::command]
pub async fn setup_status(state: State<'_, AppState>) -> Result<ProvisionStatus, SetupFailure> {
    let setup = state.setup.clone();
    off_thread(move || setup.status()).await
}

#[tauri::command]
pub async fn setup_plan(state: State<'_, AppState>, input: PlanInput) -> Result<SetupPlan, SetupFailure> {
    let setup = state.setup.clone();
    off_thread(move || setup.plan(input.model_id.as_deref(), input.analysis)).await
}

#[tauri::command]
pub async fn setup_consent(state: State<'_, AppState>, input: AssetInput) -> Result<Option<LicenseConsent>, SetupFailure> {
    let setup = state.setup.clone();
    off_thread(move || setup.consent(&input.asset)).await
}

#[tauri::command]
pub async fn setup_record_consent(state: State<'_, AppState>, input: ConsentInput) -> Result<LicenseConsent, SetupFailure> {
    let setup = state.setup.clone();
    off_thread(move || setup.record_consent(&input.asset, &input.spdx)).await
}

/// Starts an install; progress and the terminal event arrive on `setup://event` with `job_id`.
#[tauri::command]
pub fn setup_install(state: State<'_, AppState>, input: InstallInput) -> Result<(), SetupFailure> {
    let options = InstallOptions { accept_unverified_license: input.accept_unverified_license };
    let (job, asset) = (input.job_id.clone(), input.asset);
    state.setup.spawn_job(input.job_id, move |p, cancel, emit| p.install(&job, &asset, options, cancel, emit))
}

/// Places weights the user chose by hand, verified against the pinned hash.
#[tauri::command]
pub fn setup_import_file(state: State<'_, AppState>, input: ImportFileInput) -> Result<(), SetupFailure> {
    let path = chosen_file(state.library_service.picks(), &input.path)?;
    let (job, asset) = (input.job_id.clone(), input.asset);
    state.setup.spawn_job(input.job_id, move |p, cancel, emit| p.import_file(&job, &asset, &path, cancel, emit))
}

#[tauri::command]
pub async fn setup_inspect_pack(state: State<'_, AppState>, input: DirInput) -> Result<PackPreview, SetupFailure> {
    let dir = chosen_folder(state.library_service.picks(), &input.dir)?;
    let setup = state.setup.clone();
    off_thread(move || setup.inspect_pack(&dir).map(|(manifest, manifest_sha256)| PackPreview { manifest, manifest_sha256 })).await
}

/// Installs a pack folder whose `pack.json` hash the user confirmed.
#[tauri::command]
pub fn setup_import_pack(state: State<'_, AppState>, input: ImportPackInput) -> Result<(), SetupFailure> {
    let dir = chosen_folder(state.library_service.picks(), &input.dir)?;
    let (job, pack, confirmed) = (input.job_id.clone(), input.pack_id, input.confirmed_manifest_sha256);
    state.setup.spawn_job(input.job_id, move |p, cancel, emit| p.import_pack(&job, &pack, &dir, Some(&confirmed), cancel, emit))
}

#[tauri::command]
pub fn setup_cancel(state: State<'_, AppState>, input: JobInput) {
    state.setup.cancel(&input.job_id);
}

/// Drops the resumable downloads of an asset.
#[tauri::command]
pub async fn setup_discard(state: State<'_, AppState>, input: AssetInput) -> Result<(), SetupFailure> {
    let setup = state.setup.clone();
    off_thread(move || setup.discard(&input.asset)).await
}

/// Uses a sources file the user chose; the plan is asked again afterwards.
#[tauri::command]
pub async fn setup_use_sources(state: State<'_, AppState>, input: PathInput) -> Result<(), SetupFailure> {
    let path = chosen_file(state.library_service.picks(), &input.path)?;
    let setup = state.setup.clone();
    off_thread(move || setup.use_sources(&path)).await
}

#[tauri::command]
pub async fn setup_first_run(state: State<'_, AppState>, input: ModelInput) -> Result<FirstRun, SetupFailure> {
    let setup = state.setup.clone();
    off_thread(move || setup.first_run(&input.model_id, &CancelToken::default())).await
}

#[tauri::command]
pub async fn setup_benchmark(state: State<'_, AppState>, input: BenchmarkInput) -> Result<Vec<BenchResult>, SetupFailure> {
    let setup = state.setup.clone();
    off_thread(move || setup.benchmark(&input.model_id, input.provider, input.force)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prep::PrepContext;
    use mint_studio_stems::types::ProvisionEventKind;

    const MODELS: [(&str, &str); 3] = [
        ("htdemucs.json", include_str!("../../../../crates/stems/models/htdemucs.json")),
        ("roformer.json", include_str!("../../../../crates/stems/models/roformer.json")),
        ("roformer+htdemucs.json", include_str!("../../../../crates/stems/models/roformer+htdemucs.json")),
    ];

    fn service(name: &str) -> (Arc<SetupService>, Arc<Mutex<Vec<ProvisionEvent>>>, PathBuf) {
        let root = crate::testutil::scratch_dir(name);
        let dirs = DataDirs::under(&root);
        std::fs::create_dir_all(&dirs.models).unwrap();
        for (file, text) in MODELS {
            std::fs::write(dirs.models.join(file), text).unwrap();
        }
        let splitter = Arc::new(Splitter::new(PrepContext { cache_dir: dirs.cache.clone(), models_dir: dirs.models.clone(), runtime_dir: dirs.runtime.clone() }));
        let seen: Arc<Mutex<Vec<ProvisionEvent>>> = Arc::default();
        let sink = seen.clone();
        let setup = Arc::new(SetupService::new(dirs, root.join("stem-sources.json"), splitter, Arc::new(move |e| sink.lock().unwrap().push(e.clone()))));
        (setup, seen, root)
    }

    #[test]
    fn status_and_plan_need_no_network() {
        let (setup, _, _) = service("setup-plan");
        let status = setup.status().unwrap();
        assert!(status.models.iter().any(|m| m.model_id == "htdemucs"));
        let plan = setup.plan(None, false).unwrap();
        assert_eq!(plan.model_id, "htdemucs");
        assert!(plan.steps.iter().any(|s| s.asset == Asset::model("htdemucs")));
        assert!(setup.consent(&Asset::model("htdemucs")).unwrap().is_none());
    }

    #[test]
    fn consent_is_for_the_licence_the_user_saw() {
        let (setup, _, _) = service("setup-consent");
        let asset = Asset::model("htdemucs");
        let spdx = setup.license_spdx(&asset).unwrap();
        assert_eq!(setup.record_consent(&asset, "WTFPL").unwrap_err().code, "license_unverified");
        let stored = setup.record_consent(&asset, &spdx).unwrap();
        assert_eq!(stored.asset, asset);
        assert_eq!(setup.consent(&asset).unwrap().unwrap().sha256, stored.sha256);
    }

    #[test]
    fn a_wrong_file_fails_its_job_with_one_terminal_event() {
        let (setup, seen, root) = service("setup-import");
        let asset = Asset::model("htdemucs");
        let spdx = setup.license_spdx(&asset).unwrap();
        setup.record_consent(&asset, &spdx).unwrap();
        let fake = root.join("not-weights.onnx");
        std::fs::write(&fake, b"generated, not a model").unwrap();
        let outcome = setup.run_job("job-1", CancelToken::default(), &mut |_| {}, |p, cancel, emit| p.import_file("job-1", &asset, &fake, cancel, emit));
        assert_eq!(outcome.unwrap_err().code, "checksum_mismatch");
        let events = seen.lock().unwrap();
        let terminal: Vec<_> = events.iter().filter(|e| matches!(e.kind, ProvisionEventKind::Failed { .. } | ProvisionEventKind::Done { .. } | ProvisionEventKind::Cancelled { .. })).collect();
        assert_eq!(terminal.len(), 1, "{events:?}");
        assert!(events.iter().all(|e| e.job_id == "job-1"));
    }

    #[test]
    fn another_sources_file_is_checked_and_kept() {
        let (setup, _, root) = service("setup-sources");
        let bad = root.join("bad.json");
        std::fs::write(&bad, "{\"schema_version\": 2}").unwrap();
        assert_eq!(setup.use_sources(&bad).unwrap_err().code, "manifest_invalid");
        let good = root.join("good.json");
        std::fs::write(&good, r#"{"schema_version": 1, "models": {}, "analysis_models": {}, "runtime_packs": {}}"#).unwrap();
        setup.use_sources(&good).unwrap();
        assert!(root.join("stem-sources.json").is_file());
        setup.status().unwrap();
    }

    #[test]
    fn only_chosen_paths_reach_the_provisioner() {
        let root = crate::testutil::scratch_dir("setup-picks");
        std::fs::write(root.join("w.onnx"), b"x").unwrap();
        let picks = Picks::default();
        assert!(chosen_file(&picks, &root.join("w.onnx").to_string_lossy()).is_err());
        picks.remember(crate::picks::Pick::Folder, &root).unwrap();
        assert!(chosen_file(&picks, &root.join("w.onnx").to_string_lossy()).is_ok());
        assert!(chosen_folder(&picks, &root.to_string_lossy()).is_ok());
        assert!(chosen_file(&picks, &root.join("../w.onnx").to_string_lossy()).is_err());
    }
}
