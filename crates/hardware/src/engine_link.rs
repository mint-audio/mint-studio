//! Connects the hardware side to a `mint_studio_engine::Engine`.
//!
//! The engine is driven from one thread through `&mut`, so the hardware thread cannot call it. Instead
//! [`link`] returns an [`EngineBridge`] (a [`ControlSink`] and [`StateSource`] that can move to the
//! hardware thread) and an [`EngineEnd`] that the thread owning the engine pumps: it applies what the
//! bridge queued as `control.set` / `state.subscribe` / `state.unsubscribe` commands and turns the
//! engine's `control.changed` events back into [`StateChange`]s for the hardware thread.

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};

use mint_studio_engine::protocol::{Event, EventBody};
use mint_studio_engine::Engine;
use serde_json::json;

use crate::sink::{ControlSink, Rejection, StateChange, StateSource};
use crate::value::ControlValue;

const SENT_MEMORY: usize = 1024;

/// The client name the hardware layer uses in commands.
pub const CLIENT: &str = "hardware";

enum Request {
    Set { path: String, value: ControlValue },
    Subscribe { id: String, paths: Vec<String>, rate_hz: u32 },
    Unsubscribe { id: String },
}

/// The hardware thread's handle on the engine's control API; clones share one queue, so one clone can be
/// the runtime's sink and another its state source.
#[derive(Clone)]
pub struct EngineBridge {
    requests: Sender<Request>,
}

/// The engine thread's end of the bridge.
pub struct EngineEnd {
    requests: Receiver<Request>,
    seq: u64,
    /// What the last commands were, by `seq`, to name what an `error` event refers to.
    sent: VecDeque<(u64, String)>,
}

pub fn link() -> (EngineBridge, EngineEnd) {
    let (requests, rx) = channel();
    (EngineBridge { requests }, EngineEnd { requests: rx, seq: 0, sent: VecDeque::new() })
}

impl ControlSink for EngineBridge {
    fn control_set(&mut self, path: &str, value: ControlValue) {
        let _ = self.requests.send(Request::Set { path: path.to_string(), value });
    }
}

impl StateSource for EngineBridge {
    fn subscribe(&mut self, id: &str, paths: &[String], rate_hz: u32) {
        let _ = self.requests.send(Request::Subscribe { id: id.to_string(), paths: paths.to_vec(), rate_hz });
    }

    fn unsubscribe(&mut self, id: &str) {
        let _ = self.requests.send(Request::Unsubscribe { id: id.to_string() });
    }
}

impl EngineEnd {
    /// Hands every queued request to `engine`, in order. Call it before polling the engine.
    pub fn apply(&mut self, engine: &mut Engine) {
        while let Ok(request) = self.requests.try_recv() {
            self.seq += 1;
            let what = match &request {
                Request::Set { path, .. } => format!("control.set {path}"),
                Request::Subscribe { id, .. } => format!("state.subscribe {id}"),
                Request::Unsubscribe { id } => format!("state.unsubscribe {id}"),
            };
            self.sent.push_back((self.seq, what));
            if self.sent.len() > SENT_MEMORY {
                self.sent.pop_front();
            }
            let body = match request {
                Request::Set { path, value } => json!({"cmd": "control.set", "path": path, "value": value.to_json()}),
                Request::Subscribe { id, paths, rate_hz } => json!({"cmd": "state.subscribe", "id": id, "paths": paths, "rate_hz": rate_hz}),
                Request::Unsubscribe { id } => json!({"cmd": "state.unsubscribe", "id": id}),
            };
            let mut command = json!({"v": 1, "seq": self.seq, "client": CLIENT});
            command.as_object_mut().expect("a json object").extend(body.as_object().expect("a json object").clone());
            engine.handle_text(&command.to_string());
        }
    }
}

impl EngineEnd {
    /// The `error` events that answer commands this bridge sent. Relative writes are never retried, so
    /// the host forwards each one to the hardware thread (`Command::Rejected`) to tell the user.
    pub fn rejections(&self, events: &[Event]) -> Vec<Rejection> {
        events
            .iter()
            .filter_map(|event| {
                let EventBody::Error { seq: Some(seq), client: Some(client), code, message, .. } = &event.body else { return None };
                if serde_json::to_value(client).ok()?.as_str() != Some(CLIENT) {
                    return None;
                }
                let request = self.sent.iter().rev().find(|(s, _)| s == seq).map_or_else(|| format!("seq {seq}"), |(_, what)| what.clone());
                Some(Rejection { request, code: serde_json::to_value(code).ok()?.as_str()?.to_string(), message: message.as_str().to_string() })
            })
            .collect()
    }
}

/// The `control.changed` events among `events`, as the hardware thread consumes them.
pub fn state_changes(events: &[Event]) -> Vec<StateChange> {
    events
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::ControlChanged { subscription, snapshot, changes } => Some(StateChange {
                subscription: subscription.as_str().to_string(),
                snapshot: *snapshot,
                changes: changes
                    .iter()
                    .filter_map(|c| ControlValue::from_json(&serde_json::to_value(&c.value).ok()?).map(|v| (c.path.as_str().to_string(), v)))
                    .collect(),
            }),
            _ => None,
        })
        .collect()
}
