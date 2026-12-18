//! What automix reads of a library track (`docs/automix.md`, Request and Suggestions): its source reference, the
//! effective analysis (the library's grid and key overrides applied) and whether its stems are split.
use std::path::Path;

use mint_studio_analysis::types::Section as AnalysisSection;
use mint_studio_analysis::AnalysisResult;
use mint_studio_automix::{Key, Mode, Section, SectionKind, StemState, Stems, Track, TrackRef};
use mint_studio_library::{Library, Track as LibraryTrack};

use crate::analysis_service::AnalysisService;

/// A section in track beats, from the analysis' downbeat index and length.
fn section(s: &AnalysisSection) -> Option<Section> {
    let kind: SectionKind = serde_json::from_value(serde_json::to_value(s.kind).ok()?).ok()?;
    let start = f64::from(s.start_beat);
    Some(Section { start_beat: start, end_beat: start + f64::from(s.beats), kind, energy: Some(s.energy), has_voice: s.has_voice })
}

/// The automix track of a library track with an analysis that has a beat grid; `None` for a track automix cannot place
/// (no available location, no analysis, gridless).
pub fn track_of(track: &LibraryTrack, result: &AnalysisResult, cache_dir: &Path) -> Option<Track> {
    let location = crate::tracks::location(track)?;
    let grid = result.grid.as_ref()?;
    let stems = match mint_studio_analysis::stems::newest(cache_dir, &result.track_hash) {
        Some(entry) => Stems { state: StemState::Ready, model_id: Some(entry.model_id) },
        None => Stems { state: StemState::Absent, model_id: None },
    };
    Some(Track {
        track: TrackRef { plugin_id: location.plugin_id.clone(), track_id: location.track_id.clone() },
        title: Some(track.meta.title.clone()).filter(|t| !t.is_empty()),
        artist: Some(track.meta.artist.clone()).filter(|a| !a.is_empty()),
        track_hash: result.track_hash.clone(),
        duration_seconds: result.duration_seconds,
        bpm: result.bpm?,
        beats: grid.beats.clone(),
        downbeat_index: grid.downbeat_index,
        beats_per_bar: grid.beats_per_bar,
        key: result.key.as_ref().map(|k| Key { tonic: k.tonic, mode: if k.mode == mint_studio_analysis::types::Mode::Major { Mode::Major } else { Mode::Minor } }),
        energy: result.energy,
        stems,
        sections: result.sections.iter().filter_map(section).collect(),
    })
}

/// Automix tracks of library tracks, in order; those automix cannot place are left out.
pub fn tracks_of(tracks: &[LibraryTrack], analysis: &AnalysisService, library: &Library, cache_dir: &Path) -> Vec<(LibraryTrack, Track)> {
    tracks
        .iter()
        .filter_map(|track| {
            let hash = track.content_hash.as_deref()?;
            let result = analysis.result(hash, true, Some(library)).ok().flatten()?;
            Some((track.clone(), track_of(track, &result, cache_dir)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result(hash: &str, grid: bool) -> AnalysisResult {
        serde_json::from_value(json!({
            "schema_version": 1, "analysis_version": 1, "track_hash": hash, "decode_sample_rate": 44100, "duration_seconds": 64.0,
            "analysed_at": "2026-01-01T00:00:00Z", "bpm": if grid { json!(120.0) } else { json!(null) },
            "grid": if grid { json!({"beats": (0..128).map(|i| i as f64 * 0.5).collect::<Vec<_>>(), "downbeat_index": 0, "beats_per_bar": 4, "trust": 0.9, "source": "dsp"}) } else { json!(null) },
            "key": {"tonic": 9, "mode": "minor", "confidence": 0.8, "source": "dsp"}, "energy": 0.6,
            "sections": [{"start_beat": 0, "beats": 32, "kind": "intro", "energy": 0.4}, {"start_beat": 32, "beats": 64, "kind": "drop", "energy": 0.9, "has_voice": true}],
            "loudness": {"integrated_lufs": -9.0, "true_peak_db": -1.0, "target_lufs": -11.0, "gain_db": -2.0}, "models": {"beats": null, "key": null}
        }))
        .unwrap()
    }

    fn library_track() -> LibraryTrack {
        serde_json::from_value(json!({
            "uid": "01JAAAAAAAAAAAAAAAAAAAAAAA", "identity": "content", "content_hash": "a".repeat(64),
            "locations": [{"plugin_id": "org.example.files", "track_id": "t1", "primary": true, "status": "ok", "seen_at": "2026-01-01T00:00:00Z"}],
            "meta": {"title": "Generated Tone", "artist": "Test Fixture", "bpm": null, "key": null}, "overrides": [], "analysis": null,
            "user": {"rating": 0, "colour": null, "comment": "", "tags": []}, "stats": {"play_count": 0, "last_played_at": null},
            "flags": {"has_stems": false, "has_cues": false, "has_edits": false, "grid_locked": false, "missing": false}, "added_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn a_gridded_analysis_becomes_an_automix_track() {
        let cache = crate::testutil::scratch_dir("facts-cache");
        let hash = "a".repeat(64);
        let track = track_of(&library_track(), &result(&hash, true), &cache).unwrap();
        assert_eq!(track.track, TrackRef { plugin_id: "org.example.files".into(), track_id: "t1".into() });
        assert_eq!(track.bpm, 120.0);
        assert_eq!(track.beats.len(), 128);
        assert_eq!(track.key, Some(Key { tonic: 9, mode: Mode::Minor }));
        assert_eq!(track.stems.state, StemState::Absent);
        assert_eq!(track.sections[1].start_beat, 32.0);
        assert_eq!(track.sections[1].end_beat, 96.0);
        assert_eq!(track.sections[1].has_voice, Some(true));
        assert!(track_of(&library_track(), &result(&hash, false), &cache).is_none(), "a gridless track cannot be placed");
    }
}
