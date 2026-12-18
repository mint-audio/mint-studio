//! The library in the app shell (docs/library.md): the handle opened at start, its events, the checks on every path the
//! webview names, the source scans the shell drives page by page, artwork, and the shell's side of rekordbox exchange
//! and "Export for club" (`Host`).
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mint_studio_library::{
    BeatGrid, ClipRef, ClipsAddCaptured, ClipsImport, ClubExport, EnsureTrack, ErrorCode, EventError, FileFacts, GridClear, Host, JobArg, JobState, Library, LibraryError, LibraryEvent, Located, LookupTrack,
    OpenOptions, Page, RekordboxExport, RekordboxImport, Relocate, RenderEdit, ScanFail, ScanItem, ScanPage, ScanStart, ScanStarted, SourceAvailability, SourceTrack, StemsInfo, Subscription, Track,
    TrackArg, Uids, FILE_PLUGIN,
};
use mint_studio_plugin_host::manifest::SourceAuth;
use mint_studio_plugin_host::rpc::{CallError, ErrorCode as RpcCode};
use mint_studio_plugin_host::source::{LibraryChange, Track as PluginTrack};
use mint_studio_plugin_host::{Event, PluginState, Registry};
use serde_json::Value;
use tokio::runtime::Handle;

use crate::analysis_service::AnalysisService;
use crate::picks::{within, Picks};
use crate::plugins::PluginService;

/// Tracks per `library.scan` request and per `scan_page` (both contracts' maximum).
const SCAN_PAGE: u32 = 500;
/// Removed ids per `scan_page`.
const REMOVED_PER_PAGE: usize = 1000;
/// Largest report JSON `report_read` reads.
const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;
/// The URI scheme that serves covers to the webview (`<scheme>://localhost/<track uid>`).
pub const ARTWORK_SCHEME: &str = "mint-artwork";

pub type Result<T> = std::result::Result<T, LibraryError>;
pub type EmitLibrary = Arc<dyn Fn(&LibraryEvent) + Send + Sync>;

fn error(code: ErrorCode, message: impl Into<String>) -> LibraryError {
    LibraryError::new(code, message)
}

fn invalid(message: impl Into<String>) -> LibraryError {
    error(ErrorCode::InvalidArgument, message)
}

/// Opens `<root>/library.db`: migrations, backups, and recovery of a damaged file (reported as `library.recovered`).
pub fn open(root: &Path) -> Result<Library> {
    std::fs::create_dir_all(root).map_err(|e| error(ErrorCode::IoFailed, format!("{}: {e}", root.display())))?;
    Library::open(&OpenOptions { path: root.join("library.db"), read_only: false })
}

/// The URL the webview shows a track's cover from.
pub fn artwork_url(uid: &str) -> String {
    if cfg!(any(windows, target_os = "android")) {
        format!("http://{ARTWORK_SCHEME}.localhost/{uid}")
    } else {
        format!("{ARTWORK_SCHEME}://localhost/{uid}")
    }
}

/// A track as the webview sees it: a cover the source reports is served by the shell (the webview never fetches artwork).
pub fn present(mut track: Track) -> Track {
    if track.meta.artwork.is_some() {
        track.meta.artwork = Some(artwork_url(&track.uid));
    }
    track
}

fn present_page(mut page: Page) -> Page {
    page.tracks = page.tracks.into_iter().map(present).collect();
    page
}

/// A plugin-api Track as the library stores it.
fn source_track(track: PluginTrack) -> Result<SourceTrack> {
    let value = serde_json::to_value(track).map_err(|e| invalid(e.to_string()))?;
    serde_json::from_value(value).map_err(|e| invalid(format!("the source's track does not read as a library source track: {e}")))
}

/// The library error for a failed plugin call during a scan, resolve or artwork fetch.
fn call_failure(plugin_id: &str, error: &CallError) -> LibraryError {
    let code = match error {
        CallError::Plugin(rpc) if rpc.code == RpcCode::Unsupported => ErrorCode::NotResolvable,
        CallError::Plugin(rpc) if rpc.code == RpcCode::NotFound => ErrorCode::NotFound,
        CallError::Plugin(rpc) if rpc.code == RpcCode::InvalidParams => ErrorCode::InvalidArgument,
        _ => ErrorCode::SourceUnavailable,
    };
    LibraryError::new(code, format!("{plugin_id}: {error}"))
}

/// Everything the library service reaches outside the library.
pub struct Deps {
    pub plugins: Arc<PluginService>,
    pub analysis: Arc<AnalysisService>,
    pub cache_dir: PathBuf,
    pub models_dir: PathBuf,
    pub runtime: Handle,
}

pub struct LibraryService {
    library: Result<Library>,
    root: PathBuf,
    picks: Picks,
    /// Capture paths handed out by `incoming_path` and not yet registered.
    captures: Mutex<HashSet<PathBuf>>,
    plugins: Arc<PluginService>,
    analysis: Arc<AnalysisService>,
    runtime: Handle,
    recovered: Arc<Mutex<Option<LibraryEvent>>>,
    _events: Option<Subscription>,
}

impl LibraryService {
    /// Takes the outcome of [`open`] for the library at `root`, installs the shell's `Host` and forwards every
    /// `library-event` to `emit`.
    pub fn new(opened: Result<Library>, root: PathBuf, deps: Deps, emit: EmitLibrary) -> LibraryService {
        let recovered: Arc<Mutex<Option<LibraryEvent>>> = Arc::default();
        let events = opened.as_ref().ok().map(|library| {
            library.set_host(Arc::new(ShellHost {
                plugins: deps.plugins.clone(),
                analysis: deps.analysis.clone(),
                cache_dir: deps.cache_dir.clone(),
                models_dir: deps.models_dir.clone(),
                runtime: deps.runtime.clone(),
            }));
            let held = recovered.clone();
            library.subscribe(move |event| {
                if matches!(event, LibraryEvent::Recovered { .. }) {
                    *held.lock().expect("recovered lock") = Some(event.clone());
                }
                emit(event);
            })
        });
        LibraryService {
            library: opened,
            root,
            picks: Picks::default(),
            captures: Mutex::default(),
            plugins: deps.plugins,
            analysis: deps.analysis,
            runtime: deps.runtime,
            recovered,
            _events: events,
        }
    }

    /// The open library, or `not_open` naming why the open failed (that error itself was reported once, at open).
    pub fn library(&self) -> Result<&Library> {
        self.library.as_ref().map_err(|e| error(ErrorCode::NotOpen, format!("the library is not open: {e}")))
    }

    pub fn handle(&self) -> Option<&Library> {
        self.library.as_ref().ok()
    }

    pub fn picks(&self) -> &Picks {
        &self.picks
    }

    /// The `library.recovered` this start produced, if any, to announce again once the webview listens.
    pub fn recovered(&self) -> Option<LibraryEvent> {
        self.recovered.lock().expect("recovered lock").clone()
    }

    fn clip_store(&self) -> Result<PathBuf> {
        Ok(self.library()?.clip_store())
    }

    // Tracks

    pub fn tracks_query(&self, query: &mint_studio_library::Query) -> Result<Page> {
        self.library()?.tracks_query(query).map(present_page)
    }

    pub fn tracks_get(&self, input: &Uids) -> Result<mint_studio_library::TracksOut> {
        let mut out = self.library()?.tracks_get(input)?;
        out.tracks = out.tracks.into_iter().map(present).collect();
        Ok(out)
    }

    pub fn tracks_lookup(&self, input: &LookupTrack) -> Result<Track> {
        self.library()?.tracks_lookup(input).map(present)
    }

    pub fn tracks_update(&self, input: &mint_studio_library::TrackUpdate) -> Result<Track> {
        self.library()?.tracks_update(input).map(present)
    }

    /// Folders a source may read: what its grants say, resolved.
    fn granted(&self, plugin_id: &str) -> Vec<PathBuf> {
        self.plugins.registry().granted_folders(plugin_id).unwrap_or_default().into_iter().map(PathBuf::from).collect()
    }

    /// A local file a track location may name: one the user chose, or one in the source's granted folders.
    fn check_file(&self, plugin_id: &str, path: &str) -> Result<FileFacts> {
        let file = Path::new(path);
        let allowed = self.picks.readable(file) || self.granted(plugin_id).iter().any(|root| within(file, root));
        if !allowed {
            return Err(invalid(format!("{path} is neither a file you chose nor in a folder granted to {plugin_id}")));
        }
        let meta = std::fs::metadata(file).map_err(|e| error(ErrorCode::NotFound, format!("{path}: {e}")))?;
        if !meta.is_file() {
            return Err(invalid(format!("{path} is not a file")));
        }
        Ok(FileFacts { path: path.to_owned(), size_bytes: meta.len() })
    }

    /// `tracks_ensure`: a new file location must name a file the user chose; `file` facts must lie in the source's folders.
    pub fn tracks_ensure(&self, input: &EnsureTrack) -> Result<Track> {
        let library = self.library()?;
        let held = || library.tracks_lookup(&LookupTrack::Location { plugin_id: FILE_PLUGIN.into(), track_id: input.track.id.clone() }).is_ok();
        if input.plugin_id == FILE_PLUGIN && input.file.is_none() && held() {
            return library.tracks_ensure(input).map(present);
        }
        if input.plugin_id == FILE_PLUGIN {
            let facts = self.check_file(FILE_PLUGIN, &input.track.id)?;
            if input.file.as_ref().is_some_and(|f| f.path != facts.path) {
                return Err(invalid("a file location's file is the track id"));
            }
        } else if let Some(file) = &input.file {
            let facts = self.check_file(&input.plugin_id, &file.path)?;
            let input = EnsureTrack { file: Some(facts), ..input.clone() };
            return library.tracks_ensure(&input).map(present);
        }
        library.tracks_ensure(input).map(present)
    }

    /// `tracks_relocate`. A `track_id` that is a file the user chose becomes the source's track for that file
    /// (`track.locate`), or a file location when the source does not list it.
    pub async fn tracks_relocate(&self, input: Relocate) -> Result<Track> {
        let library = self.library()?.clone();
        let input = if Path::new(&input.track_id).is_absolute() && self.picks.readable(Path::new(&input.track_id)) {
            let facts = self.check_file(FILE_PLUGIN, &input.track_id)?;
            let located = match input.plugin_id.as_str() {
                FILE_PLUGIN => None,
                plugin => self.plugins.registry().locate(plugin, Path::new(&facts.path)).await.ok(),
            };
            match located {
                Some(track_id) => Relocate { track_id, file: Some(facts), ..input },
                None => Relocate { plugin_id: FILE_PLUGIN.into(), track_id: facts.path.clone(), file: Some(facts), uid: input.uid },
            }
        } else if input.plugin_id == FILE_PLUGIN {
            return Err(invalid(format!("{} is not a file you chose", input.track_id)));
        } else {
            match &input.file {
                Some(file) => Relocate { file: Some(self.check_file(&input.plugin_id, &file.path)?), ..input },
                None => input,
            }
        };
        blocking(move || library.tracks_relocate(&input).map(present)).await
    }

    // Grids

    /// `grid_clear`. Without `beat_grid` the shell supplies the analysis grid of the track's audio (null when analysis
    /// has none), on which the library recomputes cue beats.
    pub fn grid_clear(&self, input: &Value) -> Result<mint_studio_library::Empty> {
        let library = self.library()?;
        if input.get("beat_grid").is_some() {
            let given: GridClear = serde_json::from_value(input.clone()).map_err(|e| invalid(e.to_string()))?;
            return library.grid_clear(&given);
        }
        let TrackArg { track } = serde_json::from_value(input.clone()).map_err(|e| invalid(e.to_string()))?;
        let stored = library.tracks_get(&Uids { uids: vec![track.clone()] })?.tracks.pop().ok_or_else(|| error(ErrorCode::NotFound, format!("no track {track}")))?;
        let beat_grid = stored.content_hash.as_deref().and_then(|hash| analysis_grid(&self.analysis, hash));
        library.grid_clear(&GridClear { track, beat_grid })
    }

    // Clips

    /// `clip_ref` of a stored clip.
    pub fn clip_ref(&self, uid: &str) -> Result<ClipRef> {
        let library = self.library()?;
        let clip = library.clips_list()?.clips.into_iter().find(|c| c.uid == uid).ok_or_else(|| error(ErrorCode::NotFound, format!("no clip {uid}")))?;
        library.clip_ref(&clip)
    }

    /// Where the next capture writes; only paths handed out here pass `clip.capture` and `clips_add_captured`.
    pub fn incoming_path(&self) -> Result<String> {
        let path = self.library()?.incoming_capture_path();
        let text = path.to_str().ok_or_else(|| error(ErrorCode::IoFailed, "the library folder is not valid UTF-8"))?.to_owned();
        self.captures.lock().expect("captures lock").insert(path);
        Ok(text)
    }

    pub fn clips_add_captured(&self, input: &ClipsAddCaptured) -> Result<mint_studio_library::Clip> {
        let path = PathBuf::from(&input.clip_captured.clip.path);
        if !self.captures.lock().expect("captures lock").contains(&path) {
            return Err(invalid(format!("{} is not a capture path the app handed out", path.display())));
        }
        let clip = self.library()?.clips_add_captured(input)?;
        self.captures.lock().expect("captures lock").remove(&path);
        Ok(clip)
    }

    /// `clips_import` of a file the user chose.
    pub fn clips_import(&self, input: &ClipsImport) -> Result<mint_studio_library::Clip> {
        if !self.picks.readable(Path::new(&input.path)) {
            return Err(invalid(format!("{} is not a file you chose", input.path)));
        }
        self.library()?.clips_import(input)
    }

    // Exchange

    pub fn rekordbox_import(&self, input: &RekordboxImport) -> Result<JobArg> {
        if !self.picks.readable(Path::new(&input.path)) {
            return Err(invalid(format!("{} is not a file you chose", input.path)));
        }
        self.library()?.rekordbox_import(input)
    }

    pub fn rekordbox_export(&self, input: &RekordboxExport) -> Result<JobArg> {
        if !self.picks.writable(Path::new(&input.path)) {
            return Err(invalid(format!("{} is not a file you chose to save", input.path)));
        }
        self.library()?.rekordbox_export(input)
    }

    pub fn club_export(&self, input: &ClubExport) -> Result<JobArg> {
        if !self.picks.folder(Path::new(&input.target)) {
            return Err(error(ErrorCode::TargetInvalid, format!("{} is not a folder you chose", input.target)));
        }
        self.library()?.club_export(input)
    }

    /// A report a job wrote: in the library's `reports/`, or a club export's `MintStudio/export-report.json`.
    pub fn report_read(&self, path: &str) -> Result<Value> {
        let file = Path::new(path);
        let reports = self.root.join("reports");
        let club = self.picks.folders().iter().any(|target| within(file, &target.join("MintStudio").join("export-report.json")));
        if !(within(file, &reports) || club) || file.extension().is_none_or(|e| e != "json") {
            return Err(invalid(format!("{path} is not a report of this library")));
        }
        let meta = std::fs::metadata(file).map_err(|e| error(ErrorCode::NotFound, format!("{path}: {e}")))?;
        if meta.len() > MAX_REPORT_BYTES {
            return Err(invalid(format!("{path} is larger than a report can be")));
        }
        let text = std::fs::read_to_string(file).map_err(|e| error(ErrorCode::IoFailed, format!("{path}: {e}")))?;
        serde_json::from_str(&text).map_err(|e| error(ErrorCode::Corrupt, format!("{path}: {e}")))
    }

    /// A path the user may see in the file manager: the library, something chosen, or a source's granted folder.
    pub fn check_reveal(&self, path: &str) -> Result<PathBuf> {
        let file = Path::new(path);
        let granted = || self.plugins.registry().list().iter().flat_map(|p| self.granted(&p.id)).any(|root| within(file, &root));
        if !(within(file, &self.root) || self.picks.known(file) || granted()) {
            return Err(invalid(format!("{path} is not in the library, a folder you chose or a granted folder")));
        }
        crate::picks::canonical(file).filter(|p| p.exists()).ok_or_else(|| error(ErrorCode::NotFound, format!("{path} does not exist")))
    }

    /// The file paths of an engine command (and of the commands in an `export.start` script) are the library's or the
    /// user's: captures where `incoming_path` said, clips from the clip store, recordings and exports where the user chose.
    pub fn check_engine_command(&self, command: &Value) -> std::result::Result<(), String> {
        let text = |v: &Value| v.as_str().map(PathBuf::from);
        match command["cmd"].as_str() {
            Some("clip.capture") => {
                let path = text(&command["path"]).unwrap_or_default();
                if !self.captures.lock().expect("captures lock").contains(&path) {
                    return Err(format!("{} is not a capture path the app handed out", path.display()));
                }
            }
            Some("clip.load") => {
                let path = text(&command["clip"]["path"]).unwrap_or_default();
                let store = self.clip_store().map_err(|e| e.message)?;
                if !within(&path, &store) {
                    return Err(format!("{} is not in the clip store", path.display()));
                }
            }
            Some("record.configure") => {
                if let Some(dir) = text(&command["directory"]) {
                    if !self.picks.folder(&dir) {
                        return Err(format!("{} is not a folder you chose", dir.display()));
                    }
                }
            }
            Some("record.start") | Some("export.start") => {
                if let Some(path) = text(&command["path"]) {
                    if !self.picks.writable(&path) {
                        return Err(format!("{} is not a file you chose to save", path.display()));
                    }
                }
            }
            _ => {}
        }
        command["script"].as_array().into_iter().flatten().try_for_each(|line| self.check_engine_command(line))
    }

    // Scans

    /// `scan_start`: begins a library scan job and pages `library.scan` out of the source in the background. Progress
    /// and the end arrive as `library.job`; `job_cancel` stops it at the next page.
    pub async fn scan_start(&self, plugin_id: &str, full: bool) -> Result<JobArg> {
        let library = self.library()?.clone();
        let registry = self.plugins.registry().clone();
        check_indexed(&registry, plugin_id)?;
        let input = ScanStart { plugin_id: plugin_id.to_owned(), full };
        let started = blocking({
            let library = library.clone();
            move || library.scan_start(&input)
        })
        .await?;
        let job = JobArg { job: started.job.clone() };
        let plugin = plugin_id.to_owned();
        self.runtime.spawn(async move { drive_scan(&library, &registry, &plugin, started).await });
        Ok(job)
    }

    /// Follows the plugin host: a source that serves again is available (and a folder source with `index` is scanned),
    /// one that stops is unavailable, and `library.changed` notifications rescan or fetch the named tracks.
    pub async fn follow_sources(self: Arc<Self>, mut events: tokio::sync::broadcast::Receiver<Event>) {
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let outcome = match event {
                Event::State(status) if status.state.is_serving() => {
                    let available = self.set_available(&status.id, true).await;
                    match (available, self.auto_scanned(&status.id)) {
                        (Ok(()), true) => self.scan_start(&status.id, false).await.map(drop),
                        (outcome, _) => outcome,
                    }
                }
                Event::State(status) if matches!(status.state, PluginState::Failed | PluginState::Disabled) => self.set_available(&status.id, false).await,
                Event::LibraryChanged { plugin_id, change: LibraryChange::Rescan, .. } => self.scan_start(&plugin_id, false).await.map(drop),
                Event::LibraryChanged { plugin_id, change: LibraryChange::Tracks { added, changed, removed }, .. } => {
                    let service = self.clone();
                    self.runtime.spawn(async move {
                        if let Err(e) = service.apply_changes(&plugin_id, added.into_iter().chain(changed).collect(), removed).await {
                            eprintln!("library: {e}");
                        }
                    });
                    Ok(())
                }
                _ => Ok(()),
            };
            if let Err(e) = outcome {
                eprintln!("library: {e}");
            }
        }
    }

    /// The sources `library.scan` covers when it names none: every running source that keeps an index.
    pub fn index_sources(&self) -> Vec<String> {
        let registry = self.plugins.registry();
        registry.list().into_iter().map(|status| status.id).filter(|id| check_indexed(registry, id).is_ok()).collect()
    }

    /// Local folder sources with `index` are kept in the library without being asked; remote ones only on demand.
    fn auto_scanned(&self, plugin_id: &str) -> bool {
        let registry = self.plugins.registry();
        let folder = registry.manifest(plugin_id).and_then(|m| m.source).is_some_and(|s| matches!(s.auth, SourceAuth::Folder { .. }));
        folder && check_indexed(registry, plugin_id).is_ok()
    }

    async fn set_available(&self, plugin_id: &str, available: bool) -> Result<()> {
        let library = self.library()?.clone();
        let input = SourceAvailability { plugin_id: plugin_id.to_owned(), available };
        blocking(move || library.source_availability(&input).map(drop)).await
    }

    /// A `library.changed` naming tracks: `track.get` the added and changed ones and mark the removed ones missing, in a
    /// scan job that ends on the stored watermark so the next incremental scan starts where it did. With no watermark
    /// yet, a full scan runs instead.
    async fn apply_changes(&self, plugin_id: &str, ids: Vec<String>, mut removed: Vec<String>) -> Result<()> {
        let library = self.library()?.clone();
        let registry = self.plugins.registry().clone();
        check_indexed(&registry, plugin_id)?;
        let input = ScanStart { plugin_id: plugin_id.to_owned(), full: false };
        let started = blocking({
            let library = library.clone();
            move || library.scan_start(&input)
        })
        .await?;
        let Some(since) = started.since.clone() else {
            drive_scan(&library, &registry, plugin_id, started).await;
            return Ok(());
        };
        let mut tracks = Vec::with_capacity(ids.len());
        for id in ids {
            match registry.track(plugin_id, &id).await {
                Ok(track) => tracks.push(track),
                Err(CallError::Plugin(rpc)) if rpc.code == RpcCode::NotFound => removed.push(id),
                Err(e) => {
                    fail_scan(&library, &started.job, call_failure(plugin_id, &e)).await;
                    return Ok(());
                }
            }
        }
        let first = PageIn { tracks, removed, reset: false, watermark: Some(since) };
        submit_page(&library, &started.job, plugin_id, first, true).await;
        Ok(())
    }

    // Artwork

    /// The cover of a library track, from its source (`track.artwork` or the host-fetched `artwork` URI).
    pub async fn artwork(&self, uid: &str) -> Result<(&'static str, Vec<u8>)> {
        let library = self.library()?.clone();
        let uids = Uids { uids: vec![uid.to_owned()] };
        let track = blocking(move || library.tracks_get(&uids)).await?.tracks.pop().ok_or_else(|| error(ErrorCode::NotFound, format!("no track {uid}")))?;
        let location = crate::tracks::location(&track).filter(|l| l.plugin_id != FILE_PLUGIN).ok_or_else(|| error(ErrorCode::NotFound, "the track has no source to ask for a cover"))?;
        let registry = self.plugins.registry();
        let source = registry.track(&location.plugin_id, &location.track_id).await.map_err(|e| call_failure(&location.plugin_id, &e))?;
        let art = registry.artwork(&location.plugin_id, &source).await.map_err(|e| call_failure(&location.plugin_id, &e))?;
        Ok((art.mime.as_str(), art.bytes.to_vec()))
    }
}

/// Runs a library call off the async workers.
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| error(ErrorCode::IoFailed, format!("the library call stopped: {e}")))?
}

/// A source the shell can scan: it runs and offers `index`.
fn check_indexed(registry: &Registry, plugin_id: &str) -> Result<()> {
    let serving = registry.status(plugin_id).ok_or_else(|| error(ErrorCode::NotFound, format!("no plugin {plugin_id}")))?.state.is_serving();
    if !serving {
        return Err(error(ErrorCode::SourceUnavailable, format!("{plugin_id} is not running")));
    }
    let capabilities = registry.capabilities(plugin_id).map_err(|e| error(ErrorCode::SourceUnavailable, e.to_string()))?;
    if !capabilities.iter().any(|c| c == "index") {
        return Err(invalid(format!("{plugin_id} does not offer index, so its tracks enter the library as they are used")));
    }
    Ok(())
}

async fn fail_scan(library: &Library, job: &str, failure: LibraryError) {
    let library = library.clone();
    let input = ScanFail { job: job.to_owned(), error: EventError { code: failure.code, message: failure.message } };
    if let Err(e) = blocking(move || library.scan_fail(&input)).await {
        eprintln!("library scan {job}: {e}");
    }
}

/// One source page before it is cut to the library's page limits.
struct PageIn {
    tracks: Vec<PluginTrack>,
    removed: Vec<String>,
    reset: bool,
    watermark: Option<String>,
}

/// Hands one source page to the library, in as many `scan_page` calls as its limits need; the last carries the
/// watermark. Answers whether the scan goes on (`running`); a stop has already ended the job.
async fn submit_page(library: &Library, job: &str, plugin_id: &str, page: PageIn, first: bool) -> bool {
    let mut items = Vec::with_capacity(page.tracks.len());
    for track in page.tracks {
        match source_track(track) {
            Ok(track) => items.push(ScanItem { track, file: None }),
            Err(e) => {
                fail_scan(library, job, LibraryError::new(e.code, format!("{plugin_id}: {}", e.message))).await;
                return false;
            }
        }
    }
    let chunks = items.len().div_ceil(SCAN_PAGE as usize).max(page.removed.len().div_ceil(REMOVED_PER_PAGE)).max(1);
    let mut tracks = items.into_iter();
    let mut removed = page.removed.into_iter();
    for n in 0..chunks {
        let last = n + 1 == chunks;
        let input = ScanPage {
            job: job.to_owned(),
            tracks: tracks.by_ref().take(SCAN_PAGE as usize).collect(),
            removed: removed.by_ref().take(REMOVED_PER_PAGE).collect(),
            reset: page.reset && first && n == 0,
            next: (!last || page.watermark.is_none()).then(|| format!("page-{n}")),
            watermark: if last { page.watermark.clone() } else { None },
            total: None,
        };
        let applied = blocking({
            let library = library.clone();
            move || library.scan_page(&input)
        })
        .await;
        match applied {
            Ok(progress) if progress.state == JobState::Running => {}
            Ok(_) => return false,
            // A refused page leaves the job running; nothing more can be sent, so it ends here.
            Err(e) if e.code == ErrorCode::InvalidArgument => {
                fail_scan(library, job, e).await;
                return false;
            }
            Err(_) => return false,
        }
    }
    true
}

/// Pages a whole `library.scan` into the library job `started`, ending it `done`, `cancelled` or `failed`.
async fn drive_scan(library: &Library, registry: &Registry, plugin_id: &str, started: ScanStarted) {
    let job = started.job.as_str();
    let mut scan = match registry.scan(plugin_id, started.since.as_deref(), SCAN_PAGE) {
        Ok(scan) => scan,
        Err(e) => return fail_scan(library, job, call_failure(plugin_id, &e)).await,
    };
    let mut first = true;
    let mut full = started.since.is_none();
    loop {
        let page = match scan.next_page().await {
            Ok(Some(page)) => page,
            Ok(None) => return,
            Err(e) => return fail_scan(library, job, call_failure(plugin_id, &e)).await,
        };
        if page.reset && !first && !full {
            return fail_scan(library, job, error(ErrorCode::SourceUnavailable, format!("{plugin_id} turned this scan into a full one after its first page; scan again"))).await;
        }
        full |= page.reset;
        let input = PageIn { tracks: page.tracks, removed: page.removed, reset: page.reset, watermark: page.watermark };
        if !submit_page(library, job, plugin_id, input, first).await {
            return;
        }
        first = false;
    }
}

/// The analysis grid of a decoded track in `deck.load` shape, if analysis has one.
/// The analysis grid of a track's audio in `deck.load` shape, without the library's override.
pub fn analysis_grid(analysis: &AnalysisService, content_hash: &str) -> Option<BeatGrid> {
    let result = analysis.result(content_hash, false, None).ok()??;
    let grid = mint_studio_analysis::beat_grid(&result)?;
    Some(BeatGrid { beats: grid.beats, bpm: grid.bpm, downbeat_index: grid.downbeat_index, beats_per_bar: grid.beats_per_bar })
}

/// The shell's side of rekordbox exchange and "Export for club". Called from the library's job threads, so it may block.
struct ShellHost {
    plugins: Arc<PluginService>,
    analysis: Arc<AnalysisService>,
    cache_dir: PathBuf,
    models_dir: PathBuf,
    runtime: Handle,
}

impl Host for ShellHost {
    fn locate(&self, path: &str) -> Option<Located> {
        let size_bytes = std::fs::metadata(path).ok().filter(|m| m.is_file())?.len();
        let registry = self.plugins.registry();
        self.runtime.block_on(async {
            for status in registry.list() {
                let offers = registry.capabilities(&status.id).is_ok_and(|c| c.iter().any(|c| c == "locate"));
                if !status.state.is_serving() || !offers {
                    continue;
                }
                let Ok(track_id) = registry.locate(&status.id, Path::new(path)).await else { continue };
                let Ok(track) = registry.track(&status.id, &track_id).await else { continue };
                let Ok(track) = source_track(track) else { continue };
                return Some(Located { plugin_id: status.id, track, file: Some(FileFacts { path: path.to_owned(), size_bytes }) });
            }
            None
        })
    }

    fn analysis_grid(&self, content_hash: &str) -> Option<BeatGrid> {
        analysis_grid(&self.analysis, content_hash)
    }

    fn resolve_file(&self, plugin_id: &str, track_id: &str) -> std::result::Result<PathBuf, LibraryError> {
        let registry = self.plugins.registry();
        self.runtime.block_on(registry.resolve_audio(plugin_id, track_id, None)).map(|file| file.path).map_err(|e| match call_failure(plugin_id, &e) {
            unresolvable if unresolvable.code == ErrorCode::NotResolvable => unresolvable,
            other => LibraryError::new(ErrorCode::SourceUnavailable, other.message),
        })
    }

    fn stems(&self, content_hash: &str) -> Option<StemsInfo> {
        let models = mint_studio_stems::registry::Registry::open(&self.models_dir).ok()?;
        let cache = mint_studio_stems::cache::Cache::new(&self.cache_dir);
        let mut ids: Vec<&str> = models.ids().collect();
        ids.sort_by_key(|id| *id != crate::prep::DEFAULT_MODEL);
        ids.into_iter().find_map(|id| cache.lookup(content_hash, id)).map(|meta| StemsInfo { model_id: meta.model_id, sample_rate: meta.sample_rate })
    }

    /// The engine has no offline edit-list render (`edit_list` is not in its `hello.features`), so every rendered edit is
    /// skipped `render_failed` and the export goes on.
    fn render_edit(&self, request: &RenderEdit) -> std::result::Result<(), LibraryError> {
        Err(LibraryError::new(ErrorCode::IoFailed, format!("edit list {} cannot be rendered: the engine does not offer edit_list", request.edit_list.uid)))
    }
}

#[cfg(test)]
mod tests;
