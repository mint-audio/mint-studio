//! Automix: plans an arrangement from prepared tracks, compiles it to engine commands and feeds them to the engine in a rolling window.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use mint_studio_automix::{compile, plan, validate, Arrangement, At, CompileOptions, Diagnostic, Error, Playback, Request, Severity};
use mint_studio_engine::protocol::Event;
use mint_studio_engine::Engine;
use serde::Serialize;
use serde_json::{json, Value};

use crate::engine_host::Pump;

/// docs/automix.md: the engine's scheduler holds 256; the sender keeps at most 128 pending.
const WINDOW: usize = 128;

#[derive(Debug, Serialize)]
pub struct AutomixError {
    pub code: &'static str,
    pub message: String,
    pub diagnostics: Vec<Diagnostic>,
}

impl From<Error> for AutomixError {
    fn from(error: Error) -> Self {
        let (code, diagnostics) = match &error {
            Error::Request(_) => ("invalid_request", Vec::new()),
            Error::Base(_) => ("invalid_base", Vec::new()),
            Error::NoUsableTrack => ("no_usable_track", Vec::new()),
            Error::LockedStemsNotReady(_) => ("locked_stems_not_ready", Vec::new()),
            Error::Preview(_) => ("invalid_preview", Vec::new()),
            Error::Options(_) => ("invalid_options", Vec::new()),
            Error::Unplayable(d) => ("unplayable", d.clone()),
        };
        AutomixError { code, message: error.to_string(), diagnostics }
    }
}

/// What the plan view shows: the arrangement (it carries its diagnostics) and what it would take to play it.
pub fn plan_request(request: Value) -> Result<Value, AutomixError> {
    let request: Request = serde_json::from_value(request).map_err(|e| AutomixError { code: "invalid_request", message: e.to_string(), diagnostics: Vec::new() })?;
    let arrangement = plan(&request)?;
    Ok(serde_json::to_value(&arrangement).expect("an arrangement serializes"))
}

/// Diagnostics of an arrangement the user edited, without planning again.
pub fn check(arrangement: Value, tracks: Value, sample_rate: u32) -> Result<Vec<Diagnostic>, AutomixError> {
    let (arrangement, tracks) = parse_set(arrangement, tracks)?;
    Ok(validate(&arrangement, &tracks, &CompileOptions::new(sample_rate, Playback::Live)))
}

fn parse_set(arrangement: Value, tracks: Value) -> Result<(Arrangement, Vec<mint_studio_automix::Track>), AutomixError> {
    let bad = |e: serde_json::Error| AutomixError { code: "invalid_request", message: e.to_string(), diagnostics: Vec::new() };
    Ok((serde_json::from_value(arrangement).map_err(bad)?, serde_json::from_value(tracks).map_err(bad)?))
}

struct Queued {
    at: Option<At>,
    text: String,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Queued>,
    /// `(deck, beat)` of scheduled commands the engine holds and has not yet fired.
    pending: Vec<(u8, f64)>,
    total: usize,
    sent: usize,
    active: bool,
}

/// Shared between the Tauri commands and the engine thread's pump.
#[derive(Clone, Default)]
pub struct Automix(Arc<Mutex<State>>);

impl Automix {
    pub fn pump(&self) -> Box<dyn Pump> {
        Box::new(self.clone())
    }

    /// Compiles the arrangement for live playback and queues its commands; the pump sends them as room allows.
    pub fn apply(&self, arrangement: Value, tracks: Value, sample_rate: u32, load_lead_ms: Option<f64>) -> Result<Value, AutomixError> {
        let (arrangement, tracks) = parse_set(arrangement, tracks)?;
        let mut options = CompileOptions::new(sample_rate, Playback::Live);
        if let Some(lead) = load_lead_ms {
            options.load_lead_ms = lead;
        }
        let commands = compile(&arrangement, &tracks, &options)?;
        let diagnostics: Vec<&Diagnostic> = arrangement.diagnostics.iter().filter(|d| d.severity != Severity::Error).collect();
        let queue: VecDeque<Queued> = commands.iter().zip(1u64..).map(|(c, seq)| Queued { at: c.at, text: serde_json::to_string(&c.wire(seq)).expect("a command serializes") }).collect();
        let total = queue.len();
        *self.0.lock().expect("automix state") = State { queue, total, active: true, ..State::default() };
        Ok(json!({"commands": total, "warnings": diagnostics}))
    }

    pub fn stop(&self) {
        let mut state = self.0.lock().expect("automix state");
        state.queue.clear();
        state.active = false;
    }

    pub fn status(&self) -> Value {
        let state = self.0.lock().expect("automix state");
        json!({"active": state.active, "total": state.total, "sent": state.sent, "waiting": state.queue.len(), "pending": state.pending.len()})
    }
}

impl Pump for Automix {
    fn before(&mut self, engine: &mut Engine) {
        let mut state = self.0.lock().expect("automix state");
        while state.pending.len() < WINDOW {
            let Some(next) = state.queue.pop_front() else { break };
            if let Some(At::Beat { deck, beat }) = next.at {
                state.pending.push((deck, beat));
            }
            engine.handle_text(&next.text);
            state.sent += 1;
        }
        if state.queue.is_empty() && state.pending.is_empty() {
            state.active = false;
        }
    }

    fn after(&mut self, events: &[Event]) {
        let mut state = self.0.lock().expect("automix state");
        if state.pending.is_empty() {
            return;
        }
        for event in events {
            let Ok(value) = serde_json::to_value(event) else { continue };
            if value["event"] != "deck.state" {
                continue;
            }
            let (deck, beat) = (value["deck"].as_u64().unwrap_or(0) as u8, value["beat"].as_f64().unwrap_or(0.0));
            let loaded = value["loaded"].as_bool().unwrap_or(false);
            state.pending.retain(|&(d, b)| d != deck || (loaded && beat < b));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, bpm: f64) -> Value {
        let beats: Vec<f64> = (0..400).map(|i| i as f64 * 60.0 / bpm).collect();
        json!({
            "track": {"plugin_id": "p", "track_id": id}, "track_hash": "a".repeat(64), "duration_seconds": 200.0,
            "bpm": bpm, "beats": beats, "downbeat_index": 0, "beats_per_bar": 4, "key": null, "energy": 0.5,
            "stems": {"state": "ready", "model_id": "htdemucs"}, "sections": []
        })
    }

    fn request() -> Value {
        json!({
            "schema_version": 1, "seed": 7,
            "options": {"vibe": "smooth", "bold": "subtle", "stay": "medium", "lead": true, "max_decks": 2},
            "tracks": [track("a", 124.0), track("b", 126.0), track("c", 125.0)]
        })
    }

    #[test]
    fn plans_and_compiles_prepared_tracks() {
        let request = request();
        let arrangement = plan_request(request.clone()).unwrap();
        assert!(arrangement["songs"].as_array().unwrap().len() >= 2);
        let automix = Automix::default();
        let result = automix.apply(arrangement, request["tracks"].clone(), 44_100, None).unwrap();
        assert!(result["commands"].as_u64().unwrap() > 10);
        assert_eq!(automix.status()["active"], true);
    }

    #[test]
    fn refuses_a_request_without_usable_tracks() {
        let mut request = request();
        request["tracks"] = json!([]);
        let error = plan_request(request).unwrap_err();
        assert_eq!(error.code, "no_usable_track");
    }

    #[test]
    fn a_locked_song_survives_a_replan() {
        let request = request();
        let mut arrangement = plan_request(request.clone()).unwrap();
        arrangement["songs"][0]["locked"] = json!(true);
        arrangement["songs"][0]["origin"] = json!("user");
        let locked_id = arrangement["songs"][0]["id"].clone();
        let mut replan = request;
        replan["base"] = arrangement;
        replan["seed"] = json!(8);
        let next = plan_request(replan).unwrap();
        assert!(next["songs"].as_array().unwrap().iter().any(|s| s["id"] == locked_id && s["locked"] == true));
    }
}
