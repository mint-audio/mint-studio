//! Content-addressed stem cache: `<cache>/stems/<track-hash>/<model-id>/` with `done` written last.
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use crate::error::SplitError;
use crate::types::CacheMeta;

pub const DONE: &str = "done";
pub const META: &str = "meta.json";
const JOB_LOCK: &str = ".lock";
const POLL: Duration = Duration::from_millis(100);

pub struct Cache {
    root: PathBuf,
}

/// A directory being written by this job. Dropping it without `finish` deletes it, so cancel, failure and panic leave nothing behind.
pub struct Entry {
    dir: PathBuf,
    lock: Option<File>,
    finished: bool,
}

pub enum Begun {
    Fresh(Entry),
    /// Another job finished the same entry while this one waited.
    Done(CacheMeta),
}

impl Cache {
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn bench_path(&self) -> PathBuf {
        self.root.join("bench.json")
    }

    pub fn gpu_lock_path(&self, device_index: u32) -> PathBuf {
        self.root.join(format!("gpu-{device_index}.lock"))
    }

    pub fn entry_dir(&self, track_hash: &str, model_id: &str) -> PathBuf {
        self.root.join("stems").join(track_hash).join(model_id)
    }

    /// The entry's `meta.json`, only when `done` exists.
    pub fn lookup(&self, track_hash: &str, model_id: &str) -> Option<CacheMeta> {
        read_done(&self.entry_dir(track_hash, model_id))
    }

    /// Takes the job lock of an entry, waiting while another job holds it. `cancelled` is polled while waiting.
    pub fn begin(&self, track_hash: &str, model_id: &str, cancelled: &dyn Fn() -> bool) -> Result<Begun, SplitError> {
        let dir = self.entry_dir(track_hash, model_id);
        loop {
            if let Some(meta) = read_done(&dir) {
                return Ok(Begun::Done(meta));
            }
            fs::create_dir_all(&dir).map_err(|e| SplitError::cache_io(&dir.display().to_string(), e))?;
            let lock = File::options().create(true).write(true).truncate(false).open(dir.join(JOB_LOCK)).map_err(|e| SplitError::cache_io(&dir.display().to_string(), e))?;
            match lock.try_lock() {
                Ok(()) => {
                    if let Some(meta) = read_done(&dir) {
                        return Ok(Begun::Done(meta));
                    }
                    clear_partial(&dir);
                    return Ok(Begun::Fresh(Entry { dir, lock: Some(lock), finished: false }));
                }
                Err(TryLockError::WouldBlock) => {
                    if cancelled() {
                        return Err(SplitError::cancelled());
                    }
                    sleep(POLL);
                }
                Err(TryLockError::Error(e)) => return Err(SplitError::cache_io(&dir.display().to_string(), e)),
            }
        }
    }

    /// Removes entries without `done` that no running job holds (startup cleanup).
    pub fn sweep(&self) -> usize {
        let mut removed = 0;
        let Ok(tracks) = fs::read_dir(self.root.join("stems")) else { return 0 };
        for track in tracks.flatten() {
            let Ok(models) = fs::read_dir(track.path()) else { continue };
            for model in models.flatten() {
                let dir = model.path();
                if dir.join(DONE).exists() {
                    continue;
                }
                let held = File::options().write(true).open(dir.join(JOB_LOCK)).is_ok_and(|lock| lock.try_lock().is_err());
                if !held && fs::remove_dir_all(&dir).is_ok() {
                    removed += 1;
                }
            }
            // Only succeeds when the track directory is now empty.
            let _ = fs::remove_dir(track.path());
        }
        removed
    }
}

impl Entry {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes `meta.json`, then the empty `done` marker last.
    pub fn finish(mut self, meta: &CacheMeta) -> Result<(), SplitError> {
        let io = |e: std::io::Error| SplitError::cache_io(&self.dir.display().to_string(), e);
        let text = serde_json::to_string_pretty(meta).map_err(|e| SplitError::cache_io("meta.json", e))?;
        let meta_file = File::create(self.dir.join(META)).map_err(io)?;
        std::io::Write::write_all(&mut &meta_file, text.as_bytes()).map_err(io)?;
        meta_file.sync_all().map_err(io)?;
        let done = File::create(self.dir.join(DONE)).map_err(io)?;
        done.sync_all().map_err(io)?;
        self.finished = true;
        Ok(())
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        // The lock file must be closed before the directory can be removed on Windows.
        self.lock.take();
        let _ = fs::remove_dir_all(&self.dir);
        if let Some(track) = self.dir.parent() {
            let _ = fs::remove_dir(track);
        }
    }
}

fn read_done(dir: &Path) -> Option<CacheMeta> {
    if !dir.join(DONE).exists() {
        return None;
    }
    serde_json::from_str(&fs::read_to_string(dir.join(META)).ok()?).ok()
}

fn clear_partial(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_name() != JOB_LOCK {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}
