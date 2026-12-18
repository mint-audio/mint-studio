//! Debug-build smoke test: `MINT_STUDIO_SMOKE=<audio file>` prepares the file, loads it on deck 1 and plays it on the real device, logging what happened to `MINT_STUDIO_SMOKE_LOG`.
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::engine_host::Status;
use crate::{prep, AppState};

const SEQ: u64 = 900_000;

pub struct Observer {
    log: Mutex<std::fs::File>,
    ready: AtomicU64,
    position: AtomicU64,
    last_state_log: Mutex<Option<Instant>>,
}

static OBSERVER: OnceLock<Option<Arc<Observer>>> = OnceLock::new();

fn enabled() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    if !cfg!(debug_assertions) {
        return None;
    }
    Some((crate::env_path("MINT_STUDIO_SMOKE")?, crate::env_path("MINT_STUDIO_SMOKE_LOG")?))
}

pub fn observer() -> Option<Arc<Observer>> {
    OBSERVER
        .get_or_init(|| {
            let (_, log) = enabled()?;
            let file = std::fs::File::create(log).ok()?;
            Some(Arc::new(Observer { log: Mutex::new(file), ready: AtomicU64::new(0), position: AtomicU64::new(0), last_state_log: Mutex::new(None) }))
        })
        .clone()
}

impl Observer {
    fn line(&self, text: &str) {
        let mut file = self.log.lock().expect("smoke log");
        let _ = writeln!(file, "{text}");
        let _ = file.flush();
    }

    pub fn events(&self, events: &[Value]) {
        for event in events {
            match event["event"].as_str().unwrap_or_default() {
                "deck.ready" => {
                    self.ready.store(1, Ordering::SeqCst);
                    self.line(&event.to_string());
                }
                "deck.state" => {
                    self.position.store(event["position_frame"].as_u64().unwrap_or(0), Ordering::SeqCst);
                    let mut last = self.last_state_log.lock().expect("smoke clock");
                    if event["playing"] == true && last.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                        *last = Some(Instant::now());
                        self.line(&format!("deck.state deck={} playing position_frame={} beat={:.2}", event["deck"], event["position_frame"], event["beat"].as_f64().unwrap_or(0.0)));
                    }
                }
                "ack" | "error" | "hello" | "deck.loaded" | "xrun" | "device.lost" => self.line(&event.to_string()),
                _ => {}
            }
        }
    }
}

pub fn start(app: &AppHandle) {
    let (Some((wav, _)), Some(observer)) = (enabled(), observer()) else { return };
    let app = app.clone();
    let _ = std::thread::Builder::new().name("mint-smoke".into()).spawn(move || run(&app, &wav, &observer));
}

fn run(app: &AppHandle, wav: &std::path::Path, log: &Observer) {
    let state = app.state::<AppState>();
    let until = Instant::now() + Duration::from_secs(20);
    let stream = loop {
        match state.engine.lock().expect("engine lock").as_ref().map(|e| e.status()) {
            Some(Status::Connected { stream }) => break stream,
            Some(Status::Unavailable { reason }) if Instant::now() > until => return log.line(&format!("SMOKE FAILED: engine unavailable: {reason}")),
            _ if Instant::now() > until => return log.line("SMOKE FAILED: engine never opened"),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    log.line(&format!("SMOKE engine stream: {stream}"));
    let started = Instant::now();
    let services = prep::Services { analysis: &state.analysis, splitter: &state.splitter, library: state.library.as_ref() };
    let request = prep::Request { job_id: "smoke", input: wav, track: None, model_id: prep::DEFAULT_MODEL };
    let prepared = match prep::prepare(&services, &request, &Default::default(), &mut |event| log.line(&format!("prep {event}"))) {
        Ok(prepared) => prepared,
        Err(e) => return log.line(&format!("SMOKE FAILED: prep {}: {}", e.code, e.message)),
    };
    log.line(&format!(
        "SMOKE prep ok in {:.2}s cached={} provider={} device={} bpm={:?} beats={} trust={:?}",
        started.elapsed().as_secs_f64(),
        prepared.cached,
        prepared.provider,
        prepared.device,
        prepared.analysis.bpm,
        prepared.beat_grid.as_ref().map_or(0, |g| g.beats.len()),
        prepared.grid_trust
    ));
    let send = |seq: u64, body: Value| {
        let mut command = json!({"v": 1, "seq": SEQ + seq, "client": "ui"});
        command.as_object_mut().expect("object").extend(body.as_object().expect("object").clone());
        let _ = state.engine.lock().expect("engine lock").as_ref().map(|e| e.send(command.to_string()));
    };
    let mut load = json!({"cmd": "deck.load", "deck": 1, "track": {"plugin_id": "smoke", "track_id": "smoke"}, "stems": {"track_hash": prepared.track_hash, "model_id": prepared.model_id}, "prepare": true});
    if let Some(grid) = &prepared.beat_grid {
        load["beat_grid"] = json!(grid);
    }
    send(1, load);
    let until = Instant::now() + Duration::from_secs(20);
    while log.ready.load(Ordering::SeqCst) == 0 {
        if Instant::now() > until {
            return log.line("SMOKE FAILED: deck 1 never became ready");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    send(2, json!({"cmd": "deck.play", "deck": 1}));
    std::thread::sleep(Duration::from_secs(6));
    let position = log.position.load(Ordering::SeqCst);
    log.line(&format!("SMOKE {} position_frame={position}", if position > 44_100 * 3 { "PLAYED" } else { "FAILED: the playhead did not advance" }));
}
