//! Shared helpers: the repository root, schema validators and a fictional library.
use jsonschema::{Resource, Validator};
use mint_studio_automix::*;
use serde_json::Value;
use std::path::PathBuf;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn read(path: &str) -> Value {
    let text = std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

/// A validator for one schema file, with its sibling schemas registered for `$ref`.
pub fn validator(name: &str) -> Validator {
    let mut options = jsonschema::options();
    for sibling in ["engine-cache-ref", "engine-clip-ref", "engine-command", "automix-request", "automix-arrangement", "automix-suggest-request", "automix-suggestions"] {
        let value = read(&format!("schemas/{sibling}.schema.json"));
        let uri = value["$id"].as_str().unwrap().to_string();
        options = options.with_resource(&uri, Resource::from_contents(value).unwrap());
    }
    options.build(&read(&format!("schemas/{name}.schema.json"))).unwrap()
}

pub fn assert_valid(validator: &Validator, value: &Value, what: &str) {
    let errors: Vec<String> = validator.iter_errors(value).map(|e| format!("{e} at {}", e.instance_path)).collect();
    assert!(errors.is_empty(), "{what}: {errors:?}");
}

/// A library of `n` tracks: tempos 96 to 132, a few keys, verse/chorus sections with and without voice.
pub fn library(n: usize) -> Vec<Track> {
    (0..n)
        .map(|i| {
            let bpm = 96.0 + ((i * 7) % 6) as f64 * 7.0;
            let interval = 60.0 / bpm;
            let duration = 200.0 + (i % 4) as f64 * 15.0;
            let count = (duration / interval) as usize;
            let kinds = [SectionKind::Intro, SectionKind::Verse, SectionKind::Chorus, SectionKind::Verse, SectionKind::Chorus, SectionKind::Outro];
            let per = count as f64 / kinds.len() as f64;
            let sections = kinds
                .iter()
                .enumerate()
                .map(|(k, kind)| Section {
                    start_beat: (k as f64 * per).floor(),
                    end_beat: ((k + 1) as f64 * per).floor(),
                    kind: *kind,
                    energy: Some(0.3 + 0.1 * k as f64),
                    has_voice: Some(!matches!(kind, SectionKind::Intro | SectionKind::Outro)),
                })
                .collect();
            Track {
                track: TrackRef { plugin_id: "org.mint.source.local".into(), track_id: format!("song-{i:04}") },
                title: Some(format!("Song {i}")),
                artist: Some(format!("Artist {}", i % 5)),
                track_hash: format!("{:064x}", i + 1),
                duration_seconds: duration,
                bpm,
                beats: (0..count).map(|b| 0.25 + b as f64 * interval).collect(),
                downbeat_index: (i % 4) as u32,
                beats_per_bar: 4,
                key: Some(Key { tonic: ((i * 5) % 12) as u8, mode: if i % 3 == 0 { Mode::Minor } else { Mode::Major } }),
                energy: 0.35 + 0.05 * (i % 10) as f64,
                stems: Stems { state: StemState::Ready, model_id: Some("htdemucs".into()) },
                sections,
            }
        })
        .collect()
}

pub fn request(n: usize, seed: u64) -> Request {
    Request {
        schema_version: SchemaVersion,
        seed,
        options: Options { vibe: Vibe::Smooth, bold: Bold::Club, stay: Stay::Medium, size: None, lead: false, max_decks: 2, load_lead_ms: None },
        tracks: library(n),
        base: None,
        preview: None,
    }
}
