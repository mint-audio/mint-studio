//! Clips and the clip store, pad grid presets and sets.

use crate::support::*;
use mint_studio_library::*;
use serde_json::json;
use std::path::Path;

/// Writes `seconds` of a stereo 48 kHz kick-like pulse at 120 BPM.
fn write_capture(path: &Path, seconds: f64) -> u64 {
    let spec = hound::WavSpec { channels: 2, sample_rate: 48000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    let frames = (seconds * 48000.0) as u64;
    for i in 0..frames {
        let t = (i % 24000) as f32 / 48000.0;
        let s = ((t * 60.0 * std::f32::consts::TAU).sin() * (-t * 30.0).exp() * 20000.0) as i16;
        w.write_sample(s).unwrap();
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
    frames
}

fn captured(path: &Path, frames: u64) -> ClipCaptured {
    captured_from(path, frames, json!(["drums", "bass"]))
}

fn captured_from(path: &Path, frames: u64, stems: serde_json::Value) -> ClipCaptured {
    serde_json::from_value(json!({
        "v": 1, "frame": 480000, "event": "clip.captured", "seq": 7, "client": "app", "deck": 1, "row": 1, "column": 1,
        "stems": stems,
        "clip": {"path": path.to_string_lossy(), "bpm": 120, "beats": 8},
        "source_regions": [{"source_beat": 128, "beats": 8}],
        "frames": frames
    }))
    .unwrap()
}

#[test]
fn a_capture_from_a_mix_only_deck_is_a_clip_of_the_mix() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Glass Harbour", "Nova Field");
    analyse(&t.lib, &a.uid, 1, 120.0, key(9, true), 0.6);
    let incoming = t.lib.incoming_capture_path();
    let frames = write_capture(&incoming, 2.0);
    let clip = t.lib.clips_add_captured(&ClipsAddCaptured { clip_captured: captured_from(&incoming, frames, json!([])), track: a.uid.clone(), name: None, colour: None }).unwrap();
    assert_schema("library-clip", &clip);
    assert_eq!(clip.source.as_ref().unwrap().stems, ClipStems::Mix(MixStems::Mix));
    assert!(!incoming.exists());
    assert_eq!(t.lib.clips_list().unwrap().clips, vec![clip]);
}

#[test]
fn a_capture_whose_commit_fails_stays_in_incoming_and_can_be_added_again() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Glass Harbour", "Nova Field");
    analyse(&t.lib, &a.uid, 1, 120.0, key(9, true), 0.6);
    let incoming = t.lib.incoming_capture_path();
    let frames = write_capture(&incoming, 2.0);
    // A deferred foreign key on every new clip row fails the commit, after the move.
    let side = rusqlite::Connection::open(&t.db).unwrap();
    side.execute_batch(
        "CREATE TABLE trap_parent (uid TEXT PRIMARY KEY);
         CREATE TABLE trap (clip TEXT REFERENCES trap_parent (uid) DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER trap_clips AFTER INSERT ON clips BEGIN INSERT INTO trap VALUES (NEW.uid); END;",
    )
    .unwrap();
    let add = || t.lib.clips_add_captured(&ClipsAddCaptured { clip_captured: captured(&incoming, frames), track: a.uid.clone(), name: None, colour: None });
    let e = add().unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(incoming.exists(), "the capture is back where the engine wrote it");
    let stem = incoming.file_stem().unwrap().to_string_lossy().into_owned();
    assert!(!t.lib.clip_store().join(format!("{stem}.wav")).exists());
    assert!(t.lib.clips_list().unwrap().clips.is_empty());

    side.execute_batch("DROP TRIGGER trap_clips; DROP TABLE trap; DROP TABLE trap_parent;").unwrap();
    let clip = add().unwrap();
    assert_eq!(clip.uid, stem);
    assert!(!incoming.exists());
    assert!(t.lib.clip_store().join(&clip.file).exists());
}

#[test]
fn a_capture_moves_into_the_clip_store_and_plays_from_a_pad_until_deleted() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Glass Harbour", "Nova Field");
    let incoming = t.lib.incoming_capture_path();
    let frames = write_capture(&incoming, 4.0);
    let e = t.lib.clips_add_captured(&ClipsAddCaptured { clip_captured: captured(&incoming, frames), track: a.uid.clone(), name: None, colour: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "the source track needs a content hash");
    analyse(&t.lib, &a.uid, 1, 120.0, key(9, true), 0.6);

    let (_sub, events) = record(&t.lib);
    let clip = t.lib.clips_add_captured(&ClipsAddCaptured { clip_captured: captured(&incoming, frames), track: a.uid.clone(), name: None, colour: Some(Colour::Aqua) }).unwrap();
    assert_schema("library-clip", &clip);
    assert_eq!(clip.uid, incoming.file_stem().unwrap().to_string_lossy());
    assert_eq!((clip.format, clip.sample_rate, clip.channels, clip.frames, clip.beats, clip.bpm), (ClipFormat::Wav, 48000, 2, frames, Some(8.0), Some(120.0)));
    assert_eq!((clip.name.as_str(), clip.key, clip.origin), ("Glass Harbour", Some(key(9, true)), ClipOrigin::Captured));
    let src = clip.source.as_ref().unwrap();
    assert_eq!((src.track.as_str(), src.content_hash.as_str()), (a.uid.as_str(), hash(1).as_str()));
    assert!(!incoming.exists());
    let stored = t.lib.clip_store().join(&clip.file);
    assert!(stored.exists());
    let reference = t.lib.clip_ref(&clip).unwrap();
    assert_ref("https://mint-studio.dev/schemas/engine-clip-ref.schema.json", &reference);
    assert_eq!(reference.path, stored.to_string_lossy());
    assert!(matches!(&events.lock().unwrap()[0], LibraryEvent::Changed { areas: Some(a), .. } if a == &[Area::Clips]));

    // Captures must come from the incoming folder.
    let elsewhere = t.dir.path().join("elsewhere.wav");
    write_capture(&elsewhere, 0.5);
    let e = t.lib.clips_add_captured(&ClipsAddCaptured { clip_captured: captured(&elsewhere, 24000), track: a.uid.clone(), name: None, colour: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);

    let updated = t.lib.clips_update(&ClipUpdate { uid: clip.uid.clone(), name: Some("Glass drums 8".into()), gain_db: Some(-3.0), ..ClipUpdate::default() }).unwrap();
    assert_eq!((updated.name.as_str(), updated.gain_db, updated.colour), ("Glass drums 8", -3.0, Some(Colour::Aqua)));
    assert_eq!(t.lib.clips_update(&ClipUpdate { uid: clip.uid.clone(), beats: Some(8.1), ..ClipUpdate::default() }).unwrap_err().code, ErrorCode::InvalidArgument);

    let pad = |row: u8, column: u8, clip: &str| Pad { row, column, clip: clip.into(), launch_mode: LaunchMode::Loop, quantize: None, gain_db: None, colour: None };
    let preset = PadPreset {
        uid: "01JF8Z3K7Q0000000000000601".into(),
        name: "Warm-up kit".into(),
        quantize: Quantize::Bar,
        pads: vec![pad(1, 1, &clip.uid), Pad { quantize: Some(Quantize::FourBars), gain_db: Some(-2.0), ..pad(1, 2, &clip.uid) }],
        created_at: "2026-12-17T10:00:00Z".into(),
        updated_at: "2026-12-17T10:00:00Z".into(),
    };
    let saved = t.lib.pads_put(&preset).unwrap();
    assert_schema("library-pad-preset", &saved);
    assert_eq!(saved.pads, preset.pads);
    let dup = PadPreset { pads: vec![pad(1, 1, &clip.uid), pad(1, 1, &clip.uid)], ..preset.clone() };
    assert_eq!(t.lib.pads_put(&dup).unwrap_err().code, ErrorCode::InvalidArgument);
    let unknown = PadPreset { pads: vec![pad(2, 2, "01JF8Z3K7Q0000000000000000")], ..preset.clone() };
    assert_eq!(t.lib.pads_put(&unknown).unwrap_err().code, ErrorCode::NotFound);
    let off = PadPreset { pads: vec![pad(9, 1, &clip.uid)], ..preset.clone() };
    assert_eq!(t.lib.pads_put(&off).unwrap_err().code, ErrorCode::InvalidArgument);

    // Deleting the clip deletes its file and empties its pads.
    assert_eq!(t.lib.clips_delete(&UidArg { uid: clip.uid.clone() }).unwrap().deleted, 1);
    assert!(!stored.exists());
    assert!(t.lib.clips_list().unwrap().clips.is_empty());
    assert!(t.lib.pads_list().unwrap().presets[0].pads.is_empty());
    assert_eq!(t.lib.pads_delete(&UidArg { uid: preset.uid }).unwrap().deleted, 1);
}

#[test]
fn sets_store_the_arrangement_verbatim_and_refuse_previews() {
    let t = open();
    let fixture: LibrarySet = serde_json::from_value(read("schemas/fixtures/library-set/valid/saved-arrangement.json")).unwrap();
    let saved = t.lib.sets_put(&fixture).unwrap();
    assert_schema("library-set", &saved);
    assert_eq!(saved.arrangement, fixture.arrangement);
    let list = t.lib.sets_list().unwrap().sets;
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].uid.as_str(), list[0].name.as_str()), (fixture.uid.as_str(), fixture.name.as_str()));
    assert_eq!(t.lib.sets_get(&UidArg { uid: fixture.uid.clone() }).unwrap().arrangement, fixture.arrangement);

    let mut preview = fixture.clone();
    preview.arrangement["preview"] = json!(true);
    assert_eq!(t.lib.sets_put(&preview).unwrap_err().code, ErrorCode::InvalidArgument);
    let renamed = t.lib.sets_put(&LibrarySet { name: "Harbour Club, final".into(), ..fixture.clone() }).unwrap();
    assert_eq!(renamed.created_at, saved.created_at);
    assert_eq!(t.lib.sets_delete(&UidArg { uid: fixture.uid.clone() }).unwrap().deleted, 1);
    assert_eq!(t.lib.sets_get(&UidArg { uid: fixture.uid }).unwrap_err().code, ErrorCode::NotFound);
}
