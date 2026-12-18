//! The neural beats path (ADR 0006) behind the same result: with a stand-in network, and with the real Beat This! weights
//! and ONNX Runtime when they are on this machine (`--ignored`).
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mint_studio_analysis::beatnet::{Activations, BeatNet};
use mint_studio_analysis::grid::median_interval;
use mint_studio_analysis::types::{AnalysisResult, ModelRef, Source};
use mint_studio_analysis::{Analyzer, Control, Input, Model, ModelSet, Options};
use mint_studio_stems::registry::Registry;

use crate::support::*;

fn analyse(models: ModelSet, sound: mint_studio_stems::audio::Stereo) -> AnalysisResult {
    let dir = tempfile::tempdir().unwrap();
    Analyzer::new(dir.path(), models).analyse(Input::Decoded(decoded(sound, RATE)), &Options::default(), &Control::default()).unwrap()
}

fn nearest(beats: &[f64], at: f64) -> f64 {
    beats.iter().map(|b| (b - at).abs()).fold(f64::INFINITY, f64::min)
}

#[test]
fn the_model_s_beats_and_downbeats_become_a_steady_neural_grid_in_its_metre() {
    for bar in [4usize, 3] {
        let (sound, truth) = drums(128.0, 40.0, 0.3, RATE);
        let downbeats: Vec<f64> = truth.iter().step_by(bar).copied().collect();
        let net = Arc::new(OracleNet::new(truth.clone(), downbeats.clone(), 40.0, Duration::ZERO));
        let opened = Arc::new(AtomicUsize::new(0));
        let result = analyse(oracle_models(net.clone(), opened.clone()), sound);
        let grid = result.grid.as_ref().unwrap();
        assert_eq!((grid.source, grid.beats_per_bar as usize), (Source::Neural, bar));
        assert!(grid.trust >= 0.55, "a steady grid: {}", grid.trust);
        assert!((result.bpm.unwrap() - 128.0).abs() < 0.05, "{:?}", result.bpm);
        // Every true beat is on the grid, and the first downbeat is a true downbeat.
        let worst = truth.iter().map(|t| nearest(&grid.beats, *t)).fold(0.0, f64::max);
        assert!(worst < 0.012, "{worst}");
        let first_down = grid.beats[grid.downbeat_index as usize];
        assert!(nearest(&downbeats, first_down) < 0.012 && (grid.downbeat_index as usize) < bar, "{first_down}");
        assert_eq!(result.models.beats, Some(ModelRef { id: "beat-this-small0".into(), sha256: "07".repeat(32) }));
        assert!(result.models.key.is_none() && result.key.as_ref().is_none_or(|k| k.source == Source::Dsp));
        assert!(result.sections.iter().all(|s| (s.start_beat - grid.downbeat_index) % bar as u32 == 0));
        // 40 s is two chunks of the network, opened once.
        assert_eq!((net.calls.load(Ordering::SeqCst), opened.load(Ordering::SeqCst)), (2, 1));
        assert!(validator("analysis-result").is_valid(&serde_json::to_value(&result).unwrap()));
    }
}

#[test]
fn unsteady_model_beats_are_kept_as_found() {
    // Clicks that speed up from 100 to 130 bpm: no steady grid fits, so the model's beats are the grid.
    let mut sound = silence(30.0, RATE);
    let mut truth = Vec::new();
    let mut at = 0.5;
    while at < 29.5 {
        truth.push(at);
        let bpm = 100.0 + 30.0 * at / 30.0;
        at += 60.0 / bpm;
    }
    for t in &truth {
        kick(&mut sound, RATE, *t, 0.8);
    }
    let net = Arc::new(OracleNet::new(truth.clone(), truth.iter().step_by(4).copied().collect(), 30.0, Duration::ZERO));
    let result = analyse(oracle_models(net, Arc::default()), sound);
    let grid = result.grid.unwrap();
    assert!(grid.trust < 0.55, "{}", grid.trust);
    assert_eq!((grid.source, grid.downbeat_index, grid.beats.len()), (Source::Neural, 0, truth.len()));
    assert!(grid.beats.iter().zip(&truth).all(|(a, b)| (a - b).abs() <= 0.01));
    assert!((result.bpm.unwrap() - 60.0 / median_interval(&grid.beats)).abs() < 1e-9);
}

#[test]
fn a_model_that_hears_no_beat_leaves_the_track_gridless() {
    let (sound, _) = drums(120.0, 20.0, 0.3, RATE);
    let result = analyse(oracle_models(Arc::new(OracleNet::deaf(Duration::ZERO)), Arc::default()), sound);
    assert!(result.grid.is_none() && result.bpm.is_none() && result.sections.is_empty());
    assert!(result.models.beats.is_some(), "the model was used");
    assert!(validator("analysis-result").is_valid(&serde_json::to_value(&result).unwrap()));
}

struct Broken;

impl BeatNet for Broken {
    fn run(&self, _: &[f32], _: usize) -> Result<Activations, String> {
        Err("run: out of cheese".into())
    }
}

#[test]
fn a_model_that_fails_falls_back_to_dsp_and_results_without_it_are_stale() {
    let dir = tempfile::tempdir().unwrap();
    let (sound, _) = drums(124.0, 20.0, 0.3, RATE);
    let track = decoded(sound, RATE);
    let model = || ModelRef { id: "beat-this-small0".into(), sha256: "07".repeat(32) };

    let broken = Analyzer::new(dir.path(), ModelSet { beats: Some(Model::new(model(), || Ok(Arc::new(Broken) as Arc<dyn BeatNet>))) });
    let dsp = broken.analyse(Input::Decoded(track.clone()), &Options::default(), &Control::default()).unwrap();
    assert_eq!((dsp.grid.as_ref().unwrap().source, &dsp.models.beats), (Source::Dsp, &None));
    // The model is installed, so a result without it is stale and the next analysis tries again.
    let cached = broken.cache().result(&track.track_hash, &broken.installed()).unwrap();
    assert!(cached.stale);

    let unopenable = Analyzer::new(dir.path(), ModelSet { beats: Some(Model::new(model(), || Err("provider_load_failed: no runtime".into()))) });
    let again = unopenable.analyse(Input::Decoded(track.clone()), &Options::default(), &Control::default()).unwrap();
    assert_eq!(again.grid.as_ref().unwrap().source, Source::Dsp);

    let net = Arc::new(OracleNet::new(Vec::new(), Vec::new(), 20.0, Duration::ZERO));
    let working = Analyzer::new(dir.path(), oracle_models(net.clone(), Arc::default()));
    let neural = working.analyse(Input::Decoded(track.clone()), &Options::default(), &Control::default()).unwrap();
    assert_eq!((neural.models.beats.is_some(), net.calls.load(Ordering::SeqCst)), (true, 1));
    // Without the model installed, the neural result is current.
    let plain = Analyzer::new(dir.path(), ModelSet::none());
    assert!(!plain.cache().result(&track.track_hash, &plain.installed()).unwrap().stale);
}

/// `MINT_ANALYSIS_BEATS_ONNX`: Beat This! small0 as ONNX (the registry's sha256); `MINT_ORT_LIBRARY`: an ONNX Runtime
/// shared library.
fn real_model() -> (tempfile::TempDir, ModelSet) {
    let onnx = PathBuf::from(std::env::var("MINT_ANALYSIS_BEATS_ONNX").expect("MINT_ANALYSIS_BEATS_ONNX"));
    let library = PathBuf::from(std::env::var("MINT_ORT_LIBRARY").expect("MINT_ORT_LIBRARY"));
    let dir = tempfile::tempdir().unwrap();
    let (models, runtime) = (dir.path().join("models"), dir.path().join("runtime"));
    std::fs::create_dir_all(&models).unwrap();
    std::fs::create_dir_all(runtime.join("cpu")).unwrap();
    std::fs::copy(&onnx, models.join("beat_this-small0.onnx")).unwrap();
    let name = library.file_name().unwrap().to_string_lossy().split(".so").next().unwrap().to_owned() + ".so";
    std::fs::copy(&library, runtime.join("cpu").join(name)).unwrap();
    let registry = Registry::open(&models).unwrap();
    let set = ModelSet::installed(&registry, &runtime, &dir.path().join("bench.json"));
    assert!(set.beats.is_some(), "the model verifies and a runtime is installed");
    (dir, set)
}

#[test]
#[ignore = "needs the Beat This! small0 weights and an ONNX Runtime library (MINT_ANALYSIS_BEATS_ONNX, MINT_ORT_LIBRARY)"]
fn the_real_beat_model_finds_the_tempo_beats_and_bars_of_generated_drums() {
    let (models_dir, models) = real_model();
    let analyzer = Analyzer::new(&models_dir.path().join("cache"), models);
    for bpm in [90.0, 128.0, 174.0] {
        let (sound, truth) = drums(bpm, 60.0, 0.3, RATE);
        let started = Instant::now();
        let result = analyzer.analyse(Input::Decoded(decoded(sound, RATE)), &Options::default(), &Control::default()).unwrap();
        let grid = result.grid.as_ref().unwrap();
        let worst = truth.iter().skip(4).take(truth.len() - 8).map(|t| nearest(&grid.beats, *t)).fold(0.0, f64::max);
        eprintln!("{bpm} bpm: found {:?} bpm, {} per bar, trust {:.2}, worst beat {:.1} ms, downbeat {:.3} s, {:.2} s", result.bpm, grid.beats_per_bar, grid.trust, worst * 1000.0, grid.beats[grid.downbeat_index as usize], started.elapsed().as_secs_f64());
        assert_eq!((grid.source, result.models.beats.as_ref().map(|m| m.id.as_str())), (Source::Neural, Some("beat-this-small0")));
        assert!((result.bpm.unwrap() / bpm - 1.0).abs() < 0.01, "{bpm}: {:?}", result.bpm);
        assert!(worst < 0.02, "{bpm}: {worst}");
    }
    let (sound, _) = drums(124.0, 240.0, 0.3, RATE);
    let started = Instant::now();
    analyzer.analyse(Input::Decoded(decoded(sound, RATE)), &Options::default(), &Control::default()).unwrap();
    eprintln!("a four-minute track with the beats model: {:.2} s", started.elapsed().as_secs_f64());
}
