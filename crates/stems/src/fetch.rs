//! Fetching one file into a resumable `.part`: local sources by chunked copy, HTTP(S) by the system `curl`
//! (shipped with Windows 10+, macOS and common Linux distributions, as Mint's `mint doctor` does), so the app carries no TLS stack.
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::error::ProvisionError;
use crate::registry::hex;
use crate::splitter::CancelToken;
use crate::types::ProvisionErrorCode as Code;

const CHUNK: usize = 1 << 20;
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq)]
pub enum Location {
    Path(PathBuf),
    Url(String),
}

impl Location {
    /// `https://…`, `http://` on loopback only, `file://…` or an absolute path.
    pub fn parse(text: &str) -> Result<Self, ProvisionError> {
        let refuse = |why: &str| Err(ProvisionError::new(Code::SourceFailed, format!("location '{text}': {why}")));
        if let Some(rest) = text.strip_prefix("file://") {
            return Ok(Location::Path(file_url_path(rest)));
        }
        if text.starts_with("https://") {
            return Ok(Location::Url(text.to_owned()));
        }
        if let Some(rest) = text.strip_prefix("http://") {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let host = if authority.starts_with('[') { authority.split_inclusive(']').next().unwrap_or_default() } else { authority.split(':').next().unwrap_or_default() };
            return if matches!(host, "localhost" | "127.0.0.1" | "[::1]") { Ok(Location::Url(text.to_owned())) } else { refuse("plain http is accepted for loopback only; use https") };
        }
        let path = PathBuf::from(text);
        if path.is_absolute() {
            Ok(Location::Path(path))
        } else {
            refuse("expected https://, file:// or an absolute path")
        }
    }

    /// A file next to this one (the files of a runtime pack sit beside its `pack.json`).
    pub fn sibling(&self, name: &str) -> Location {
        match self {
            Location::Path(path) => Location::Path(path.with_file_name(name)),
            Location::Url(url) => {
                let base = url.split(['?', '#']).next().unwrap_or(url);
                let dir = base.rsplit_once('/').map_or(base, |(dir, _)| dir);
                Location::Url(format!("{dir}/{name}"))
            }
        }
    }
}

impl std::fmt::Display for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Location::Path(path) => write!(f, "{}", path.display()),
            Location::Url(url) => f.write_str(url),
        }
    }
}

fn file_url_path(rest: &str) -> PathBuf {
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let decoded = (raw[i] == b'%' && i + 2 < raw.len()).then(|| std::str::from_utf8(&raw[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        match decoded {
            Some(byte) => {
                bytes.push(byte);
                i += 3;
            }
            None => {
                bytes.push(raw[i]);
                i += 1;
            }
        }
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    // `file:///C:/x` names `C:/x` on Windows.
    let windows_drive = text.len() >= 3 && text.starts_with('/') && text.as_bytes()[2] == b':' && text.as_bytes()[1].is_ascii_alphabetic();
    PathBuf::from(if cfg!(windows) && windows_drive { &text[1..] } else { &text })
}

/// Brings `part` up to the whole file, resuming from what it already holds. `progress` gets the bytes in `part`.
/// With `expected` known, a part of that size is taken as complete; the caller verifies it.
pub fn fetch(location: &Location, part: &Path, expected: Option<u64>, cancel: &CancelToken, progress: &mut dyn FnMut(u64)) -> Result<(), ProvisionError> {
    let have = fs::metadata(part).map_or(0, |m| m.len());
    if let Some(size) = expected {
        if have == size {
            progress(have);
            return Ok(());
        }
        if have > size {
            fs::remove_file(part).map_err(|e| ProvisionError::io(part, e))?;
        }
    }
    if let Some(parent) = part.parent() {
        fs::create_dir_all(parent).map_err(|e| ProvisionError::io(parent, e))?;
    }
    match location {
        Location::Path(source) => copy(source, part, cancel, progress),
        Location::Url(url) => curl(url, part, cancel, progress),
    }
}

fn copy(source: &Path, part: &Path, cancel: &CancelToken, progress: &mut dyn FnMut(u64)) -> Result<(), ProvisionError> {
    let mut input = File::open(source).map_err(|e| {
        let code = if e.kind() == std::io::ErrorKind::NotFound { Code::SourceFailed } else { Code::SourceUnreachable };
        ProvisionError::new(code, format!("{}: {e}", source.display()))
    })?;
    let source_len = input.metadata().map_err(|e| ProvisionError::new(Code::SourceUnreachable, format!("{}: {e}", source.display())))?.len();
    let mut output = OpenOptions::new().create(true).append(true).open(part).map_err(|e| ProvisionError::io(part, e))?;
    let mut done = output.metadata().map_err(|e| ProvisionError::io(part, e))?.len();
    if done > source_len {
        output.set_len(0).map_err(|e| ProvisionError::io(part, e))?;
        done = 0;
    }
    input.seek(SeekFrom::Start(done)).map_err(|e| ProvisionError::new(Code::SourceUnreachable, format!("{}: {e}", source.display())))?;
    let mut buffer = vec![0u8; CHUNK];
    progress(done);
    loop {
        if cancel.is_cancelled() {
            output.sync_all().map_err(|e| ProvisionError::io(part, e))?;
            return Err(ProvisionError::cancelled());
        }
        let n = input.read(&mut buffer).map_err(|e| ProvisionError::new(Code::SourceUnreachable, format!("{}: {e}", source.display())))?;
        if n == 0 {
            break;
        }
        output.write_all(&buffer[..n]).map_err(|e| ProvisionError::io(part, e))?;
        done += n as u64;
        progress(done);
    }
    output.sync_all().map_err(|e| ProvisionError::io(part, e))
}

fn curl(url: &str, part: &Path, cancel: &CancelToken, progress: &mut dyn FnMut(u64)) -> Result<(), ProvisionError> {
    // A second attempt starts over when the server cannot resume the existing part.
    for attempt in 0..2 {
        let resuming = fs::metadata(part).is_ok_and(|m| m.len() > 0);
        let mut command = Command::new("curl");
        command.args(["--fail", "--location", "--silent", "--show-error", "--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "60", "--retry", "2"]);
        if url.starts_with("https://") {
            command.args(["--proto", "=https", "--proto-redir", "=https"]);
        } else {
            command.args(["--proto", "=http", "--max-redirs", "0"]);
        }
        if resuming {
            command.args(["--continue-at", "-"]);
        }
        command.arg("--output").arg(part).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| {
            let code = if e.kind() == std::io::ErrorKind::NotFound { Code::DownloaderMissing } else { Code::SourceFailed };
            ProvisionError::new(code, format!("cannot run curl for {url}: {e}"))
        })?;
        let mut stderr = child.stderr.take();
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(stream) = stderr.as_mut() {
                let _ = stream.read_to_string(&mut text);
            }
            text
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if cancel.is_cancelled() => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return Err(ProvisionError::cancelled());
                }
                Ok(None) => {
                    progress(fs::metadata(part).map_or(0, |m| m.len()));
                    std::thread::sleep(POLL);
                }
                Err(e) => return Err(ProvisionError::new(Code::SourceFailed, format!("waiting for curl: {e}"))),
            }
        };
        let message = reader.join().unwrap_or_default();
        let code = status.code();
        progress(fs::metadata(part).map_or(0, |m| m.len()));
        let cannot_resume = code == Some(33) || (code == Some(22) && message.contains("416"));
        if resuming && cannot_resume && attempt == 0 {
            fs::remove_file(part).map_err(|e| ProvisionError::io(part, e))?;
            continue;
        }
        let kind = match code {
            Some(0) => return Ok(()),
            Some(6 | 7 | 28 | 35 | 52 | 55 | 56) => Code::SourceUnreachable,
            Some(23) => Code::InstallIoFailed,
            _ => Code::SourceFailed,
        };
        let exit = code.map_or_else(|| "killed".to_owned(), |c| format!("curl exit {c}"));
        return Err(ProvisionError::new(kind, format!("{url}: {} ({exit})", message.trim())));
    }
    Err(ProvisionError::new(Code::SourceFailed, format!("{url}: the server cannot resume and restarting failed")))
}

/// sha256 of a file, cancellable, reporting bytes hashed.
pub fn hash(path: &Path, cancel: &CancelToken, progress: &mut dyn FnMut(u64)) -> Result<String, ProvisionError> {
    let mut file = File::open(path).map_err(|e| ProvisionError::io(path, e))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut done = 0u64;
    loop {
        if cancel.is_cancelled() {
            return Err(ProvisionError::cancelled());
        }
        let n = file.read(&mut buffer).map_err(|e| ProvisionError::io(path, e))?;
        if n == 0 {
            return Ok(hex(&hasher.finalize()));
        }
        hasher.update(&buffer[..n]);
        done += n as u64;
        progress(done);
    }
}
