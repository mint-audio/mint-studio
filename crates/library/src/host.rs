//! What the library asks of the app shell: the work it cannot do itself because it never talks to
//! source plugins, the analysis cache, the stems cache or the engine (docs/library.md).
//!
//! The app shell implements [`Host`] once and hands it to [`crate::Library::set_host`]. Without a
//! host, rekordbox import keeps every file as an `app.mint.studio.file` location, exports carry no
//! TEMPO for tracks without a grid override, and "Export for club" skips remote tracks
//! (`source_unavailable`) and every rendered edit (`render_failed`).

use crate::error::LibraryError;
use crate::tracks::SourceTrack;
use crate::types::{BeatGrid, EditList, FileFacts};
use std::path::PathBuf;

/// A file a source lists: plugin-api `track.locate` followed by `track.get`.
#[derive(Debug, Clone, PartialEq)]
pub struct Located {
    pub plugin_id: String,
    pub track: SourceTrack,
    pub file: Option<FileFacts>,
}

/// A finished stem split (the stems cache entry's `meta.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StemsInfo {
    pub model_id: String,
    pub sample_rate: u32,
}

/// One edit list to render through the engine's offline export (docs/engine-protocol.md, Edit
/// list) to a 16-bit WAV starting at the first region's first beat: the sum of the track's four
/// stems at the stems' sample rate when `stems` is given, else the track's decoded full mix
/// (a mix-only load) at its own sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderEdit {
    pub track: String,
    pub content_hash: String,
    pub edit_list: EditList,
    /// The effective grid the regions count beats on (`deck.load` shape).
    pub beat_grid: BeatGrid,
    /// The finished split to render from; `None` renders the full mix.
    pub stems: Option<StemsInfo>,
    /// The track's audio file, the one the export copies; a full-mix render decodes it.
    pub source: PathBuf,
    /// Where to write the WAV.
    pub output: PathBuf,
}

/// The app shell's side of rekordbox exchange and "Export for club".
pub trait Host: Send + Sync {
    /// The source track of a file on disk, if a source with `locate` lists it.
    fn locate(&self, path: &str) -> Option<Located>;

    /// The analysis beat grid of a decoded track, if analysis has one.
    fn analysis_grid(&self, content_hash: &str) -> Option<BeatGrid>;

    /// A local file holding a remote track's audio, through the plugin host's resolve cache.
    /// Errors carry `not_resolvable` (no `resolve`) or `source_unavailable` (offline, disabled).
    fn resolve_file(&self, plugin_id: &str, track_id: &str) -> Result<PathBuf, LibraryError>;

    /// The track's finished stem split, if its cache entry is `ready`.
    fn stems(&self, content_hash: &str) -> Option<StemsInfo>;

    /// Renders an edit list to `request.output`.
    fn render_edit(&self, request: &RenderEdit) -> Result<(), LibraryError>;
}
