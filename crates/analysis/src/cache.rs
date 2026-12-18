//! The analysis cache, `<cache>/analysis/<track-hash>/` beside the stems cache: `result.json`, `waveform-mix.v2.bin`,
//! `waveform-stems.<model-id>.v2.bin` and the job lock `.lock`. Every file is written to a `*.tmp` sibling, fsynced and
//! renamed into place, so a file is complete or absent.
use std::collections::hash_map::RandomState;
use std::fs::{self, File, TryLockError};
use std::hash::BuildHasher;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use crate::analyzer::{CancelToken, ANALYSIS_VERSION};
use crate::error::{AnalysisError, ErrorCode};
use crate::stems;
use crate::types::{is_model_id, is_track_hash, AnalysisResult, ModelRef, SCHEMA_VERSION};
use crate::waveform::{self, Kind, StemsBuilder};

pub const RESULT: &str = "result.json";
pub const WAVEFORM_MIX: &str = "waveform-mix.v2.bin";
const LOCK: &str = ".lock";
const POLL: Duration = Duration::from_millis(50);

pub fn waveform_stems_name(model_id: &str) -> String {
    format!("waveform-stems.{model_id}.v2.bin")
}

/// The neural models a current result must have used: a verified model with a runtime (and, for key, the neural key
/// enabled). The default, nothing installed, is what the DSP analysis needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub beats: Option<ModelRef>,
    pub key: Option<ModelRef>,
}

/// A readable cached result and whether a re-run would change it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cached {
    pub result: AnalysisResult,
    pub stale: bool,
}

pub struct Cache {
    root: PathBuf,
}

/// The job lock of one entry, held until dropped.
pub struct EntryLock {
    _file: File,
}

impl Cache {
    /// `root` is the stems cache root, `<cache>`.
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn entry_dir(&self, track_hash: &str) -> PathBuf {
        self.root.join("analysis").join(track_hash)
    }

    /// The cached result, if readable, with its freshness against what is installed and the stems cache.
    pub fn result(&self, track_hash: &str, installed: &Installed) -> Option<Cached> {
        if !is_track_hash(track_hash) {
            return None;
        }
        let text = fs::read_to_string(self.entry_dir(track_hash).join(RESULT)).ok()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        if value.get("schema_version").and_then(|v| v.as_u64()) != Some(u64::from(SCHEMA_VERSION)) {
            return None;
        }
        let result: AnalysisResult = serde_json::from_value(value).ok()?;
        if result.track_hash != track_hash {
            return None;
        }
        let missing = |wanted: &Option<ModelRef>, used: &Option<ModelRef>| wanted.as_ref().is_some_and(|w| used.as_ref().map(|u| &u.sha256) != Some(&w.sha256));
        let stale = result.analysis_version < ANALYSIS_VERSION
            || missing(&installed.beats, &result.models.beats)
            || missing(&installed.key, &result.models.key)
            || (result.voice_model_id.is_none() && stems::newest(&self.root, track_hash).is_some());
        Some(Cached { result, stale })
    }

    /// The mix waveform file, when one is in place and well formed.
    pub fn waveform_mix(&self, track_hash: &str) -> Option<Vec<u8>> {
        if !is_track_hash(track_hash) {
            return None;
        }
        let bytes = fs::read(self.entry_dir(track_hash).join(WAVEFORM_MIX)).ok()?;
        waveform::parse(&bytes, Kind::Mix).map(|_| bytes)
    }

    /// The stems waveform of a finished stems entry, built on first call and rebuilt when the entry is newer.
    pub fn waveform_stems(&self, track_hash: &str, model_id: &str) -> Result<Vec<u8>, AnalysisError> {
        if !is_track_hash(track_hash) || !is_model_id(model_id) {
            return Err(AnalysisError::invalid("not a stem cache reference"));
        }
        let not_ready = || AnalysisError::new(ErrorCode::StemsNotReady, format!("the stems of {track_hash} with {model_id} are not split"));
        let entry = stems::entry(&self.root, track_hash, model_id).ok_or_else(not_ready)?;
        let path = self.entry_dir(track_hash).join(waveform_stems_name(model_id));
        if let Some(bytes) = current_stems_waveform(&path, entry.done_at) {
            return Ok(bytes);
        }
        let _lock = self.lock(track_hash, &CancelToken::default())?;
        // Another job may have built it while this one waited.
        if let Some(bytes) = current_stems_waveform(&path, entry.done_at) {
            return Ok(bytes);
        }
        let rate = entry.meta.sample_rate;
        let mut builder = StemsBuilder::new(rate);
        let read = entry.read(stems::STEMS, |stem, frame, value| builder.push(stem, frame, value))?;
        if read != rate {
            return Err(AnalysisError::new(ErrorCode::DecodeFailed, format!("{}: stems at {read} Hz, meta.json says {rate} Hz", entry.dir.display())));
        }
        let bytes = builder.finish();
        write_atomic(&self.entry_dir(track_hash), &waveform_stems_name(model_id), &bytes)?;
        Ok(bytes)
    }

    /// Removes a track's analysis entry; its stems entry stays.
    pub fn purge(&self, track_hash: &str) -> Result<(), AnalysisError> {
        if !is_track_hash(track_hash) {
            return Err(AnalysisError::invalid("not a track hash"));
        }
        let dir = self.entry_dir(track_hash);
        match fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(AnalysisError::cache_io(&dir, e)),
            _ => Ok(()),
        }
    }

    /// Deletes the `*.tmp` leftovers of interrupted writes in entries no job holds (startup). Returns how many.
    pub fn sweep(&self) -> usize {
        let Ok(entries) = fs::read_dir(self.root.join("analysis")) else { return 0 };
        let mut removed = 0;
        for entry in entries.flatten() {
            let dir = entry.path();
            let Ok(lock) = File::options().create(true).write(true).truncate(false).open(dir.join(LOCK)) else { continue };
            if lock.try_lock().is_err() {
                continue;
            }
            for file in fs::read_dir(&dir).into_iter().flatten().flatten() {
                if file.file_name().to_string_lossy().ends_with(".tmp") && fs::remove_file(file.path()).is_ok() {
                    removed += 1;
                }
            }
        }
        removed
    }

    /// Takes the entry's job lock (advisory, across processes), waiting while another job holds it.
    pub fn lock(&self, track_hash: &str, cancel: &CancelToken) -> Result<EntryLock, AnalysisError> {
        let dir = self.entry_dir(track_hash);
        fs::create_dir_all(&dir).map_err(|e| AnalysisError::cache_io(&dir, e))?;
        let path = dir.join(LOCK);
        let file = File::options().create(true).write(true).truncate(false).open(&path).map_err(|e| AnalysisError::cache_io(&path, e))?;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(EntryLock { _file: file }),
                Err(TryLockError::WouldBlock) => {
                    if cancel.is_cancelled() {
                        return Err(AnalysisError::cancelled());
                    }
                    sleep(POLL);
                }
                Err(TryLockError::Error(e)) => return Err(AnalysisError::cache_io(&path, e)),
            }
        }
    }
}

fn current_stems_waveform(path: &Path, done_at: SystemTime) -> Option<Vec<u8>> {
    let written = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if written < done_at {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    waveform::parse(&bytes, Kind::Stems).map(|_| bytes)
}

fn temporary_name(name: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let random = RandomState::new().hash_one((std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed), SystemTime::now()));
    format!("{name}.{random:016x}.tmp")
}

/// Writes `<dir>/<name>` atomically: a fsynced temporary sibling renamed over the target.
pub fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), AnalysisError> {
    fs::create_dir_all(dir).map_err(|e| AnalysisError::cache_io(dir, e))?;
    let temporary = dir.join(temporary_name(name));
    let target = dir.join(name);
    let written = File::create(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(e) = written.and_then(|()| fs::rename(&temporary, &target)) {
        let _ = fs::remove_file(&temporary);
        return Err(AnalysisError::cache_io(&target, e));
    }
    // The rename is durable once the directory is synced; Windows cannot open a directory to sync it.
    #[cfg(unix)]
    File::open(dir).and_then(|d| d.sync_all()).map_err(|e| AnalysisError::cache_io(dir, e))?;
    Ok(())
}
