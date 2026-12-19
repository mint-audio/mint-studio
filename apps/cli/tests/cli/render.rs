//! Offline render of an edited track: the output is exactly as long as the edit list's timeline.

use mint_studio_stems::types::{AudioFormat, CacheMeta, Layout, Provider};
use serde_json::json;

use crate::support::{kicks, mint, mint_json, music, text, RATE};

/// A finished stems entry of `hash` under `<data>/cache`: the drums stem is the track, the others silence.
fn stems_entry(data: &std::path::Path, hash: &str, frames: u64) {
    let dir = data.join("cache").join("stems").join(hash).join("htdemucs");
    std::fs::create_dir_all(&dir).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (stem, name) in names.iter().enumerate() {
        let spec = hound::WavSpec { channels: 2, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut writer = hound::WavWriter::create(dir.join(name), spec).unwrap();
        for n in 0..frames {
            let v = if stem == 1 { (n as f32 * 0.01).sin() * 0.5 } else { 0.0 };
            writer.write_sample(v).unwrap();
            writer.write_sample(v).unwrap();
        }
        writer.finalize().unwrap();
    }
    let meta = CacheMeta {
        schema_version: 1,
        track_hash: hash.to_owned(),
        model_id: "htdemucs".into(),
        model_version: None,
        model_sha256: "0".repeat(64),
        layout: Layout::StereoPerStem,
        format: AudioFormat::Wav,
        files: names.iter().map(|n| n.to_string()).collect(),
        decode_sample_rate: RATE,
        sample_rate: RATE,
        duration_seconds: frames as f64 / f64::from(RATE),
        provider: Provider::Cpu,
        device: "test".into(),
        ort_version: "0".into(),
        hop_percent: 50,
        split_seconds: 1.0,
        rtf: 1.0,
        created_at: "2026-01-01T00:00:00Z".into(),
    };
    std::fs::write(dir.join("meta.json"), serde_json::to_string(&meta).unwrap()).unwrap();
    std::fs::write(dir.join("done"), "").unwrap();
}

#[test]
fn an_edited_track_renders_to_its_timeline_length() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let file = kicks(&dir.path().join("loop.wav"), 120.0, 24.0, 220.0);
    mint_json(&data, &["analyze", text(&file)]).result();
    let track = mint_json(&data, &["library", "show", text(&file)]).result()["tracks"][0].clone();
    let (uid, hash) = (track["uid"].as_str().unwrap(), track["content_hash"].as_str().unwrap());
    stems_entry(&data, hash, 24 * u64::from(RATE));

    let analysis = mint_json(&data, &["run", "-c", &json!({"track": uid}).to_string().replace("{", "analysis.show {")]).result();
    let beats: Vec<f64> = analysis["grid"]["beats"].as_array().unwrap().iter().map(|b| b.as_f64().unwrap()).collect();
    let downbeat = analysis["grid"]["downbeat_index"].as_u64().unwrap() as usize;
    // Bar 2 twice, then bar 4: twelve beats from three regions.
    let first = downbeat + 4;
    let regions = json!([{"source_beat": first, "beats": 4}, {"source_beat": first, "beats": 4}, {"source_beat": first + 8, "beats": 4}]);
    let stamp = "2026-01-01T00:00:00Z";
    let edit = json!({"edit": {"uid": "01ARZ3NDEKTSV4RRFFQ69G5FAV", "track": uid, "name": "radio", "position": 0, "beats_per_bar": 4, "regions": regions, "created_at": stamp, "updated_at": stamp}});
    mint_json(&data, &["run", "-c", &format!("track.edit.put {edit}")]).result();

    let out = dir.path().join("radio.wav");
    let rendered = mint_json(&data, &["render", text(&file), "--edit", "radio", "-o", text(&out)]).result();
    let seconds: f64 = [(first, 4), (first, 4), (first + 8, 4)].iter().map(|&(sb, b)| beats[sb + b] - beats[sb]).sum();
    let expected = (seconds * f64::from(RATE)).round() as u64;
    assert_eq!(rendered["frames"], json!(expected), "{rendered}");
    let wav = hound::WavReader::open(&out).unwrap();
    assert_eq!(u64::from(wav.duration()), expected);
    assert_eq!(wav.spec().sample_rate, RATE);
    assert!((seconds - 6.0).abs() < 0.05, "twelve beats at 120 BPM: {seconds}");
}

#[test]
fn without_stems_or_a_stem_model_a_track_and_its_edit_render_from_the_full_mix() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let file = kicks(&dir.path().join("loop.wav"), 120.0, 12.0, 220.0);
    mint_json(&data, &["analyze", text(&file)]).result();

    let out = dir.path().join("mix.wav");
    let rendered = mint_json(&data, &["render", text(&file), "-o", text(&out)]).result();
    assert_eq!(rendered["stems"], json!(false), "{rendered}");
    assert_eq!(rendered["frames"], json!(12 * u64::from(RATE)), "the whole track: {rendered}");
    let mut wav = hound::WavReader::open(&out).unwrap();
    assert_eq!((wav.spec().sample_rate, wav.spec().bits_per_sample), (RATE, 24), "the file's own rate, 24-bit");
    assert_eq!(u64::from(wav.duration()), 12 * u64::from(RATE));
    let peak = wav.samples::<i32>().map(|s| s.unwrap().unsigned_abs()).max().unwrap();
    assert!(peak > 1 << 20, "the mix is heard: peak {peak}");

    let edit = mint_json(&data, &["track", "edit", text(&file), "--name", "radio", "--bars", "2:2"]).result();
    let analysis = mint_json(&data, &["run", "-c", &format!("analysis.show {}", json!({"track": edit["track"]}))]).result();
    let beats: Vec<f64> = analysis["grid"]["beats"].as_array().unwrap().iter().map(|b| b.as_f64().unwrap()).collect();
    let first = edit["regions"][0]["source_beat"].as_u64().unwrap() as usize;
    let expected = ((beats[first + 8] - beats[first]) * f64::from(RATE)).round() as u64;
    let edited = dir.path().join("radio.wav");
    let run = mint(&data, &["render", text(&file), "--edit", "radio", "-o", text(&edited)]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stderr.contains("Rendered from the full mix") && run.stderr.contains("mint stems setup"), "the note names the fix: {}", run.stderr);
    assert_eq!(u64::from(hound::WavReader::open(&edited).unwrap().duration()), expected, "two bars of the edit timeline");
}

#[test]
fn a_track_never_analysed_is_not_rendered_without_stems() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let file = kicks(&dir.path().join("loop.wav"), 120.0, 12.0, 220.0);
    mint_json(&data, &["run", "-c", &format!("track.add {}", json!({"path": text(&file)}))]).result();
    let refused = mint_json(&data, &["render", text(&file), "-o", text(&dir.path().join("mix.wav"))]);
    let error = &refused.json()["error"];
    assert_eq!((refused.code, error["domain"].clone(), error["domain_code"].clone()), (1, json!("analysis"), json!("invalid_input")), "{error}");
    assert!(error["message"].as_str().unwrap().contains("analyse it first"), "{error}");
}

#[test]
fn stems_status_says_in_words_what_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let run = mint(&dir.path().join("data"), &["stems", "status"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.starts_with("No stem model installed. Decks play the full mix. Run `mint stems setup`"), "{}", run.stdout);
    assert!(run.stdout.lines().any(|l| l.starts_with("model") && l.contains("htdemucs") && l.contains("missing")), "{}", run.stdout);
}

#[test]
fn a_plan_that_places_no_track_is_automix_failure() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let files = music(dir.path());
    mint_json(&data, &["analyze", text(&dir.path().join("music"))]).result();
    let shown = mint_json(&data, &["library", "show", text(&files[0]), text(&files[1]), text(&files[2])]).result();
    for track in shown["tracks"].as_array().unwrap() {
        stems_entry(&data, track["content_hash"].as_str().unwrap(), 24 * u64::from(RATE));
    }
    let planned = mint_json(&data, &["set", "plan", "Short", "--tracks", text(&files[0]), text(&files[1]), text(&files[2])]);
    let error = &planned.json()["error"];
    assert_eq!(planned.code, 1, "{error}");
    assert_eq!((error["code"].clone(), error["domain"].clone()), (json!("failed"), json!("automix")), "automix's own diagnostic: {error}");
    assert_eq!(mint_json(&data, &["run", "-c", "set.list"]).result()["sets"], json!([]));
}

#[test]
fn a_set_of_tracks_without_stems_plans_and_renders_from_their_full_mixes() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let files = [kicks(&dir.path().join("one.wav"), 124.0, 120.0, 220.0), kicks(&dir.path().join("two.wav"), 124.0, 120.0, 261.63)];
    mint_json(&data, &["analyze", text(&files[0]), text(&files[1])]).result();
    let planned = mint_json(&data, &["set", "plan", "Full mix", "--tracks", text(&files[0]), text(&files[1])]).result();
    let songs = planned["arrangement"]["songs"].as_array().unwrap();
    assert!(!songs.is_empty() && songs.iter().all(|s| s.get("model_id").is_none()), "full-mix songs: {planned}");

    let out = dir.path().join("set.wav");
    let rendered = mint_json(&data, &["set", "render", planned["uid"].as_str().unwrap(), "-o", text(&out)]).result();
    let mut wav = hound::WavReader::open(&out).unwrap();
    assert_eq!(u64::from(wav.duration()), rendered["frames"].as_u64().unwrap(), "{rendered}");
    let peak = wav.samples::<i32>().map(|s| s.unwrap().unsigned_abs()).max().unwrap();
    assert!(peak > 1 << 20, "the full mixes are heard: peak {peak}");
}
