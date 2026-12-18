//! The cache, the waveform files, the result contract and the analyser's use of them.
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use mint_studio_analysis::cache::{write_atomic, RESULT, WAVEFORM_MIX};
use mint_studio_analysis::types::AnalysisResult;
use mint_studio_analysis::waveform::{self, Kind};
use mint_studio_analysis::{Analyzer, Cache, ModelSet, CancelToken, Control, ErrorCode, Input, Installed, Options, Stage, StemsRef, ANALYSIS_VERSION};
use mint_studio_stems::audio::{decode_track, Stereo};
use mint_studio_stems::types::{AudioFormat, CacheMeta, Layout, Provider};
use serde_json::Value;

use crate::support::*;

fn run(analyzer: &Analyzer, sound: Stereo, rate: u32, opts: &Options) -> AnalysisResult {
    analyzer.analyse(Input::Decoded(decoded(sound, rate)), opts, &Control::default()).unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// A finished stems entry of four stereo WAV files (or one eight-channel file) at `rate`.
fn stems_entry(cache: &Path, track_hash: &str, model_id: &str, stems: &[Stereo; 4], rate: u32, layout: Layout) {
    let dir = cache.join("stems").join(track_hash).join(model_id);
    fs::create_dir_all(&dir).unwrap();
    let names: Vec<String> = match layout {
        Layout::StereoPerStem => {
            for (stem, name) in stems.iter().zip(["voice", "drums", "bass", "rest"]) {
                write_wav(&dir.join(format!("{name}.wav")), stem, rate);
            }
            ["voice", "drums", "bass", "rest"].iter().map(|n| format!("{n}.wav")).collect()
        }
        Layout::EightChannel => {
            let spec = hound::WavSpec { channels: 8, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
            let mut writer = hound::WavWriter::create(dir.join("stems.wav"), spec).unwrap();
            for i in 0..stems[0][0].len() {
                for stem in stems {
                    writer.write_sample(stem[0][i]).unwrap();
                    writer.write_sample(stem[1][i]).unwrap();
                }
            }
            writer.finalize().unwrap();
            vec!["stems.wav".into()]
        }
    };
    let meta = CacheMeta {
        schema_version: 1,
        track_hash: track_hash.into(),
        model_id: model_id.into(),
        model_version: None,
        model_sha256: "0".repeat(64),
        layout,
        format: AudioFormat::Wav,
        files: names,
        decode_sample_rate: rate,
        sample_rate: rate,
        duration_seconds: stems[0][0].len() as f64 / f64::from(rate),
        provider: Provider::Cpu,
        device: "Test CPU".into(),
        ort_version: "1.22.0".into(),
        hop_percent: 75,
        split_seconds: 1.0,
        rtf: 1.0,
        created_at: "2026-01-01T00:00:00Z".into(),
    };
    fs::write(dir.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
    fs::write(dir.join("done"), b"").unwrap();
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn the_mix_waveform_follows_the_v2_layout_byte_for_byte() {
    // 8 kHz, 2000.125 detail bins' worth of frames: each bin is a 4 kHz square wave of a level that is an exact byte.
    let (rate, frames) = (8_000u32, 160_001usize);
    let level = |bin: usize| ((bin * 37) % 256) as f32 / 255.0;
    let one: Vec<f32> = (0..frames).map(|f| if f % 2 == 0 { level(f / 80) } else { -level(f / 80) }).collect();
    let bytes = waveform::mix(&[one.clone(), one], rate);
    let (detail, overview) = (2001usize, 1024usize);
    assert_eq!(&bytes[0..4], b"MSWF");
    assert_eq!(&bytes[4..8], &[2, 0, 0, 5]);
    assert_eq!(u32_at(&bytes, 8) as usize, detail);
    assert_eq!(f32::from_le_bytes(bytes[12..16].try_into().unwrap()), 100.0);
    assert_eq!(u32_at(&bytes, 16) as usize, overview);
    assert_eq!(u32_at(&bytes, 20), rate);
    assert_eq!(u64::from_le_bytes(bytes[24..32].try_into().unwrap()), frames as u64);
    assert_eq!(bytes.len(), 32 + 5 * (detail + overview));
    let lane = |n: usize| &bytes[32 + n * detail..32 + (n + 1) * detail];
    for bin in 0..detail {
        let want = ((bin * 37) % 256) as u8;
        assert_eq!((lane(0)[bin], lane(1)[bin]), (want, want), "bin {bin}");
    }
    let over = |n: usize| &bytes[32 + 5 * detail + n * overview..32 + 5 * detail + (n + 1) * overview];
    for i in 0..overview {
        let range = i * detail / overview..(i + 1) * detail / overview;
        let peak = range.clone().map(level).fold(0.0f32, f32::max);
        let rms = (range.clone().map(|b| f64::from(level(b)).powi(2)).sum::<f64>() / range.len() as f64).sqrt();
        assert_eq!(over(0)[i], (peak * 255.0).round() as u8, "overview peak {i}");
        assert_eq!(over(1)[i], (rms * 255.0).round() as u8, "overview rms {i}");
    }
    assert!(waveform::parse(&bytes, Kind::Mix).is_some());
    assert!(waveform::parse(&bytes, Kind::Stems).is_none());
    assert!(waveform::parse(&bytes[..bytes.len() - 1], Kind::Mix).is_none());
}

#[test]
fn the_three_bands_split_at_200_and_2000_hz() {
    let rate = 44_100;
    for (hz, loud) in [(60.0, 2), (700.0, 3), (8000.0, 4)] {
        let bytes = waveform::mix(&sine(hz, -6.02, 2.0, rate), rate);
        let detail = u32_at(&bytes, 8) as usize;
        // A steady bin in the middle: lanes 2, 3, 4 are low, mid and high.
        let at = |lane: usize| bytes[32 + lane * detail + 100];
        assert!((i32::from(at(loud)) - 128).abs() <= 6, "{hz} Hz: lane {loud} is {}", at(loud));
        for other in (2..5).filter(|&l| l != loud) {
            assert!(at(other) < 40, "{hz} Hz leaks {} into lane {other}", at(other));
        }
    }
}

#[test]
fn the_stems_waveform_is_built_from_a_finished_entry_and_rebuilt_when_it_changes() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(dir.path());
    let hash = "ab".repeat(32);
    assert_eq!(cache.waveform_stems(&hash, "htdemucs").unwrap_err().code, ErrorCode::StemsNotReady);
    assert_eq!(cache.waveform_stems("../x", "htdemucs").unwrap_err().code, ErrorCode::InvalidInput);
    assert_eq!(cache.waveform_stems(&hash, "../up").unwrap_err().code, ErrorCode::InvalidInput);
    let rate = 44_100;
    // Whole periods per 441-frame bin, so a bin's rms is exactly amplitude / sqrt 2, and 2205 Hz is sampled on its peaks.
    let stems = [sine(300.0, -6.02, 1.5, rate), sine(100.0, -12.04, 1.5, rate), silence(1.5, rate), sine(2205.0, 20.0 * 0.2f64.log10(), 1.5, rate)];
    stems_entry(dir.path(), &hash, "htdemucs", &stems, rate, Layout::StereoPerStem);
    let bytes = cache.waveform_stems(&hash, "htdemucs").unwrap();
    let header = waveform::parse(&bytes, Kind::Stems).unwrap();
    assert_eq!((header.detail_bins, header.overview_bins, header.sample_rate, header.frames), (150, 150, rate, 66_150));
    let lane = |n: usize| &bytes[32 + n * 150..32 + (n + 1) * 150];
    // Peak and rms of a sine: amplitude and amplitude / sqrt 2.
    assert_eq!((lane(0)[70], lane(1)[70]), (128, 90));
    assert_eq!((lane(2)[70], lane(3)[70]), (64, 45));
    assert_eq!((lane(4)[70], lane(5)[70]), (0, 0));
    assert_eq!((lane(6)[70], lane(7)[70]), (51, 36));
    assert!(dir.path().join("analysis").join(&hash).join("waveform-stems.htdemucs.v2.bin").exists());

    // The same stems as one eight-channel file give the same bytes.
    stems_entry(dir.path(), &hash, "eight", &stems, rate, Layout::EightChannel);
    assert_eq!(cache.waveform_stems(&hash, "eight").unwrap(), bytes);

    // A newer `done` (the entry was split again) rebuilds the file from the new stems.
    let louder = [sine(300.0, 0.0, 1.5, rate), stems[1].clone(), stems[2].clone(), stems[3].clone()];
    stems_entry(dir.path(), &hash, "htdemucs", &louder, rate, Layout::StereoPerStem);
    let done = fs::File::options().write(true).open(dir.path().join("stems").join(&hash).join("htdemucs").join("done")).unwrap();
    done.set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
    let rebuilt = cache.waveform_stems(&hash, "htdemucs").unwrap();
    assert_eq!(rebuilt[32 + 70], 255);
}

#[test]
fn has_voice_comes_from_the_voice_stem_and_stems_make_an_old_result_stale() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let track = decoded(blocks(RATE), RATE);
    let hash = track.track_hash.clone();
    let without = analyzer.analyse(Input::Decoded(track.clone()), &Options::default(), &Control::default()).unwrap();
    assert!(without.voice_model_id.is_none() && without.sections.iter().all(|s| s.has_voice.is_none()));
    assert!(!analyzer.cache().result(&hash, &Installed::default()).unwrap().stale);

    // A voice sings only in the loud middle block.
    let period = 60.0 / BLOCKS_BPM;
    let frames = track.pcm.frames();
    let mut voice = silence(frames as f64 / f64::from(RATE), RATE);
    note(&mut voice, RATE, 440.0, BLOCKS_FIRST + 64.0 * period, BLOCKS_FIRST + 128.0 * period, 0.5);
    let quiet = silence(frames as f64 / f64::from(RATE), RATE);
    stems_entry(dir.path(), &hash, "htdemucs", &[voice, quiet.clone(), quiet.clone(), quiet], RATE, Layout::StereoPerStem);
    assert!(analyzer.cache().result(&hash, &Installed::default()).unwrap().stale);

    let with = analyzer.analyse(Input::Decoded(track), &Options::default(), &Control::default()).unwrap();
    assert_eq!(with.voice_model_id.as_deref(), Some("htdemucs"));
    let sung: Vec<Option<bool>> = with.sections.iter().map(|s| s.has_voice).collect();
    assert_eq!(sung, vec![Some(false), Some(true), Some(false)], "{:?}", with.sections);
    assert!(!analyzer.cache().result(&hash, &Installed::default()).unwrap().stale);
    assert!(validator("analysis-result").is_valid(&serde_json::to_value(&with).unwrap()));

    // A named entry that is not split gives no voice.
    let named = Options { voice: Some(StemsRef { model_id: "roformer".into() }), force: true, ..Options::default() };
    let unnamed = analyzer.analyse(Input::Decoded(decoded(blocks(RATE), RATE)), &named, &Control::default()).unwrap();
    assert!(unnamed.voice_model_id.is_none());
}

#[test]
fn an_unreadable_voice_stem_leaves_out_the_voice_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let track = decoded(blocks(RATE), RATE);
    let hash = track.track_hash.clone();
    let quiet = silence(track.pcm.frames() as f64 / f64::from(RATE), RATE);
    stems_entry(dir.path(), &hash, "htdemucs", &[quiet.clone(), quiet.clone(), quiet.clone(), quiet], RATE, Layout::StereoPerStem);
    // The voice file is cut off inside its header.
    let voice = dir.path().join("stems").join(&hash).join("htdemucs").join("voice.wav");
    let bytes = fs::read(&voice).unwrap();
    fs::write(&voice, &bytes[..20]).unwrap();
    let result = analyzer.analyse(Input::Decoded(track), &Options::default(), &Control::default()).unwrap();
    assert!(result.voice_model_id.is_none());
    assert!(result.grid.is_some() && result.bpm.is_some() && result.loudness.integrated_lufs.is_some());
    assert_eq!(result.sections.len(), 3, "{:?}", result.sections);
    assert!(result.sections.iter().all(|s| s.has_voice.is_none()));
}

#[test]
fn results_are_schema_valid_and_the_fixtures_parse() {
    let validator = validator("analysis-result");
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let (drummed, _) = drums(128.0, 20.0, 0.3, RATE);
    for result in [run(&analyzer, drummed, RATE, &Options::default()), run(&analyzer, silence(3.0, 22_050), 22_050, &Options::default())] {
        let written = serde_json::to_value(&result).unwrap();
        assert!(validator.is_valid(&written), "{written}");
        let on_disk: Value = serde_json::from_slice(&fs::read(dir.path().join("analysis").join(&result.track_hash).join(RESULT)).unwrap()).unwrap();
        assert_eq!(on_disk, written);
        assert_eq!((result.schema_version, result.analysis_version), (1, ANALYSIS_VERSION));
    }
    for entry in fs::read_dir(schemas().join("fixtures/analysis-result/valid")).unwrap() {
        let path = entry.unwrap().path();
        let parsed: AnalysisResult = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(validator.is_valid(&serde_json::to_value(&parsed).unwrap()), "{}", path.display());
    }
}

#[test]
fn a_cached_result_is_returned_without_work_until_forced_and_follows_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let track = decoded(sine(440.0, -20.0, 3.0, RATE), RATE);
    let hash = track.track_hash.clone();
    let first = analyzer.analyse(Input::Decoded(track.clone()), &Options::default(), &Control::default()).unwrap();
    // Mark the cached file: a returned marker proves nothing was recomputed.
    let path = dir.path().join("analysis").join(&hash).join(RESULT);
    let mut marked = first.clone();
    marked.energy = 0.123;
    fs::write(&path, serde_json::to_vec(&marked).unwrap()).unwrap();
    let stages = Arc::new(Mutex::new(Vec::new()));
    let seen = stages.clone();
    let ctl = Control { progress: Box::new(move |stage, _| seen.lock().unwrap().push(stage)), ..Control::default() };
    assert_eq!(analyzer.analyse(Input::Decoded(track.clone()), &Options::default(), &ctl).unwrap().energy, 0.123);
    assert_eq!(*stages.lock().unwrap(), Vec::<Stage>::new());

    // A known hash is answered from the cache before the file is even opened.
    let gone = Input::Path { path: dir.path().join("missing.wav"), track_hash: Some(hash.clone()) };
    assert_eq!(analyzer.analyse(gone, &Options::default(), &Control::default()).unwrap().energy, 0.123);

    // A new target recomputes the gain only, and the file keeps its own target.
    let quieter = analyzer.analyse(Input::Decoded(track.clone()), &Options { target_lufs: -23.0, ..Options::default() }, &Control::default()).unwrap();
    assert_eq!(quieter.energy, 0.123);
    assert_eq!(quieter.loudness.target_lufs, -23.0);
    let integrated = first.loudness.integrated_lufs.unwrap();
    assert!((quieter.loudness.gain_db.unwrap() - (-23.0 - integrated)).abs() < 1e-9);
    let stored: AnalysisResult = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored.loudness.target_lufs, -10.0);

    let forced = analyzer.analyse(Input::Decoded(track), &Options { force: true, ..Options::default() }, &Control::default()).unwrap();
    assert_eq!(forced.energy, first.energy);
}

#[test]
fn freshness_follows_the_versions_and_the_installed_models() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let result = run(&analyzer, sine(440.0, -20.0, 2.0, RATE), RATE, &Options::default());
    let cache = analyzer.cache();
    let hash = &result.track_hash;
    let path = dir.path().join("analysis").join(hash).join(RESULT);
    let rewrite = |change: &dyn Fn(&mut Value)| {
        let mut value = serde_json::to_value(&result).unwrap();
        change(&mut value);
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    };
    let beats = mint_studio_analysis::types::ModelRef { id: "beat-this-small0".into(), sha256: "1".repeat(64) };
    assert!(cache.result(hash, &Installed { beats: Some(beats.clone()), key: None }).unwrap().stale);
    rewrite(&|v| v["models"]["beats"] = serde_json::json!({ "id": "beat-this-small0", "sha256": "1".repeat(64) }));
    assert!(!cache.result(hash, &Installed { beats: Some(beats.clone()), key: None }).unwrap().stale);
    assert!(cache.result(hash, &Installed { beats: Some(beats.clone()), key: Some(beats) }).unwrap().stale);

    rewrite(&|v| v["analysis_version"] = 0.into());
    assert!(cache.result(hash, &Installed::default()).unwrap().stale);
    // An older generation is served but re-analysed when asked.
    let again = run(&analyzer, sine(440.0, -20.0, 2.0, RATE), RATE, &Options::default());
    assert_eq!(again.analysis_version, ANALYSIS_VERSION);

    let breaks: [(&str, Value); 3] = [("schema_version", 2.into()), ("track_hash", "cd".repeat(32).into()), ("grid", "x".into())];
    for (field, value) in breaks {
        rewrite(&|v| v[field] = value.clone());
        assert!(cache.result(hash, &Installed::default()).is_none());
    }
    fs::write(&path, b"{ not json").unwrap();
    assert!(cache.result(hash, &Installed::default()).is_none());
}

#[test]
fn files_are_written_atomically_and_sweep_removes_only_unlocked_leftovers() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let result = run(&analyzer, sine(440.0, -20.0, 2.0, RATE), RATE, &Options::default());
    let entry = dir.path().join("analysis").join(&result.track_hash);
    assert_eq!(files(&entry), vec![".lock", RESULT, WAVEFORM_MIX]);
    assert!(analyzer.cache().waveform_mix(&result.track_hash).is_some());

    write_atomic(&entry, "note.bin", b"one").unwrap();
    write_atomic(&entry, "note.bin", b"two").unwrap();
    assert_eq!(fs::read(entry.join("note.bin")).unwrap(), b"two");

    fs::write(entry.join("result.json.0123456789abcdef.tmp"), b"half").unwrap();
    let held = analyzer.cache().lock(&result.track_hash, &CancelToken::default()).unwrap();
    assert_eq!(analyzer.cache().sweep(), 0);
    drop(held);
    assert_eq!(analyzer.cache().sweep(), 1);
    assert!(!files(&entry).iter().any(|f| f.ends_with(".tmp")));

    // A truncated waveform is not served.
    let bytes = fs::read(entry.join(WAVEFORM_MIX)).unwrap();
    fs::write(entry.join(WAVEFORM_MIX), &bytes[..bytes.len() - 3]).unwrap();
    assert!(analyzer.cache().waveform_mix(&result.track_hash).is_none());

    // Purging the analysis leaves the stems entry alone.
    stems_entry(dir.path(), &result.track_hash, "htdemucs", &[silence(1.0, RATE), silence(1.0, RATE), silence(1.0, RATE), silence(1.0, RATE)], RATE, Layout::StereoPerStem);
    analyzer.cache().purge(&result.track_hash).unwrap();
    assert!(!entry.exists());
    assert!(dir.path().join("stems").join(&result.track_hash).join("htdemucs").join("done").exists());
    assert_eq!(analyzer.cache().purge("nope").unwrap_err().code, ErrorCode::InvalidInput);
}

#[test]
fn a_held_lock_is_waited_for_and_cancel_stops_the_wait_and_the_stages() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Arc::new(Analyzer::new(dir.path(), ModelSet::none()));
    let track = decoded(sine(440.0, -20.0, 2.0, RATE), RATE);
    let held = analyzer.cache().lock(&track.track_hash, &CancelToken::default()).unwrap();
    let ctl = Control::default();
    let cancel = ctl.cancel.clone();
    let waiting = {
        let (analyzer, track) = (analyzer.clone(), track.clone());
        std::thread::spawn(move || analyzer.analyse(Input::Decoded(track), &Options::default(), &ctl))
    };
    std::thread::sleep(Duration::from_millis(200));
    assert!(!waiting.is_finished(), "the job must wait for the lock");
    cancel.cancel();
    assert_eq!(waiting.join().unwrap().unwrap_err().code, ErrorCode::Cancelled);

    // Released, the next job runs; cancelled right after the waveform, it leaves the waveform and no result.
    drop(held);
    let ready = Arc::new(Mutex::new(Vec::new()));
    let (seen, cancel) = (ready.clone(), CancelToken::default());
    let stop = cancel.clone();
    let root = dir.path().to_path_buf();
    let ctl = Control {
        progress: Box::new(move |stage, _| {
            if stage == Stage::Waveform {
                stop.cancel();
            }
        }),
        waveform_ready: Box::new(move |hash| seen.lock().unwrap().push(Cache::new(&root).waveform_mix(hash).is_some())),
        cancel,
    };
    assert_eq!(analyzer.analyse(Input::Decoded(track.clone()), &Options::default(), &ctl).unwrap_err().code, ErrorCode::Cancelled);
    assert_eq!(*ready.lock().unwrap(), vec![true]);
    let entry = dir.path().join("analysis").join(&track.track_hash);
    assert_eq!(files(&entry), vec![".lock", WAVEFORM_MIX]);
}

#[test]
fn progress_is_monotonic_and_ends_at_one() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let ctl = Control { progress: Box::new(move |stage, fraction| log.lock().unwrap().push((stage, fraction))), ..Control::default() };
    let (sound, _) = drums(124.0, 12.0, 0.3, RATE);
    analyzer.analyse(Input::Decoded(decoded(sound, RATE)), &Options::default(), &ctl).unwrap();
    let seen = seen.lock().unwrap();
    let stages: Vec<Stage> = seen.iter().map(|s| s.0).collect();
    assert_eq!(stages, vec![Stage::Decode, Stage::Waveform, Stage::Loudness, Stage::Grid, Stage::Key, Stage::Sections, Stage::Write]);
    assert!(seen.windows(2).all(|w| w[1].1 > w[0].1));
    assert_eq!(seen.last().unwrap().1, 1.0);
}

#[test]
fn files_are_decoded_through_the_stems_crate_and_bad_input_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let wav = dir.path().join("tone.wav");
    write_wav(&wav, &sine(440.0, -12.0, 2.0, 48_000), 48_000);
    let expected = decode_track(&wav).unwrap().track_hash.clone();
    // A stale hint is replaced by the real hash.
    let result = analyzer.analyse(Input::Path { path: wav.clone(), track_hash: Some("cd".repeat(32)) }, &Options::default(), &Control::default()).unwrap();
    assert_eq!((result.track_hash.as_str(), result.decode_sample_rate), (expected.as_str(), 48_000));
    assert!((result.duration_seconds - 2.0).abs() < 1e-9);

    let refused = |input: Input, opts: &Options| analyzer.analyse(input, opts, &Control::default()).unwrap_err().code;
    assert_eq!(refused(Input::Path { path: dir.path().join("missing.wav"), track_hash: None }, &Options::default()), ErrorCode::DecodeFailed);
    assert_eq!(refused(Input::Path { path: wav.clone(), track_hash: Some("XYZ".into()) }, &Options::default()), ErrorCode::InvalidInput);
    assert_eq!(refused(Input::Decoded(decoded([Vec::new(), Vec::new()], RATE)), &Options::default()), ErrorCode::EmptyAudio);
    assert_eq!(refused(Input::Path { path: wav.clone(), track_hash: None }, &Options { target_lufs: -3.0, ..Options::default() }), ErrorCode::InvalidInput);
    let bad_voice = Options { voice: Some(StemsRef { model_id: "../x".into() }), ..Options::default() };
    assert_eq!(refused(Input::Path { path: wav, track_hash: None }, &bad_voice), ErrorCode::InvalidInput);
}
