//! Running the built `mint` against a temp data dir, and generated audio: kick drums at a fixed tempo.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

pub const RATE: u32 = 44_100;

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    /// The single JSON response line of a `--json` run.
    pub fn json(&self) -> Value {
        let line = self.stdout.lines().last().unwrap_or_else(|| panic!("no output; stderr: {}", self.stderr));
        serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"))
    }

    /// The result of a successful `--json` run.
    pub fn result(&self) -> Value {
        let response = self.json();
        assert_eq!(self.code, 0, "{response}\n{}", self.stderr);
        assert_eq!(response["ok"], Value::Bool(true), "{response}");
        response["result"].clone()
    }
}

fn finish(output: Output) -> Run {
    Run { code: output.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&output.stdout).into_owned(), stderr: String::from_utf8_lossy(&output.stderr).into_owned() }
}

pub fn command(data: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mint"));
    command.arg("--data-dir").arg(data).env_remove("MINT_STUDIO_DATA_DIR");
    command
}

/// `mint --data-dir <data> <args>`.
pub fn mint(data: &Path, args: &[&str]) -> Run {
    finish(command(data).args(args).output().expect("mint runs"))
}

/// `mint --json --data-dir <data> <args>`.
pub fn mint_json(data: &Path, args: &[&str]) -> Run {
    finish(command(data).arg("--json").args(args).output().expect("mint runs"))
}

/// `mint` with `stdin` written to it.
pub fn mint_stdin(data: &Path, args: &[&str], stdin: &str) -> Run {
    let mut child = command(data).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("mint runs");
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    finish(child.wait_with_output().unwrap())
}

/// A mono 16-bit WAV of kicks on every beat at `bpm`, `seconds` long, with a quiet tone between them.
pub fn kicks(path: &Path, bpm: f64, seconds: f64, tone_hz: f64) -> PathBuf {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    let beat = 60.0 / bpm;
    let frames = (seconds * f64::from(RATE)) as u64;
    for n in 0..frames {
        let t = n as f64 / f64::from(RATE);
        let since = t % beat;
        let kick = (-since * 30.0).exp() * (2.0 * std::f64::consts::PI * 55.0 * since).sin();
        let tone = 0.1 * (2.0 * std::f64::consts::PI * tone_hz * t).sin();
        writer.write_sample(((kick * 0.8 + tone) * f64::from(i16::MAX)) as i16).unwrap();
    }
    writer.finalize().unwrap();
    path.to_path_buf()
}

/// A folder of three fictional tracks at 120, 124 and 128 BPM.
pub fn music(root: &Path) -> Vec<PathBuf> {
    let dir = root.join("music");
    std::fs::create_dir_all(dir.join("more")).unwrap();
    vec![
        kicks(&dir.join("alpha.wav"), 120.0, 24.0, 220.0),
        kicks(&dir.join("bravo.wav"), 124.0, 24.0, 261.63),
        kicks(&dir.join("more").join("charlie.wav"), 128.0, 24.0, 329.63),
    ]
}

pub fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}
