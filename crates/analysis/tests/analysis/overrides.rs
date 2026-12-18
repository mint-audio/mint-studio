//! The user's grid and key over an analysis, and the engine's beat grid of a result.
use std::fs;

use jsonschema::Validator;
use mint_studio_analysis::types::{AnalysisResult, Grid, Key, Loudness, Mode, Models, Section, SectionKind, Source};
use mint_studio_analysis::{beat_grid, effective, ErrorCode, GridOverride, KeyOverride, Override};
use serde_json::{json, Value};

use crate::support::*;

const HASH: &str = "abababababababababababababababababababababababababababababababab";

/// An analysed 60 s track at 120 bpm from 0.25 s, in 4/4 from beat 1, with three sections.
fn analysed() -> AnalysisResult {
    let beats: Vec<f64> = (0..119).map(|k| 0.25 + f64::from(k) * 0.5).collect();
    let section = |start_beat, beats, kind| Section { start_beat, beats, kind, energy: 0.5, has_voice: None };
    AnalysisResult {
        schema_version: 1,
        analysis_version: 1,
        track_hash: HASH.into(),
        decode_sample_rate: 44_100,
        duration_seconds: 60.0,
        analysed_at: "2026-12-17T10:00:00Z".into(),
        bpm: Some(120.0),
        grid: Some(Grid { beats, downbeat_index: 1, beats_per_bar: 4, trust: 0.8, source: Source::Dsp }),
        key: Some(Key { tonic: 9, mode: Mode::Minor, confidence: 0.6, source: Source::Dsp }),
        energy: 0.7,
        sections: vec![section(1, 32, SectionKind::Intro), section(33, 64, SectionKind::Drop), section(97, 22, SectionKind::Outro)],
        loudness: Loudness { integrated_lufs: Some(-9.0), true_peak_db: -0.5, target_lufs: -10.0, gain_db: Some(-1.0) },
        models: Models::default(),
        voice_model_id: None,
    }
}

fn over(grid: Option<GridOverride>, key: Option<Option<KeyOverride>>) -> Override {
    Override { schema_version: 1, track_hash: HASH.into(), grid, key }
}

fn grid_def() -> Validator {
    let def = schema("engine-command")["$defs"]["beatGrid"].clone();
    jsonschema::validator_for(&def).unwrap()
}

#[test]
fn a_steady_override_spans_the_track_and_resnaps_the_sections_by_time() {
    let result = analysed();
    // 125 bpm through a downbeat at 10.1 s, in 3/4.
    let steady = GridOverride::Steady { bpm: 125.0, anchor_seconds: 10.1, beats_per_bar: 3 };
    let user = effective(&result, &over(Some(steady), None)).unwrap();
    let grid = user.grid.as_ref().unwrap();
    let period = 60.0 / 125.0;
    assert_eq!((grid.source, grid.trust, grid.beats_per_bar, user.bpm), (Source::User, 1.0, 3, Some(125.0)));
    assert!(grid.beats[0] >= 0.0 && grid.beats[0] < period && *grid.beats.last().unwrap() < 60.0 && grid.beats.last().unwrap() + period >= 60.0);
    // The anchor is a downbeat, and the downbeat index is the first beat a whole number of bars from it.
    let anchor = grid.beats.iter().position(|b| (b - 10.1).abs() < 1e-9).unwrap() as u32;
    assert_eq!(grid.downbeat_index, anchor % 3);
    // Sections start on user downbeats nearest their analysed times (beats 33 and 97: 16.75 s, 48.75 s), contiguous to
    // the last beat.
    let count = grid.beats.len() as u32;
    let nearest_downbeat = |at: f64| (grid.downbeat_index..count).step_by(3).filter(|i| i + 3 <= count).min_by(|a, b| (grid.beats[*a as usize] - at).abs().total_cmp(&(grid.beats[*b as usize] - at).abs())).unwrap();
    let starts: Vec<u32> = user.sections.iter().map(|s| s.start_beat).collect();
    assert_eq!(starts, vec![grid.downbeat_index, nearest_downbeat(16.75), nearest_downbeat(48.75)]);
    assert_eq!(user.sections.iter().map(|s| s.beats).sum::<u32>(), count - grid.downbeat_index);
    assert_eq!(user.sections.iter().map(|s| s.kind).collect::<Vec<_>>(), vec![SectionKind::Intro, SectionKind::Drop, SectionKind::Outro]);
    // Energy, loudness and key are untouched.
    assert_eq!((user.energy, &user.loudness, &user.key), (result.energy, &result.loudness, &result.key));
    assert!(validator("analysis-result").is_valid(&serde_json::to_value(&user).unwrap()));
    let engine = serde_json::to_value(beat_grid(&user).unwrap()).unwrap();
    assert!(grid_def().is_valid(&engine), "{engine}");
    assert_eq!(engine["beats_per_bar"], 3);
}

#[test]
fn a_beats_override_is_used_as_given_and_sections_that_collapse_merge() {
    let result = analysed();
    // Four bars of 2/4 at 100 bpm: every analysed section start after the first lands on the last whole bar.
    let beats: Vec<f64> = (0..8).map(|k| 1.0 + f64::from(k) * 0.6).collect();
    let user = effective(&result, &over(Some(GridOverride::Beats { beats: beats.clone(), downbeat_index: 0, beats_per_bar: 2 }), None)).unwrap();
    assert_eq!(user.grid.as_ref().unwrap().beats, beats);
    assert!((user.bpm.unwrap() - 100.0).abs() < 1e-9);
    let snapped: Vec<(u32, u32, SectionKind)> = user.sections.iter().map(|s| (s.start_beat, s.beats, s.kind)).collect();
    assert_eq!(snapped, vec![(0, 6, SectionKind::Intro), (6, 2, SectionKind::Drop)]);

    for bad in [
        GridOverride::Beats { beats: vec![1.0, 1.0, 2.0], downbeat_index: 0, beats_per_bar: 4 },
        GridOverride::Beats { beats: vec![2.0, 1.0], downbeat_index: 0, beats_per_bar: 4 },
        GridOverride::Beats { beats: vec![1.0, 2.0], downbeat_index: 2, beats_per_bar: 4 },
        GridOverride::Beats { beats: vec![1.0, 2.0], downbeat_index: 0, beats_per_bar: 13 },
        GridOverride::Steady { bpm: 500.0, anchor_seconds: 0.0, beats_per_bar: 4 },
    ] {
        let error = effective(&result, &over(Some(bad.clone()), None)).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{bad:?}");
    }
}

#[test]
fn none_clears_the_grid_and_a_key_override_is_sure() {
    let result = analysed();
    let user = effective(&result, &over(Some(GridOverride::None {}), Some(Some(KeyOverride { tonic: 4, mode: Mode::Major })))).unwrap();
    assert!(user.grid.is_none() && user.bpm.is_none() && user.sections.is_empty());
    assert!(beat_grid(&user).is_none());
    assert_eq!(user.key, Some(Key { tonic: 4, mode: Mode::Major, confidence: 1.0, source: Source::User }));
    assert!(validator("analysis-result").is_valid(&serde_json::to_value(&user).unwrap()));

    let keyless = effective(&result, &over(None, Some(None))).unwrap();
    assert_eq!((keyless.key, &keyless.grid), (None, &result.grid));
    // Absent members leave analysis alone.
    assert_eq!(effective(&result, &over(None, None)).unwrap(), result);
    // Another track's override is refused.
    let other = Override { track_hash: "cd".repeat(32), ..over(None, None) };
    assert_eq!(effective(&result, &other).unwrap_err().code, ErrorCode::InvalidInput);
}

#[test]
fn the_override_fixtures_parse_and_round_trip_and_the_invalid_ones_are_refused() {
    let validator = validator("analysis-override");
    for entry in fs::read_dir(schemas().join("fixtures/analysis-override/valid")).unwrap() {
        let path = entry.unwrap().path();
        let text: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let parsed: Override = serde_json::from_value(text.clone()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let written = serde_json::to_value(&parsed).unwrap();
        assert!(validator.is_valid(&text) && validator.is_valid(&written), "{}", path.display());
        assert_eq!(serde_json::from_value::<Override>(written).unwrap(), parsed, "{}", path.display());
    }
    let none: Override = serde_json::from_value(json!({ "schema_version": 1, "track_hash": HASH, "key": null })).unwrap();
    assert_eq!(none.key, Some(None));
    for entry in fs::read_dir(schemas().join("fixtures/analysis-override/invalid")).unwrap() {
        let path = entry.unwrap().path();
        let text: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let refused = match serde_json::from_value::<Override>(text) {
            Err(_) => true,
            Ok(parsed) => effective(&analysed(), &parsed).is_err(),
        };
        assert!(refused, "{}", path.display());
    }
}

#[test]
fn a_result_s_grid_is_the_engine_s_beat_grid() {
    let result = analysed();
    let grid = beat_grid(&result).unwrap();
    assert_eq!((grid.bpm, grid.downbeat_index, grid.beats_per_bar, grid.beats.len()), (120.0, 1, Some(4), 119));
    assert!(grid_def().is_valid(&serde_json::to_value(&grid).unwrap()));
}
