//! The live engine as the shell itself drives it (`docs/engine-protocol.md`): commands the shell sends on its own (the
//! control executor, transition previews, set playback), each answered by its `seq`, and a mirror of what the engine's
//! events report (decks, cues, grids, clock, mixer controls, pads, recording) for undo snapshots, previews and
//! `app.inspect`. Everything runs on the engine thread's pump; callers wait on their own threads.
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_engine::protocol::{Event, EventBody};
use mint_studio_engine::Engine;
use serde::Serialize;
use serde_json::{json, Value};

use crate::engine_host::Pump;

/// Seqs of the commands the shell sends as client `ui` start here, far above the webview's own counter, so neither side
/// takes the other's `ack` (the webview matches answers by `seq`).
pub const SHELL_SEQ_BASE: u64 = 1 << 40;
/// An engine command without `ack` in this long is a `timeout` (docs/control.md).
pub const ACK_TIMEOUT: Duration = Duration::from_secs(2);
/// The shell's own control subscription (client `automix`, so its id never meets one of the webview's).
const SUBSCRIPTION: &str = "shell.live";
const WATCHED: [&str; 7] = ["deck.*.fader", "deck.*.pfl", "deck.*.xfade", "deck.*.stem.*.gain", "mixer.crossfader", "mixer.master.gain", "grid.quantize"];

/// An engine refusal, with the protocol's error code.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EngineFailure {
    pub code: String,
    pub message: String,
}

impl EngineFailure {
    fn new(code: &str, message: impl Into<String>) -> Self {
        EngineFailure { code: code.to_owned(), message: message.into() }
    }

    pub fn is_timeout(&self) -> bool {
        self.code == "timeout"
    }
}

/// What a waiting command ends on.
#[derive(Clone, Debug, PartialEq)]
enum Until {
    /// `ack` (or `schedule.cancelled`).
    Ack,
    /// `deck.loaded` with the command's `seq`.
    Loaded,
    /// `export.done` of this export id.
    Exported(String),
}

struct Waiter {
    until: Until,
    answer: Sender<Result<Value, EngineFailure>>,
    progress: Option<Box<dyn Fn(f64) + Send>>,
}

/// One deck as the engine last reported it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct DeckLive {
    /// The last `deck.state`.
    pub state: Value,
    /// The last `deck.loaded`, cleared by an eject.
    pub loaded: Option<Value>,
    /// The last `deck.cues.changed`.
    pub cues: Option<Value>,
    /// The deck's whole beat grid: the one its load carried, then each `deck.beatgrid.changed`.
    pub grid: Option<Value>,
}

impl DeckLive {
    pub fn is_loaded(&self) -> bool {
        self.state["loaded"].as_bool().unwrap_or(self.loaded.is_some())
    }

    pub fn is_playing(&self) -> bool {
        self.state["playing"].as_bool().unwrap_or(false)
    }

    pub fn track_hash(&self) -> Option<&str> {
        self.loaded.as_ref()?.get("track_hash")?.as_str()
    }
}

/// What the shell knows of the live engine.
#[derive(Clone, Debug, Default, Serialize)]
pub struct LiveState {
    pub decks: BTreeMap<u8, DeckLive>,
    /// Control values of the shell's subscription (`deck.N.fader`, `deck.N.pfl`, stem gains, crossfader, master gain…).
    pub controls: BTreeMap<String, Value>,
    pub clock: Option<Value>,
    /// Non-empty pads by `(row, column)`.
    pub pads: BTreeMap<(u8, u8), Value>,
    /// The clip file each pad was loaded with (from the `clip.load`s sent), by `(row, column)`.
    pub pad_clips: BTreeMap<(u8, u8), String>,
    pub record: Option<Value>,
    /// The engine's latest whole `output.state`.
    pub output: Option<Value>,
    pub load_lead_ms: Option<f64>,
    pub sample_rate: Option<u32>,
}

impl LiveState {
    pub fn deck(&self, deck: u8) -> DeckLive {
        self.decks.get(&deck).cloned().unwrap_or_default()
    }

    pub fn control_f64(&self, path: &str, default: f64) -> f64 {
        self.controls.get(path).and_then(Value::as_f64).unwrap_or(default)
    }

    pub fn control_bool(&self, path: &str) -> bool {
        self.controls.get(path).and_then(Value::as_bool).unwrap_or(false)
    }

    /// The `app.inspect` `output` part (schemas/control-inspect.schema.json) from the latest `output.state`, null before one.
    pub fn output_part(&self) -> Value {
        let Some(output) = &self.output else { return Value::Null };
        json!({
            "mode": output["mode"], "host": output["host"], "master": output["master"], "cue": output["cue"],
            "sample_rate": output["sample_rate"], "granted_frames": output["granted_frames"], "reported_latency_ms": output["reported_latency_ms"],
        })
    }

    /// The master clock's deck, if one is.
    pub fn master_deck(&self) -> Option<u8> {
        self.clock.as_ref()?.get("master_deck")?.as_u64().map(|d| d as u8)
    }

    /// Whether a deck playing now reaches the master output: fader and master gain open, and the crossfader not cutting
    /// its side.
    pub fn on_air(&self, deck: u8) -> bool {
        let fader = self.control_f64(&format!("deck.{deck}.fader"), 1.0);
        let master = self.control_f64("mixer.master.gain", 1.0);
        let crossfader = self.control_f64("mixer.crossfader", 0.0);
        let cut = match self.controls.get(&format!("deck.{deck}.xfade")).and_then(Value::as_str) {
            Some("a") => crossfader >= 1.0,
            Some("b") => crossfader <= -1.0,
            _ => false,
        };
        self.deck(deck).is_playing() && fader > 0.0 && master > 0.0 && !cut
    }

    fn apply(&mut self, event: &Value) {
        let deck = event["deck"].as_u64().map(|d| d as u8);
        match event["event"].as_str().unwrap_or_default() {
            "hello" => self.sample_rate = event["sample_rate"].as_u64().map(|r| r as u32),
            "output.state" => {
                self.output = Some(event.clone());
                self.load_lead_ms = event["load_lead_ms"].as_f64();
                self.sample_rate = event["sample_rate"].as_u64().map(|r| r as u32).or(self.sample_rate);
            }
            "deck.state" => {
                if let Some(deck) = deck {
                    let slot = self.decks.entry(deck).or_default();
                    if event["loaded"] == false {
                        *slot = DeckLive::default();
                    }
                    slot.state = event.clone();
                }
            }
            "deck.loaded" => {
                if let Some(deck) = deck {
                    self.decks.entry(deck).or_default().loaded = Some(event.clone());
                }
            }
            "deck.cues.changed" => {
                if let Some(deck) = deck {
                    self.decks.entry(deck).or_default().cues = Some(event.clone());
                }
            }
            "deck.beatgrid.changed" => {
                if let Some(deck) = deck {
                    self.decks.entry(deck).or_default().grid = Some(event["beat_grid"].clone()).filter(|g| !g.is_null());
                }
            }
            "clock.state" => self.clock = Some(event.clone()),
            "control.changed" if event["subscription"] == SUBSCRIPTION => {
                for change in event["changes"].as_array().into_iter().flatten() {
                    if let Some(path) = change["path"].as_str() {
                        self.controls.insert(path.to_owned(), change["value"].clone());
                    }
                }
            }
            "clip.state" => {
                let key = (event["row"].as_u64().unwrap_or(0) as u8, event["column"].as_u64().unwrap_or(0) as u8);
                if event["state"] == "empty" {
                    self.pads.remove(&key);
                } else {
                    self.pads.insert(key, event.clone());
                }
            }
            "record.progress" => self.record = Some(event.clone()),
            _ => {}
        }
    }
}

#[derive(Default)]
struct Shared {
    outbox: Vec<String>,
    waiters: HashMap<(String, u64), Waiter>,
    /// Beat grids of `deck.load`s sent and not yet loaded, by `(client, seq)`.
    loading: HashMap<(String, u64), (u8, Option<Value>)>,
    state: LiveState,
}

/// The shell's handle on the live engine; cheap to clone.
#[derive(Clone)]
pub struct Live {
    shared: Arc<Mutex<Shared>>,
    seq: Arc<AtomicU64>,
}

impl Default for Live {
    fn default() -> Self {
        Live { shared: Arc::default(), seq: Arc::new(AtomicU64::new(SHELL_SEQ_BASE)) }
    }
}

/// The engine events the mirror and the waiters read; the rest (meters, render-ahead, xruns) never leave the engine thread as JSON.
fn wanted(body: &EventBody) -> bool {
    !matches!(body, EventBody::Meter { .. } | EventBody::RenderAhead { .. } | EventBody::Xrun { .. } | EventBody::Capabilities { .. } | EventBody::FxCatalog { .. } | EventBody::CalibrationResult { .. })
}

impl Live {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The pump the engine thread runs for this handle. A new engine (`engine_reconnect`) starts with a fresh mirror and
    /// the shell's control subscription.
    pub fn pump(&self) -> Box<dyn Pump> {
        let mut shared = self.lock();
        shared.state = LiveState::default();
        let subscribe = json!({"v": 1, "seq": self.next_seq(), "client": "automix", "cmd": "state.subscribe", "id": SUBSCRIPTION, "paths": WATCHED, "rate_hz": 10});
        shared.outbox.push(subscribe.to_string());
        Box::new(LivePump { live: self.clone() })
    }

    pub fn state(&self) -> LiveState {
        self.lock().state.clone()
    }

    pub fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    /// Notes what a command the webview sent loads: a `deck.load`'s grid, known once the deck loads, and the clip file of
    /// a `clip.load` (the engine reports pads without their clips).
    pub fn observe_command(&self, command: &Value) {
        let pad = || Some((command["row"].as_u64()? as u8, command["column"].as_u64()? as u8));
        match command["cmd"].as_str() {
            Some("deck.load") => {
                let (Some(client), Some(seq), Some(deck)) = (command["client"].as_str(), command["seq"].as_u64(), command["deck"].as_u64()) else { return };
                let grid = command.get("beat_grid").cloned().filter(|g| !g.is_null());
                self.lock().loading.insert((client.to_owned(), seq), (deck as u8, grid));
            }
            Some("clip.load") => {
                if let (Some(pad), Some(path)) = (pad(), command["clip"]["path"].as_str()) {
                    self.lock().state.pad_clips.insert(pad, path.to_owned());
                }
            }
            Some("clip.unload") => {
                if let Some(pad) = pad() {
                    self.lock().state.pad_clips.remove(&pad);
                }
            }
            _ => {}
        }
    }

    /// Queues commands that need no answer (their `ack` or `error` still reaches the webview).
    pub fn post(&self, commands: impl IntoIterator<Item = String>) {
        self.lock().outbox.extend(commands);
    }

    /// Sends one command as client `ui` and waits for its `ack` (2 s), or `deck.loaded` for a `deck.load`. `command` is
    /// the body without `v`, `seq` and `client`.
    pub fn request(&self, command: Value) -> Result<Value, EngineFailure> {
        let until = if command["cmd"] == "deck.load" { Until::Loaded } else { Until::Ack };
        let timeout = if until == Until::Loaded { Duration::from_secs(30) } else { ACK_TIMEOUT };
        self.wait(command, until, timeout, None, &|| false)
    }

    /// Sends `export.start` and waits for `export.done`, reporting `export.progress` fractions. `cancelled` is polled;
    /// when it turns true the export is cancelled and this answers `cancelled`.
    pub fn export(&self, command: Value, progress: Box<dyn Fn(f64) + Send>, cancelled: &dyn Fn() -> bool) -> Result<Value, EngineFailure> {
        let id = command["export_id"].as_str().unwrap_or_default().to_owned();
        self.wait(command, Until::Exported(id), Duration::MAX, Some(progress), cancelled)
    }

    fn wait(&self, mut command: Value, until: Until, timeout: Duration, progress: Option<Box<dyn Fn(f64) + Send>>, cancelled: &dyn Fn() -> bool) -> Result<Value, EngineFailure> {
        let seq = self.next_seq();
        command["v"] = json!(1);
        command["seq"] = json!(seq);
        command["client"] = json!("ui");
        let (answer, answered) = channel();
        {
            let mut shared = self.lock();
            if until == Until::Loaded {
                let grid = command.get("beat_grid").cloned().filter(|g| !g.is_null());
                shared.loading.insert(("ui".into(), seq), (command["deck"].as_u64().unwrap_or(0) as u8, grid));
            }
            shared.waiters.insert(("ui".into(), seq), Waiter { until: until.clone(), answer, progress });
            shared.outbox.push(command.to_string());
        }
        let started = Instant::now();
        loop {
            match answered.recv_timeout(Duration::from_millis(100)) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Disconnected) => return Err(EngineFailure::new("internal", "the engine dropped the command")),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Until::Exported(id) = &until {
                if cancelled() {
                    self.post([json!({"v": 1, "seq": self.next_seq(), "client": "ui", "cmd": "export.cancel", "export_id": id}).to_string()]);
                    self.lock().waiters.remove(&("ui".into(), seq));
                    return Err(EngineFailure::new("cancelled", "the export was cancelled"));
                }
            }
            if started.elapsed() >= timeout {
                self.lock().waiters.remove(&("ui".into(), seq));
                return Err(EngineFailure::new("timeout", format!("the engine did not answer {} in {} s", command["cmd"], timeout.as_secs())));
            }
        }
    }

    fn deliver(&self, events: &[Event]) {
        let mut shared = self.lock();
        for event in events.iter().filter(|e| wanted(&e.body)) {
            let Ok(value) = serde_json::to_value(event) else { continue };
            shared.state.apply(&value);
            let key = || Some((value["client"].as_str()?.to_owned(), value["seq"].as_u64()?));
            match value["event"].as_str().unwrap_or_default() {
                "ack" | "schedule.cancelled" => {
                    if let Some(key) = key() {
                        if shared.waiters.get(&key).is_some_and(|w| w.until == Until::Ack) {
                            let waiter = shared.waiters.remove(&key).expect("waiter present");
                            let _ = waiter.answer.send(Ok(value.clone()));
                        }
                    }
                }
                "error" => {
                    let failure = EngineFailure { code: value["code"].as_str().unwrap_or("internal").to_owned(), message: value["message"].as_str().unwrap_or_default().to_owned() };
                    let by_export = value["export_id"].as_str().and_then(|id| shared.waiters.iter().find(|(_, w)| w.until == Until::Exported(id.to_owned())).map(|(k, _)| k.clone()));
                    if let Some(key) = key().or(by_export) {
                        shared.loading.remove(&key);
                        if let Some(waiter) = shared.waiters.remove(&key) {
                            let _ = waiter.answer.send(Err(failure));
                        }
                    }
                }
                "deck.loaded" => {
                    // `deck.loaded` names no client; seqs of the webview, the shell and automix live in apart ranges.
                    let (seq, deck) = (value["seq"].as_u64(), value["deck"].as_u64().map(|d| d as u8));
                    let key = shared.loading.iter().find(|((_, s), (d, _))| Some(*s) == seq && Some(*d) == deck).map(|(k, _)| k.clone());
                    if let Some(key) = key {
                        let (deck, grid) = shared.loading.remove(&key).expect("load present");
                        shared.state.decks.entry(deck).or_default().grid = grid;
                        if let Some(waiter) = shared.waiters.remove(&key) {
                            let _ = waiter.answer.send(Ok(value.clone()));
                        }
                    }
                }
                "export.progress" | "export.done" => {
                    let id = value["export_id"].as_str().unwrap_or_default().to_owned();
                    let key = shared.waiters.iter().find(|(_, w)| w.until == Until::Exported(id.clone())).map(|(k, _)| k.clone());
                    let Some(key) = key else { continue };
                    if value["event"] == "export.done" {
                        let waiter = shared.waiters.remove(&key).expect("waiter present");
                        let _ = waiter.answer.send(Ok(value.clone()));
                    } else if let Some(progress) = shared.waiters.get(&key).and_then(|w| w.progress.as_ref()) {
                        progress(value["fraction"].as_f64().unwrap_or(0.0));
                    }
                }
                _ => {}
            }
        }
    }
}

struct LivePump {
    live: Live,
}

impl Pump for LivePump {
    fn before(&mut self, engine: &mut Engine) {
        let outbox = std::mem::take(&mut self.live.lock().outbox);
        for text in outbox {
            engine.handle_text(&text);
        }
    }

    fn after(&mut self, events: &[Event]) {
        self.live.deliver(events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mirror_follows_decks_cues_grids_and_controls() {
        let mut state = LiveState::default();
        state.apply(&json!({"event": "deck.state", "deck": 1, "loaded": true, "playing": true}));
        state.apply(&json!({"event": "deck.loaded", "deck": 1, "track_hash": "h"}));
        state.apply(&json!({"event": "deck.cues.changed", "deck": 1, "cue_point": {"beat": 0, "ms": 0}, "hot_cues": [{"index": 2, "beat": 8, "ms": 4000}], "saved_loops": []}));
        state.apply(&json!({"event": "deck.beatgrid.changed", "deck": 1, "reason": "shift", "beat_grid": {"bpm": 120}}));
        state.apply(&json!({"event": "control.changed", "subscription": SUBSCRIPTION, "snapshot": true, "changes": [{"path": "deck.1.fader", "value": 0.0}, {"path": "mixer.master.gain", "value": 1.0}]}));
        state.apply(&json!({"event": "control.changed", "subscription": "someone-else", "snapshot": true, "changes": [{"path": "deck.2.fader", "value": 0.5}]}));
        let deck = state.deck(1);
        assert!(deck.is_loaded() && deck.is_playing());
        assert_eq!(deck.track_hash(), Some("h"));
        assert_eq!(deck.cues.unwrap()["hot_cues"][0]["index"], 2);
        assert_eq!(deck.grid.unwrap()["bpm"], 120);
        assert!(!state.on_air(1), "a closed fader keeps a playing deck off air");
        assert!(!state.controls.contains_key("deck.2.fader"));
        state.apply(&json!({"event": "deck.state", "deck": 1, "loaded": false, "playing": false}));
        assert!(state.deck(1).loaded.is_none() && state.deck(1).grid.is_none());
    }

    #[test]
    fn the_inspect_output_part_is_the_latest_output_state() {
        let mut state = LiveState::default();
        assert!(state.output_part().is_null(), "null before the engine reports an output");
        let route = json!({"device_id": "pipewire:default", "name": "Speakers", "channel_pair": 0});
        state.apply(&json!({"event": "output.state", "host": "pipewire", "mode": "shared", "master": route, "cue": null, "sample_rate": 48000,
            "requested_frames": 256, "granted_frames": 256, "reported_latency_ms": 10.7, "measured_round_trip_ms": null, "render_ahead_frames": 4096, "load_lead_ms": 120.0}));
        assert_eq!(state.output_part(), json!({"mode": "shared", "host": "pipewire", "master": route, "cue": null, "sample_rate": 48000, "granted_frames": 256, "reported_latency_ms": 10.7}));
        assert_eq!(state.load_lead_ms, Some(120.0));
        state.apply(&json!({"event": "output.state", "host": null, "mode": "none", "master": null, "cue": null, "sample_rate": 48000,
            "requested_frames": 256, "granted_frames": 256, "reported_latency_ms": 0.0, "measured_round_trip_ms": null, "render_ahead_frames": 4096, "load_lead_ms": null}));
        assert_eq!(state.output_part()["mode"], "none");
        assert!(state.output_part()["host"].is_null());
    }
}
