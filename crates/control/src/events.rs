//! Events the control channel streams to subscribers, with the contract's rate limits.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A subscribable event group (`subscribe {events}`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Workspace,
    Jobs,
    Library,
    Decks,
    Clock,
    Grid,
}

/// One event: `workspace.changed`, `job.progress`, `job.done`, `library.changed` or an engine event name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChannelEvent {
    pub event: String,
    pub payload: Value,
}

impl ChannelEvent {
    pub fn new(event: impl Into<String>, payload: Value) -> Self {
        ChannelEvent { event: event.into(), payload }
    }

    /// The group the event belongs to, by its name.
    pub fn kind(&self) -> Option<EventKind> {
        match self.event.split('.').next()? {
            "workspace" => Some(EventKind::Workspace),
            "job" => Some(EventKind::Jobs),
            "library" => Some(EventKind::Library),
            "deck" => Some(EventKind::Decks),
            "clock" => Some(EventKind::Clock),
            "clip" => Some(EventKind::Grid),
            _ => None,
        }
    }

    /// Rate-limited events and their throttle key: `job.progress` per job, `deck.state` per deck and
    /// `clock.state`, each at most 4 a second.
    fn throttle_key(&self) -> Option<String> {
        match self.event.as_str() {
            "job.progress" => Some(format!("job.progress/{}", self.payload["job"])),
            "deck.state" => Some(format!("deck.state/{}", self.payload["deck"])),
            "clock.state" => Some("clock.state".to_owned()),
            _ => None,
        }
    }
}

const THROTTLE: Duration = Duration::from_millis(250);

struct Subscriber {
    kinds: Vec<EventKind>,
    tx: Sender<ChannelEvent>,
}

#[derive(Default)]
struct BusState {
    next: u64,
    subscribers: HashMap<u64, Subscriber>,
    last_sent: HashMap<String, Instant>,
}

/// Fan-out of events to subscriptions.
#[derive(Clone, Default)]
pub(crate) struct Bus {
    state: Arc<Mutex<BusState>>,
}

impl Bus {
    pub fn subscribe(&self, kinds: &[EventKind]) -> Subscription {
        let (tx, rx) = mpsc::channel();
        let mut state = self.state.lock().expect("bus lock");
        state.next += 1;
        let id = state.next;
        state.subscribers.insert(id, Subscriber { kinds: kinds.to_vec(), tx });
        Subscription { id, rx: Mutex::new(rx), bus: self.clone() }
    }

    /// Sends `event` to every subscriber of its group; a throttled event within 250 ms of the last one of its
    /// key is dropped; `job.done` is never throttled and resets its job's progress throttle. Answers whether the
    /// event went out (false when it has no group or was dropped by the throttle), so a caller can send it again.
    pub fn publish(&self, event: ChannelEvent) -> bool {
        let Some(kind) = event.kind() else { return false };
        let mut state = self.state.lock().expect("bus lock");
        if let Some(key) = event.throttle_key() {
            let now = Instant::now();
            if state.last_sent.get(&key).is_some_and(|last| now.duration_since(*last) < THROTTLE) {
                return false;
            }
            state.last_sent.insert(key, now);
        }
        if event.event == "job.done" {
            let key = format!("job.progress/{}", event.payload["job"]);
            state.last_sent.remove(&key);
        }
        state.subscribers.retain(|_, s| !s.kinds.contains(&kind) || s.tx.send(event.clone()).is_ok());
        true
    }
}

/// A live subscription; dropping it unsubscribes.
pub struct Subscription {
    id: u64,
    rx: Mutex<Receiver<ChannelEvent>>,
    bus: Bus,
}

impl Subscription {
    /// Replaces the subscribed groups; `[]` receives nothing.
    pub fn set(&self, kinds: &[EventKind]) {
        if let Some(s) = self.bus.state.lock().expect("bus lock").subscribers.get_mut(&self.id) {
            s.kinds = kinds.to_vec();
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<ChannelEvent, RecvTimeoutError> {
        self.rx.lock().expect("subscription lock").recv_timeout(timeout)
    }

    pub fn try_recv(&self) -> Option<ChannelEvent> {
        self.rx.lock().expect("subscription lock").try_recv().ok()
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Ok(mut state) = self.bus.state.lock() {
            state.subscribers.remove(&self.id);
        }
    }
}
