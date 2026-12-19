//! The DSP analysis is correct on audio whose answer is known.
use std::sync::{Arc, Mutex};
use std::time::Instant;

use mint_studio_analysis::types::{Mode, SectionKind};
use mint_studio_analysis::waveform::{self, Kind};
use mint_studio_analysis::{AnalysisResult, Analyzer, Control, Input, ModelSet, Options};
use mint_studio_stems::audio::Stereo;

use crate::support::*;

fn analyse(sound: Stereo, rate: u32) -> AnalysisResult {
    let dir = tempfile::tempdir().unwrap();
    Analyzer::new(dir.path(), ModelSet::none()).analyse(Input::Decoded(decoded(sound, rate)), &Options::default(), &Control::default()).unwrap()
}

fn nearest(beats: &[f64], at: f64) -> f64 {
    beats.iter().map(|b| (b - at).abs()).fold(f64::INFINITY, f64::min)
}

#[test]
fn click_and_drum_tracks_at_90_124_and_174_bpm_get_their_tempo_and_beats() {
    for (bpm, first) in [(90.0, 0.37), (124.0, 0.5), (174.0, 0.21)] {
        for (what, (sound, truth)) in [("clicks", clicks(bpm, 60.0, first, RATE)), ("drums", drums(bpm, 60.0, first, RATE))] {
            let bpm_label = format!("{bpm} bpm {what}");
            let result = analyse(sound, RATE);
            let grid = result.grid.as_ref().unwrap_or_else(|| panic!("{bpm_label}: no grid"));
            let found = result.bpm.unwrap();
            assert!((found - bpm).abs() < 0.1, "{bpm_label}: found {found}");
            assert!(grid.trust >= 0.55, "{bpm_label}: trust {}", grid.trust);
            // Grid lines before the first and after the last kick have no kick to compare with.
            let inside = grid.beats.iter().filter(|&&b| b > truth[0] - 0.01 && b < truth[truth.len() - 1] + 0.01);
            let worst = inside.map(|&b| nearest(&truth, b)).fold(0.0, f64::max);
            assert!(worst < 0.010, "{bpm_label}: a beat is {:.1} ms from its click", worst * 1000.0);
            // Every kick has a grid line: none missed.
            let missed = truth.iter().filter(|&&t| t > 0.1 && nearest(&grid.beats, t) > 0.010).count();
            assert_eq!(missed, 0, "{bpm_label}");
            let down = grid.beats[grid.downbeat_index as usize];
            let k = truth.iter().position(|&t| (t - down).abs() < 0.010).unwrap();
            // The generated bars are 4 beats with the first one louder.
            assert_eq!((grid.beats_per_bar, k % 4), (4, 0), "{bpm_label}: {} beats a bar, downbeat on beat {k}", grid.beats_per_bar);
            println!("{bpm_label}: found {found:.4}, trust {:.2}, worst beat {:.1} ms, downbeat on beat {k}, {} beats a bar", grid.trust, worst * 1000.0, grid.beats_per_bar);
        }
    }
}

#[test]
fn a_waltz_is_three_beats_a_bar_on_its_loud_beat() {
    for bpm in [90.0, 124.0, 174.0] {
        let (sound, truth) = drums_in_bars(3, bpm, 60.0, 0.4, RATE);
        let result = analyse(sound, RATE);
        let grid = result.grid.as_ref().unwrap_or_else(|| panic!("{bpm} bpm waltz: no grid"));
        let down = grid.beats[grid.downbeat_index as usize];
        let k = truth.iter().position(|&t| (t - down).abs() < 0.010).unwrap_or_else(|| panic!("{bpm} bpm waltz: downbeat {down} on no beat"));
        assert_eq!((grid.beats_per_bar, k % 3), (3, 0), "{bpm} bpm waltz: {} beats a bar, downbeat on beat {k}", grid.beats_per_bar);
    }
}

#[test]
fn silence_and_short_tracks_have_no_grid_but_still_loudness_and_waveform() {
    let dir = tempfile::tempdir().unwrap();
    let analyzer = Analyzer::new(dir.path(), ModelSet::none());
    let quiet = analyzer.analyse(Input::Decoded(decoded(silence(30.0, RATE), RATE)), &Options::default(), &Control::default()).unwrap();
    assert_eq!((quiet.grid.as_ref(), quiet.bpm, quiet.key.as_ref(), quiet.sections.len()), (None, None, None, 0));
    assert_eq!((quiet.loudness.integrated_lufs, quiet.loudness.true_peak_db, quiet.loudness.gain_db), (None, -200.0, None));
    assert_eq!(quiet.energy, 0.0);
    assert!(analyzer.cache().waveform_mix(&quiet.track_hash).is_some());

    // Six seconds of clear drums is still too short for a grid.
    let (short, _) = drums(124.0, 6.0, 0.2, RATE);
    let short = analyzer.analyse(Input::Decoded(decoded(short, RATE)), &Options::default(), &Control::default()).unwrap();
    assert!(short.grid.is_none() && short.bpm.is_none() && short.key.is_none() && short.sections.is_empty());
    assert!(short.loudness.integrated_lufs.is_some() && short.energy > 0.0);
}

#[test]
fn chord_progressions_in_a_minor_and_f_major_are_keyed_correctly() {
    // A minor: i iv V i (Am Dm E Am), with the root an octave below.
    let a_minor: [&[i32]; 4] = [&[45, 57, 60, 64], &[50, 62, 65, 69], &[52, 64, 68, 71], &[45, 57, 60, 64]];
    // F major: I IV V I (F Bb C F).
    let f_major: [&[i32]; 4] = [&[41, 53, 57, 60], &[46, 58, 62, 65], &[48, 60, 64, 67], &[41, 53, 57, 60]];
    for (chords, tonic, mode) in [(&a_minor, 9, Mode::Minor), (&f_major, 5, Mode::Major)] {
        let result = analyse(progression(chords, 2.0, 32.0, RATE), RATE);
        let key = result.key.unwrap_or_else(|| panic!("no key for tonic {tonic}"));
        assert_eq!((key.tonic, key.mode), (tonic, mode), "{key:?}");
        assert!(key.confidence > 0.0 && key.confidence <= 0.85, "{key:?}");
    }
    // At 48 kHz too: 32 s is 375 × 4096 frames, a whole number of resampler chunks.
    let result = analyse(progression(&a_minor, 2.0, 32.0, 48_000), 48_000);
    let key = result.key.unwrap();
    assert_eq!((key.tonic, key.mode), (9, Mode::Minor));
}

#[test]
fn a_sustained_root_position_triad_over_a_kick_is_keyed_at_the_lowest_confidence() {
    // A minor, C major and G major: the triad with its root an octave below, held for the whole track over a kick.
    for (bpm, chord, tonic, mode) in [(120.0, [45, 57, 60, 64], 9, Mode::Minor), (128.0, [36, 48, 52, 55], 0, Mode::Major), (100.0, [43, 55, 59, 62], 7, Mode::Major)] {
        let mut sound = silence(60.0, RATE);
        let mut at = 0.0;
        while at < 59.7 {
            kick(&mut sound, RATE, at, 0.8);
            at += 60.0 / bpm;
        }
        add(&mut sound, &progression(&[&chord], 60.0, 60.0, RATE));
        let key = analyse(sound, RATE).key.unwrap_or_else(|| panic!("{bpm} bpm: no key"));
        assert_eq!((key.tonic, key.mode), (tonic, mode), "{bpm} bpm: {key:?}");
        assert!(key.confidence > 0.0 && key.confidence <= 0.85, "{bpm} bpm: {key:?}");
    }
}

#[test]
fn kicks_from_the_first_sample_get_a_first_beat_at_the_start_and_every_beat_on_its_kick() {
    for bpm in [120.0, 128.0, 100.0] {
        let mut sound = silence(60.0, RATE);
        let truth: Vec<f64> = (0..).map(|k| f64::from(k) * 60.0 / bpm).take_while(|at| *at < 59.7).collect();
        for at in &truth {
            kick(&mut sound, RATE, *at, 0.8);
        }
        let result = analyse(sound, RATE);
        let grid = result.grid.as_ref().unwrap_or_else(|| panic!("{bpm} bpm: no grid"));
        assert!(grid.beats[0] < 0.002, "{bpm} bpm: the first beat is at {} s, not on the kick at 0 s", grid.beats[0]);
        let worst = truth.iter().zip(&grid.beats).map(|(t, b)| (t - b).abs()).fold(0.0, f64::max);
        assert!(worst < 0.002, "{bpm} bpm: a beat is {:.2} ms from its kick", worst * 1000.0);
        println!("{bpm} bpm kicks: beats[1] {:.5} s (true {:.5}), worst beat {:.2} ms", grid.beats[1], truth[1], worst * 1000.0);
    }
}

#[test]
fn a_minus_23_lufs_reference_sine_measures_minus_23() {
    // EBU Tech 3341 case 1: 1 kHz, -23 dBFS on both channels, at 48 kHz and 44.1 kHz.
    for rate in [48_000, 44_100] {
        let result = analyse(sine(1000.0, -23.0, 20.0, rate), rate);
        let lufs = result.loudness.integrated_lufs.unwrap();
        assert!((lufs + 23.0).abs() < 0.2, "{rate} Hz: {lufs}");
        assert!((result.loudness.true_peak_db + 23.0).abs() < 0.1, "{}", result.loudness.true_peak_db);
        // Target -10 needs +13 dB; the boost is clamped to +12.
        assert_eq!(result.loudness.gain_db, Some(12.0));
    }
    // EBU Tech 3341 case 3: -36, -23, -36 dBFS for 10, 60, 10 s gates to -23 LUFS.
    let mut gated = sine(1000.0, -36.0, 10.0, 48_000);
    for (db, seconds) in [(-23.0, 60.0), (-36.0, 10.0)] {
        let part = sine(1000.0, db, seconds, 48_000);
        gated[0].extend_from_slice(&part[0]);
        gated[1].extend_from_slice(&part[1]);
    }
    let lufs = analyse(gated, 48_000).loudness.integrated_lufs.unwrap();
    assert!((lufs + 23.0).abs() < 0.2, "{lufs}");
}

#[test]
fn the_true_peak_sees_peaks_between_samples() {
    // A quarter-rate sine sampled 45 degrees off its peaks: every sample is at -3 dB of the real peak.
    let rate = 48_000;
    let one: Vec<f32> = (0..rate as usize).map(|i| (0.5 * (std::f64::consts::FRAC_PI_2 * i as f64 + std::f64::consts::FRAC_PI_4).sin()) as f32).collect();
    let sample_peak = 20.0 * f64::from(one.iter().fold(0.0f32, |m, v| m.max(v.abs()))).log10();
    let tp = mint_studio_analysis::loudness::true_peak_db(&[one.clone(), one]);
    assert!(sample_peak < -8.9, "{sample_peak}");
    assert!((tp - (-6.02)).abs() < 0.6, "true peak {tp}");
}

#[test]
fn quiet_loud_quiet_blocks_of_16_bars_are_sections_on_those_bars() {
    let (first, period) = (BLOCKS_FIRST, 60.0 / BLOCKS_BPM);
    let block = 64.0 * period;
    let sound = blocks(RATE);
    let result = analyse(sound, RATE);
    let grid = result.grid.as_ref().expect("a grid");
    let down = grid.beats[grid.downbeat_index as usize];
    assert!((down - first).abs() < 0.010, "first downbeat at {down}");
    let starts: Vec<u32> = result.sections.iter().map(|s| s.start_beat - grid.downbeat_index).collect();
    assert_eq!(starts, vec![0, 64, 128], "{:?}", result.sections);
    for (section, at) in result.sections.iter().zip([0.0, block, 2.0 * block]) {
        assert!((grid.beats[section.start_beat as usize] - (first + at)).abs() < 0.010);
    }
    let energy: Vec<f64> = result.sections.iter().map(|s| s.energy).collect();
    assert!(energy[1] > energy[0] + 0.1 && energy[1] > energy[2] + 0.1, "{energy:?}");
    assert_eq!(result.sections.last().map(|s| s.start_beat + s.beats), Some(grid.beats.len() as u32));
    assert!(result.sections.iter().all(|s| s.has_voice.is_none() && s.kind != SectionKind::Bridge));
}

#[test]
fn a_four_minute_track_is_timed() {
    let seconds = 240.0;
    let (mut sound, _) = drums(124.0, seconds, 0.4, RATE);
    let a_minor: [&[i32]; 4] = [&[45, 57, 60, 64], &[50, 62, 65, 69], &[52, 64, 68, 71], &[45, 57, 60, 64]];
    add(&mut sound, &progression(&a_minor, 60.0 / 124.0 * 4.0, seconds, RATE));
    let track = decoded(sound, RATE);
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let marks = Arc::new(Mutex::new(Vec::new()));
    let log = marks.clone();
    let ctl = Control { progress: Box::new(move |stage, _| log.lock().unwrap().push((stage, started.elapsed().as_secs_f64()))), ..Control::default() };
    let result = Analyzer::new(dir.path(), ModelSet::none()).analyse(Input::Decoded(track), &Options::default(), &ctl).unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let mut previous = 0.0;
    let stages: Vec<String> = marks.lock().unwrap().iter().map(|(stage, at)| (format!("{stage:?} {:.2}", at - previous), previous = *at).0).collect();
    println!("analysis of a 4-minute 44.1 kHz track: {elapsed:.2} s ({}; bpm {:?}, key {:?})", stages.join(", "), result.bpm, result.key.as_ref().map(|k| (k.tonic, k.mode)));
    assert!((result.bpm.unwrap() - 124.0).abs() < 0.1);
}

/// The tempo, the beats against the true ones and 4 beats a bar, starting on the loud beat when `loud_first` (when the
/// first beat of the bar is still louder than the others): what every edge case keeps.
fn assert_grid(result: &AnalysisResult, bpm: f64, truth: &[f64], what: &str, loud_first: bool) {
    let grid = result.grid.as_ref().unwrap_or_else(|| panic!("{what}: no grid"));
    let found = result.bpm.unwrap();
    assert!((found - bpm).abs() < 0.1, "{what}: found {found}");
    let inside = grid.beats.iter().filter(|&&b| b > truth[0] - 0.01 && b < truth[truth.len() - 1] + 0.01);
    let worst = inside.map(|&b| nearest(truth, b)).fold(0.0, f64::max);
    assert!(worst < 0.010, "{what}: a beat is {:.1} ms from its kick", worst * 1000.0);
    let down = grid.beats[grid.downbeat_index as usize];
    let k = truth.iter().position(|&t| (t - down).abs() < 0.010).unwrap_or_else(|| panic!("{what}: downbeat {down} on no kick"));
    assert_eq!(grid.beats_per_bar, 4, "{what}");
    if loud_first {
        assert_eq!(k % 4, 0, "{what}: downbeat on beat {k}");
    }
}

#[test]
fn a_mono_file_is_analysed_as_the_same_sound_in_stereo() {
    let dir = tempfile::tempdir().unwrap();
    let (sound, truth) = drums(124.0, 30.0, 0.3, RATE);
    let (mono, stereo) = (dir.path().join("mono.wav"), dir.path().join("stereo.wav"));
    write_wav16(&mono, &[&sound[0]], RATE);
    write_wav16(&stereo, &[&sound[0], &sound[1]], RATE);
    let run = |path: &std::path::Path| {
        let cache = tempfile::tempdir().unwrap();
        let input = Input::Path { path: path.to_path_buf(), track_hash: None };
        Analyzer::new(cache.path(), ModelSet::none()).analyse(input, &Options::default(), &Control::default()).unwrap()
    };
    let (mut from_mono, from_stereo) = (run(&mono), run(&stereo));
    assert_grid(&from_mono, 124.0, &truth, "mono", true);
    // Mono is decoded to two equal channels, so the PCM, its hash and every result are those of the stereo file.
    from_mono.analysed_at.clone_from(&from_stereo.analysed_at);
    assert_eq!(from_mono, from_stereo);
}

#[test]
fn tracks_at_48_and_96_khz_get_the_grid_and_loudness_of_44_1_khz() {
    let reference = analyse(drums(124.0, 30.0, 0.3, RATE).0, RATE);
    // 352 × 4096 frames at 48 kHz: a whole number of resampler chunks, which once failed to resample.
    for (rate, seconds) in [(48_000, 352.0 * 4096.0 / 48_000.0), (96_000, 30.0)] {
        let (sound, truth) = drums(124.0, seconds, 0.3, rate);
        let frames = sound[0].len() as u64;
        let dir = tempfile::tempdir().unwrap();
        let analyzer = Analyzer::new(dir.path(), ModelSet::none());
        let result = analyzer.analyse(Input::Decoded(decoded(sound, rate)), &Options::default(), &Control::default()).unwrap();
        let what = format!("{rate} Hz");
        assert_grid(&result, 124.0, &truth, &what, true);
        assert_eq!(result.decode_sample_rate, rate);
        let (lufs, reference_lufs) = (result.loudness.integrated_lufs.unwrap(), reference.loudness.integrated_lufs.unwrap());
        assert!((lufs - reference_lufs).abs() < 0.2, "{what}: {lufs} LUFS against {reference_lufs}");
        assert!((result.loudness.true_peak_db - reference.loudness.true_peak_db).abs() < 0.5, "{what}: {:?}", result.loudness);
        // The mix waveform summarises the decoded audio at its own rate.
        let header = waveform::parse(&analyzer.cache().waveform_mix(&result.track_hash).unwrap(), Kind::Mix).unwrap();
        assert_eq!((header.sample_rate, header.frames, header.detail_bins), (rate, frames, waveform::detail_bins(frames, rate)));
    }
}

#[test]
fn a_dc_offset_moves_neither_the_grid_nor_the_loudness() {
    let (clean, truth) = drums(124.0, 30.0, 0.3, RATE);
    let mut offset = clean.clone();
    offset.iter_mut().flatten().for_each(|v| *v += 0.2);
    let (clean, offset) = (analyse(clean, RATE), analyse(offset, RATE));
    assert_grid(&offset, 124.0, &truth, "DC offset", true);
    // K-weighting's high-pass removes DC from the loudness, but the peaks really are higher.
    let (lufs, clean_lufs) = (offset.loudness.integrated_lufs.unwrap(), clean.loudness.integrated_lufs.unwrap());
    assert!((lufs - clean_lufs).abs() < 0.2, "{lufs} LUFS against {clean_lufs}");
    assert!(offset.loudness.true_peak_db > clean.loudness.true_peak_db, "{:?} against {:?}", offset.loudness, clean.loudness);
}

#[test]
fn a_clipped_track_keeps_its_grid_and_is_turned_down_not_up() {
    let (mut sound, truth) = drums(124.0, 30.0, 0.3, RATE);
    sound.iter_mut().flatten().for_each(|v| *v = (*v * 8.0).clamp(-1.0, 1.0));
    let result = analyse(sound, RATE);
    // Every kick clips to full scale, so no beat of the bar is louder and the downbeat may be any of them.
    assert_grid(&result, 124.0, &truth, "clipped", false);
    let loudness = &result.loudness;
    // Full-scale samples: the true peak is at least 0 dBTP, and the gain never boosts past −1 dBTP.
    assert!(loudness.true_peak_db >= -0.01, "{loudness:?}");
    assert!(loudness.gain_db.unwrap() <= 0.0 && loudness.gain_db.unwrap() >= -24.0, "{loudness:?}");
    assert!(result.sections.iter().all(|s| s.energy.is_finite() && (0.0..=1.0).contains(&s.energy)));
}

/// The child process of `a_twenty_minute_file_is_analysed_within_its_memory_bound` analyses the file this names.
#[cfg(target_os = "linux")]
const MEMORY_CHILD: &str = "MINT_ANALYSIS_MEMORY_CHILD";
/// The bound on that peak, in multiples of the decoded PCM.
#[cfg(target_os = "linux")]
const PEAK_PER_PCM: u64 = 3;

/// Peak resident memory of a whole analysis of a 20-minute 16-bit stereo 44.1 kHz file, measured in a process of its
/// own (Linux `VmHWM`): the decoded PCM alone is 1200 s × 44 100 × 2 × 4 bytes ≈ 423 MB.
#[cfg(target_os = "linux")]
#[test]
fn a_twenty_minute_file_is_analysed_within_its_memory_bound() {
    const NAME: &str = "dsp::a_twenty_minute_file_is_analysed_within_its_memory_bound";
    const SECONDS: f64 = 1200.0;
    if let Ok(path) = std::env::var(MEMORY_CHILD) {
        let cache = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let input = Input::Path { path: path.into(), track_hash: None };
        let result = Analyzer::new(cache.path(), ModelSet::none()).analyse(input, &Options::default(), &Control::default()).unwrap();
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let peak_kb: u64 = status.lines().find_map(|l| l.strip_prefix("VmHWM:")).and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok()).unwrap();
        println!("MEMORY peak_kb={peak_kb} seconds={:.2} bpm={:?}", started.elapsed().as_secs_f64(), result.bpm);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.wav");
    {
        let (sound, _) = drums(124.0, SECONDS, 0.4, RATE);
        write_wav16(&path, &[&sound[0], &sound[1]], RATE);
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([NAME, "--exact", "--nocapture", "--test-threads=1"])
        .env(MEMORY_CHILD, &path)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}{}", String::from_utf8_lossy(&output.stderr));
    let line = stdout.lines().find_map(|l| Some(&l[l.find("MEMORY ")?..])).unwrap_or_else(|| panic!("{stdout}"));
    println!("analysis of a 20-minute file: {line}");
    let peak_kb: u64 = line.split_whitespace().find_map(|w| w.strip_prefix("peak_kb=")).unwrap().parse().unwrap();
    let pcm_kb = (SECONDS * f64::from(RATE) * 2.0 * 4.0 / 1024.0) as u64;
    assert!(line.contains("bpm=Some(12"), "{line}");
    assert!(peak_kb < PEAK_PER_PCM * pcm_kb, "peak {peak_kb} kB against {pcm_kb} kB of decoded PCM");
}

/// House loops: (name, bpm, chords, melody, tonic, mode).
type Loop = (&'static str, f64, [&'static [i32]; 4], [i32; 8], u8, Mode);

const LOOPS: [Loop; 6] = [
    // Am F C G and Dm Bb F C share their notes with C and F major: the phrases start on the minor tonic.
    ("A minor", 120.0, [&[45, 57, 60, 64], &[41, 57, 60, 65], &[48, 55, 60, 64], &[43, 55, 59, 62]], [69, 71, 72, 74, 76, 74, 72, 71], 9, Mode::Minor),
    ("C major", 124.0, [&[48, 60, 64, 67], &[41, 60, 65, 69], &[43, 59, 62, 67], &[48, 60, 64, 67]], [72, 74, 76, 77, 79, 77, 76, 74], 0, Mode::Major),
    ("G major", 128.0, [&[43, 59, 62, 67], &[48, 60, 64, 67], &[50, 57, 62, 66], &[43, 59, 62, 67]], [67, 69, 71, 72, 74, 72, 71, 69], 7, Mode::Major),
    ("D minor", 100.0, [&[50, 62, 65, 69], &[46, 62, 65, 70], &[41, 60, 65, 69], &[48, 60, 64, 67]], [74, 76, 77, 79, 81, 79, 77, 76], 2, Mode::Minor),
    // The same chords from the relative major's tonic: C G Am F and F C Dm Bb.
    ("C major from A minor's chords", 122.0, [&[48, 55, 60, 64], &[43, 55, 59, 62], &[45, 57, 60, 64], &[41, 57, 60, 65]], [72, 71, 69, 71, 72, 74, 76, 74], 0, Mode::Major),
    ("F major from D minor's chords", 126.0, [&[41, 60, 65, 69], &[48, 60, 64, 67], &[50, 62, 65, 69], &[46, 62, 65, 70]], [77, 76, 74, 76, 77, 79, 81, 79], 5, Mode::Major),
];

#[test]
fn house_loops_with_off_beat_hats_get_their_tempo_a_grid_on_the_kicks_and_their_key() {
    for (name, bpm, chords, melody, tonic, mode) in LOOPS {
        let result = analyse(song(bpm, &chords, &melody, 45.0, RATE), RATE);
        let grid = result.grid.as_ref().unwrap_or_else(|| panic!("{name}: no grid"));
        let found = result.bpm.unwrap();
        assert!((found - bpm).abs() < 0.02, "{name}: {found} bpm, not {bpm}");
        // A kick starts every beat from 0 s; the hats are halfway between.
        let worst = grid.beats.iter().map(|b| (b / (60.0 / bpm) - (b / (60.0 / bpm)).round()).abs() * 60.0 / bpm).fold(0.0, f64::max);
        assert!(grid.beats[0] < 0.005 && worst < 0.005, "{name}: the first beat is at {} s, a beat {:.1} ms from its kick", grid.beats[0], worst * 1000.0);
        let key = result.key.unwrap_or_else(|| panic!("{name}: no key"));
        assert_eq!((key.tonic, key.mode), (tonic, mode), "{name}: {key:?}");
        println!("{name}: {found:.3} bpm, first beat {:.4} s, worst beat {:.2} ms, key confidence {}", grid.beats[0], worst * 1000.0, key.confidence);
    }
}
