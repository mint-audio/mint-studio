//! Automix: plans an arrangement from prepared tracks, compiles it to engine commands and feeds them to the engine in a rolling window.
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use mint_studio_automix::{compile, plan, validate, Arrangement, At, CompileOptions, Diagnostic, Error, Playback, Request, ScheduledCommand, Severity};
use mint_studio_engine::protocol::{Event, EventBody};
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

pub fn parse_set(arrangement: Value, tracks: Value) -> Result<(Arrangement, Vec<mint_studio_automix::Track>), AutomixError> {
    Ok((parse_arrangement(arrangement)?, parse_tracks(tracks)?))
}

fn bad_request(e: serde_json::Error) -> AutomixError {
    AutomixError { code: "invalid_request", message: e.to_string(), diagnostics: Vec::new() }
}

pub fn parse_arrangement(arrangement: Value) -> Result<Arrangement, AutomixError> {
    serde_json::from_value(arrangement).map_err(bad_request)
}

fn parse_tracks(tracks: Value) -> Result<Vec<mint_studio_automix::Track>, AutomixError> {
    serde_json::from_value(tracks).map_err(bad_request)
}

struct Queued {
    at: Option<At>,
    text: String,
}

/// Seqs of automix-client commands start here, far from the webview's and the shell's own, so answers never cross.
const SEQ_BASE: u64 = 1 << 41;

/// One compiled run for the sender, with what to send when it has played out (`on_finish`) or is stopped early
/// (`on_stop`, after its scheduled commands are withdrawn).
#[derive(Default)]
pub struct Run {
    pub commands: Vec<ScheduledCommand>,
    pub on_finish: Vec<Value>,
    pub on_stop: Vec<Value>,
    /// The engine `tag` every scheduled command carries instead of the compiled one, and that `stop` withdraws; `None`
    /// keeps the compiled tags and withdraws by client.
    pub tag: Option<String>,
}

struct State {
    queue: VecDeque<Queued>,
    /// `(deck, beat)` of scheduled commands the engine holds and has not yet fired.
    pending: Vec<(u8, f64)>,
    total: usize,
    sent: usize,
    active: bool,
    seq: u64,
    /// Unscheduled commands for the next pump turn.
    outbox: Vec<String>,
    on_finish: Vec<Value>,
    on_stop: Vec<Value>,
    /// The last run's `tag`.
    tag: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State { queue: VecDeque::new(), pending: Vec::new(), total: 0, sent: 0, active: false, seq: SEQ_BASE, outbox: Vec::new(), on_finish: Vec::new(), on_stop: Vec::new(), tag: None }
    }
}

impl State {
    fn envelope(&mut self, mut command: Value) -> String {
        self.seq += 1;
        command["v"] = json!(1);
        command["seq"] = json!(self.seq);
        command["client"] = json!("automix");
        command.to_string()
    }
}

/// Shared between the Tauri commands and the engine thread's pump.
#[derive(Clone, Default)]
pub struct Automix(Arc<Mutex<State>>);

impl Automix {
    pub fn pump(&self) -> Box<dyn Pump> {
        Box::new(self.clone())
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Compiles the arrangement for live playback and queues its commands; the pump sends them as room allows.
    /// `mix_files` holds the decoded file of each full-mix song (docs/automix.md, Full-mix songs).
    pub fn apply(&self, arrangement: Arrangement, tracks: Value, mix_files: BTreeMap<String, String>, sample_rate: u32, load_lead_ms: Option<f64>) -> Result<Value, AutomixError> {
        let (arrangement, tracks) = (arrangement, parse_tracks(tracks)?);
        let mut options = CompileOptions { mix_files, ..CompileOptions::new(sample_rate, Playback::Live) };
        if let Some(lead) = load_lead_ms {
            options.load_lead_ms = lead;
        }
        let commands = compile(&arrangement, &tracks, &options)?;
        let diagnostics: Vec<&Diagnostic> = arrangement.diagnostics.iter().filter(|d| d.severity != Severity::Error).collect();
        let total = self.play(Run { commands, ..Run::default() });
        Ok(json!({"commands": total, "warnings": diagnostics}))
    }

    /// Replaces whatever was queued with `run` (a run still playing should be stopped first); answers its command count.
    pub fn play(&self, run: Run) -> usize {
        let mut state = self.state();
        let first = state.seq + 1;
        let queue: VecDeque<Queued> = run
            .commands
            .into_iter()
            .zip(first..)
            .map(|(mut c, seq)| {
                if c.at.is_some() && run.tag.is_some() {
                    c.tag = run.tag.clone();
                }
                Queued { at: c.at, text: serde_json::to_string(&c.wire(seq)).expect("a command serializes") }
            })
            .collect();
        let total = queue.len();
        state.seq += total as u64;
        state.queue = queue;
        state.pending.clear();
        state.total = total;
        state.sent = 0;
        state.active = true;
        state.on_finish = run.on_finish;
        state.on_stop = run.on_stop;
        state.tag = run.tag;
        total
    }

    /// Stops sending, withdraws what the engine still holds of the run (`schedule.cancel` by its tag, else everything
    /// from automix), then sends the run's `on_stop` commands.
    pub fn stop(&self) {
        let mut state = self.state();
        state.queue.clear();
        state.pending.clear();
        let was_active = std::mem::replace(&mut state.active, false);
        let matching = match &state.tag {
            Some(tag) => json!({"tag": tag}),
            None => json!({"client": "automix"}),
        };
        let cancel = state.envelope(json!({"cmd": "schedule.cancel", "match": matching}));
        state.outbox.push(cancel);
        if was_active {
            let restore = std::mem::take(&mut state.on_stop);
            state.on_finish.clear();
            for command in restore {
                let text = state.envelope(command);
                state.outbox.push(text);
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.state().active
    }

    pub fn status(&self) -> Value {
        let state = self.state();
        json!({"active": state.active, "total": state.total, "sent": state.sent, "waiting": state.queue.len(), "pending": state.pending.len()})
    }
}

impl Pump for Automix {
    fn before(&mut self, engine: &mut Engine) {
        let mut state = self.state();
        for text in std::mem::take(&mut state.outbox) {
            engine.handle_text(&text);
        }
        while state.pending.len() < WINDOW {
            let Some(next) = state.queue.pop_front() else { break };
            if let Some(At::Beat { deck, beat }) = next.at {
                state.pending.push((deck, beat));
            }
            engine.handle_text(&next.text);
            state.sent += 1;
        }
        if state.active && state.queue.is_empty() && state.pending.is_empty() {
            state.active = false;
            state.on_stop.clear();
            for command in std::mem::take(&mut state.on_finish) {
                let text = state.envelope(command);
                engine.handle_text(&text);
            }
        }
    }

    fn after(&mut self, events: &[Event]) {
        let mut state = self.state();
        if state.pending.is_empty() {
            return;
        }
        for event in events {
            let EventBody::DeckState { .. } = &event.body else { continue };
            let Ok(value) = serde_json::to_value(event) else { continue };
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
        let result = automix.apply(parse_arrangement(arrangement).unwrap(), request["tracks"].clone(), BTreeMap::new(), 44_100, None).unwrap();
        assert!(result["commands"].as_u64().unwrap() > 10);
        assert_eq!(automix.status()["active"], true);
    }

    #[test]
    fn a_tagged_run_carries_its_tag_and_is_withdrawn_by_it() {
        let request = request();
        let arrangement = plan_request(request.clone()).unwrap();
        let (arrangement, tracks) = parse_set(arrangement, request["tracks"].clone()).unwrap();
        let commands = compile(&arrangement, &tracks, &CompileOptions::new(44_100, Playback::Live)).unwrap();
        let automix = Automix::default();
        automix.play(Run { commands, tag: Some("control.set".into()), ..Run::default() });
        let sent: Vec<Value> = automix.state().queue.iter().map(|q| serde_json::from_str(&q.text).unwrap()).collect();
        assert!(sent.iter().any(|c| c.get("at").is_some()), "the run schedules commands");
        for command in &sent {
            let expected = if command.get("at").is_some() { json!("control.set") } else { Value::Null };
            assert_eq!(command.get("tag").cloned().unwrap_or(Value::Null), expected, "{command}");
        }
        automix.stop();
        let cancel: Value = serde_json::from_str(&automix.state().outbox[0]).unwrap();
        assert_eq!((&cancel["cmd"], &cancel["match"]), (&json!("schedule.cancel"), &json!({"tag": "control.set"})));

        automix.play(Run::default());
        automix.stop();
        let cancel: Value = serde_json::from_str(automix.state().outbox.last().unwrap()).unwrap();
        assert_eq!(cancel["match"], json!({"client": "automix"}), "an untagged run is withdrawn by client");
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
