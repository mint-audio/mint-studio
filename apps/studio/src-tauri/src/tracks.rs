//! From a track the webview names to the audio file the shell reads: through its source plugin (which checks its own
//! granted folders), or for the library's reserved file locations only when the library holds that location.
use std::path::PathBuf;

use mint_studio_library::{Library, Location, LocationStatus, LookupTrack, Query, Scope, Track, Uids, FILE_PLUGIN};
use serde_json::{json, Value};

use crate::plugins::PluginService;

/// Page size of library listings (the query schema's maximum).
const PAGE: u32 = 500;

/// The audio file of a source track. Errors are the plugin's error object, or `{code: "not_found", message}` for a file
/// location the library does not hold.
pub async fn resolve(plugins: &PluginService, library: Option<&Library>, plugin_id: &str, track_id: &str) -> Result<PathBuf, Value> {
    if plugin_id != FILE_PLUGIN {
        return plugins.resolve_file(plugin_id, track_id).await.map_err(|e| json!(e));
    }
    let not_found = |why: &str| json!({"code": "not_found", "message": format!("{track_id}: {why}")});
    let library = library.ok_or_else(|| not_found("the library is not open"))?;
    library.tracks_lookup(&LookupTrack::Location { plugin_id: plugin_id.to_owned(), track_id: track_id.to_owned() }).map_err(|_| not_found("not a file location in the library"))?;
    let path = PathBuf::from(track_id);
    if !path.is_absolute() {
        return Err(not_found("not an absolute path"));
    }
    let real = path.canonicalize().map_err(|e| not_found(&e.to_string()))?;
    if !real.is_file() {
        return Err(not_found("not a file"));
    }
    Ok(real)
}

/// The location to read a library track from: its primary location when available, else any available one.
pub fn location(track: &Track) -> Option<&Location> {
    let available = |l: &&Location| l.status == LocationStatus::Ok;
    track.locations.iter().filter(available).find(|l| l.primary).or_else(|| track.locations.iter().find(available))
}

/// Tracks by uid, in the order asked; unknown uids are left out.
pub fn by_uid(library: &Library, uids: &[String]) -> Result<Vec<Track>, String> {
    let mut out = Vec::with_capacity(uids.len());
    for chunk in uids.chunks(PAGE as usize) {
        out.extend(library.tracks_get(&Uids { uids: chunk.to_vec() }).map_err(|e| e.to_string())?.tracks);
    }
    Ok(out)
}

/// Every track of a crate (`Some`) or of the library (`None`), page by page.
pub fn all(library: &Library, crate_uid: Option<&str>) -> Result<Vec<Track>, String> {
    let mut query = Query::new(PAGE);
    query.scope = crate_uid.map(|uid| Scope::Crate { crate_: uid.to_owned() });
    let mut out = Vec::new();
    loop {
        let page = library.tracks_query(&query).map_err(|e| e.to_string())?;
        out.extend(page.tracks);
        match page.next {
            Some(next) => query.cursor = Some(next),
            None => return Ok(out),
        }
    }
}
