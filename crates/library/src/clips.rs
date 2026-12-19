//! Clips and the clip store `clips/` (docs/library.md, Clips and pad grid presets).

use crate::audio::probe;
use crate::clip_import::tempo;
use crate::error::{invalid, not_found, Result};
use crate::grids::load_grid;
use crate::pads::{load_all, store_pads};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{clip_chars, is_uid, key_from_code, mode_parse, mode_str, ms_to_rfc3339, new_uid, now_ms};
use crate::Library;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// `clips_add_captured` input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipsAddCaptured {
    pub clip_captured: ClipCaptured,
    pub track: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<Colour>,
}

/// `clips_update` input.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipUpdate {
    pub uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub colour: Option<Option<Colour>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats: Option<f64>,
}

/// `clips_list` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipsOut {
    pub clips: Vec<Clip>,
}

const CLIP_COLUMNS: &str = "uid, name, colour, file, format, sample_rate, channels, frames, bpm, beats, start_ms, beats_per_bar, key_tonic, key_mode,
    origin, source_track, source_hash, source_stems, source_regions, imported_name, gain_db, created_at";

fn clip_from_row(r: &Row) -> rusqlite::Result<Clip> {
    let format: String = r.get(4)?;
    let origin: String = r.get(14)?;
    let key_tonic: Option<u8> = r.get(12)?;
    let key_mode: Option<String> = r.get(13)?;
    let source_track: Option<String> = r.get(15)?;
    let source = match source_track {
        Some(track) => {
            let stems: String = r.get(17)?;
            let regions: String = r.get(18)?;
            Some(ClipSource {
                track,
                content_hash: r.get(16)?,
                stems: serde_json::from_str(&stems).unwrap_or(ClipStems::Mix(MixStems::Mix)),
                source_regions: serde_json::from_str(&regions).unwrap_or_default(),
            })
        }
        None => None,
    };
    Ok(Clip {
        uid: r.get(0)?,
        name: r.get(1)?,
        colour: r.get::<_, Option<i64>>(2)?.and_then(Colour::from_index),
        file: r.get(3)?,
        format: if format == "flac" { ClipFormat::Flac } else { ClipFormat::Wav },
        sample_rate: r.get(5)?,
        channels: r.get(6)?,
        frames: r.get::<_, i64>(7)? as u64,
        bpm: r.get(8)?,
        beats: r.get(9)?,
        start_ms: r.get(10)?,
        beats_per_bar: r.get(11)?,
        key: match (key_tonic, key_mode) {
            (Some(tonic), Some(mode)) => Some(Key { tonic, mode: mode_parse(&mode) }),
            _ => None,
        },
        origin: if origin == "captured" { ClipOrigin::Captured } else { ClipOrigin::Imported },
        source,
        imported_name: r.get(19)?,
        gain_db: r.get(20)?,
        created_at: ms_to_rfc3339(r.get(21)?),
    })
}

pub(crate) fn load_clip(tx: &Tx, uid: &str) -> Result<Clip> {
    tx.conn()
        .query_row(&format!("SELECT {CLIP_COLUMNS} FROM clips WHERE uid = ?1"), [uid], clip_from_row)
        .optional()?
        .map_or_else(|| not_found(format!("no clip {uid}")), Ok)
}

pub(crate) fn check_musical(bpm: f64, beats: f64, gain_db: f64) -> Result<()> {
    if !(20.0..=400.0).contains(&bpm) {
        return invalid("clip bpm is 20-400");
    }
    if !(0.25..=256.0).contains(&beats) || (beats * 4.0).fract() != 0.0 {
        return invalid("clip beats are 0.25-256 in quarter beats");
    }
    check_gain(gain_db)
}

fn check_gain(gain_db: f64) -> Result<()> {
    if !(-24.0..=24.0).contains(&gain_db) {
        return invalid("clip gain_db is -24 to 24");
    }
    Ok(())
}

/// Moves the engine's capture from `clips/.incoming/` into the clip store and records it.
pub(crate) fn add_captured(lib: &Library, input: &ClipsAddCaptured) -> Result<Clip> {
    let paths = lib.paths().clone();
    let event = &input.clip_captured;
    let src = Path::new(&event.clip.path);
    let incoming = fs::canonicalize(&paths.incoming)?;
    let parent = src.parent().map(fs::canonicalize).transpose().ok().flatten();
    if parent.as_deref() != Some(incoming.as_path()) || src.extension().is_none_or(|e| e != "wav") {
        return invalid(format!("captures are written to {}/<uid>.wav", paths.incoming.display()));
    }
    if !src.exists() {
        return not_found(format!("no capture at {}", src.display()));
    }
    let Some(info) = probe(src) else { return invalid("the capture is not a readable WAV file") };
    if !(info.channels == 1 || info.channels == 2) || info.sample_rate < 8000 || info.frames == 0 {
        return invalid("a clip is mono or stereo, at least 8 kHz and not empty");
    }
    let gain_db = event.clip.gain_db.unwrap_or(0.0);
    check_musical(event.clip.bpm, event.clip.beats, gain_db)?;
    let start_ms = event.clip.start_ms.unwrap_or(0.0);
    if event.source_regions.is_empty() {
        return invalid("a capture names its source regions");
    }
    // A capture from a mix-only deck names no stems: the clip comes from the whole mix.
    let stems = if event.stems.is_empty() { ClipStems::Mix(MixStems::Mix) } else { ClipStems::Stems(event.stems.clone()) };
    if let Some(name) = &input.name {
        if name.is_empty() || name.chars().count() > 64 {
            return invalid("clip names are 1-64 characters");
        }
    }
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // The capture moves into the store before the commit, so no reader ever sees a clip
    // without its file; a failed transaction moves it back. A retry after recovery keeps the
    // uid the file already carries (recovery may have registered the moved file meanwhile).
    let mut moved: Option<(String, PathBuf)> = None;
    let result = lib.transaction(|tx| {
        let track = tx.resolve(&input.track)?;
        let (hash, title, eff_key, analysis_bpb): (Option<String>, String, Option<i64>, Option<u8>) =
            tx.conn().query_row("SELECT content_hash, eff_title, eff_key, beats_per_bar FROM tracks WHERE uid = ?1", [&track], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        let Some(hash) = hash else { return invalid("the source track has no content hash yet") };
        let uid = match &moved {
            Some((uid, _)) => {
                tx.conn().execute("DELETE FROM clips WHERE uid = ?1", [uid])?;
                uid.clone()
            }
            None => {
                let taken: Option<String> = tx.conn().query_row("SELECT uid FROM clips WHERE uid = ?1", [&stem], |r| r.get(0)).optional()?;
                if is_uid(&stem) && taken.is_none() { stem.clone() } else { new_uid() }
            }
        };
        let file = format!("{uid}.wav");
        let beats_per_bar = load_grid(tx, &track)?.map(|g| g.beats_per_bar).or(analysis_bpb).unwrap_or(4);
        let key = eff_key.and_then(key_from_code);
        let name = input.name.clone().unwrap_or_else(|| clip_chars(&title, 64));
        tx.conn().execute(
            "INSERT INTO clips (uid, name, colour, file, format, sample_rate, channels, frames, bpm, beats, start_ms, beats_per_bar, key_tonic, key_mode,
                                origin, source_track, source_hash, source_stems, source_regions, gain_db, created_at)
             VALUES (?1, ?2, ?3, ?4, 'wav', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'captured', ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                uid,
                name,
                input.colour.map(Colour::index),
                file,
                info.sample_rate,
                info.channels,
                info.frames as i64,
                event.clip.bpm,
                event.clip.beats,
                start_ms,
                beats_per_bar,
                key.map(|k| k.tonic),
                key.map(|k| mode_str(k.mode)),
                track,
                hash,
                serde_json::to_string(&stems)?,
                serde_json::to_string(&event.source_regions)?,
                gain_db,
                now_ms()
            ],
        )?;
        tx.area(Area::Clips);
        if moved.is_none() {
            let dest = paths.clips.join(&file);
            fs::rename(src, &dest)?;
            moved = Some((uid.clone(), dest));
        }
        load_clip(tx, &uid)
    });
    if let (Err(_), Some((_, dest))) = (&result, &moved) {
        // The transaction's error is the one to report; a capture that cannot move back stays
        // in the store, where recovery's re-registration finds it.
        let _ = fs::rename(dest, src);
    }
    result
}

/// Deletes a clip, its pads in every preset, and then its file.
pub(crate) fn delete(lib: &Library, uid: &str) -> Result<Deleted> {
    let file = lib.transaction(|tx| {
        let clip = load_clip(tx, uid)?;
        tx.conn().execute("DELETE FROM clips WHERE uid = ?1", [uid])?;
        for preset in load_all(tx)? {
            if preset.pads.iter().any(|p| p.clip == uid) {
                let pads: Vec<Pad> = preset.pads.into_iter().filter(|p| p.clip != uid).collect();
                store_pads(tx, &preset.uid, &pads)?;
                tx.area(Area::PadPresets);
            }
        }
        tx.area(Area::Clips);
        Ok(clip.file)
    })?;
    match fs::remove_file(lib.paths().clips.join(file)) {
        Ok(()) => Ok(Deleted { deleted: 1 }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Deleted { deleted: 1 }),
        Err(e) => Err(e.into()),
    }
}

impl Library {
    /// The `engine-clip-ref` the engine's `clip.load` takes for a clip of this library;
    /// `invalid_argument` while the clip's tempo is unknown.
    pub fn clip_ref(&self, clip: &Clip) -> Result<ClipRef> {
        let (Some(bpm), Some(beats)) = (clip.bpm, clip.beats) else {
            return invalid(format!("clip {} has no known tempo; set its bpm first", clip.uid));
        };
        Ok(ClipRef {
            path: self.paths().clips.join(&clip.file).to_string_lossy().into_owned(),
            bpm,
            beats,
            start_ms: Some(clip.start_ms),
            gain_db: Some(clip.gain_db),
        })
    }
}

impl Tx<'_> {
    pub fn clips_list(&self) -> Result<ClipsOut> {
        let mut stmt = self.conn().prepare_cached(&format!("SELECT {CLIP_COLUMNS} FROM clips ORDER BY created_at, uid"))?;
        let clips = stmt.query_map([], clip_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(ClipsOut { clips })
    }

    pub fn clips_update(&self, input: &ClipUpdate) -> Result<Clip> {
        self.require_write()?;
        let clip = load_clip(self, &input.uid)?;
        let name = input.name.clone().unwrap_or(clip.name);
        if name.is_empty() || name.chars().count() > 64 {
            return invalid("clip names are 1-64 characters");
        }
        let colour = input.colour.unwrap_or(clip.colour);
        let gain_db = input.gain_db.unwrap_or(clip.gain_db);
        check_gain(gain_db)?;
        let (bpm, beats) = match (input.bpm, input.beats, clip.bpm, clip.beats) {
            (None, None, bpm, beats) => (bpm, beats),
            (bpm, beats, Some(old_bpm), Some(old_beats)) => (Some(bpm.unwrap_or(old_bpm)), Some(beats.unwrap_or(old_beats))),
            // An unknown tempo: the one given, the other from the audio's length.
            (bpm, beats, _, _) => {
                let seconds = clip.frames as f64 / f64::from(clip.sample_rate) - clip.start_ms / 1000.0;
                let (bpm, beats) = tempo(bpm, beats, seconds)?;
                (Some(bpm), Some(beats))
            }
        };
        if let (Some(bpm), Some(beats)) = (bpm, beats) {
            check_musical(bpm, beats, gain_db)?;
        }
        self.conn().execute(
            "UPDATE clips SET name = ?2, colour = ?3, gain_db = ?4, bpm = ?5, beats = ?6 WHERE uid = ?1",
            params![input.uid, name, colour.map(Colour::index), gain_db, bpm, beats],
        )?;
        self.area(Area::Clips);
        load_clip(self, &input.uid)
    }
}
