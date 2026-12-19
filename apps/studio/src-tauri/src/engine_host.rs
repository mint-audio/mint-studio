//! The engine thread: owns the `Engine`, takes protocol commands as JSON text and hands the webview batched events.
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mint_studio_engine::protocol::{Event, EventBody};
use mint_studio_engine::Engine;
use serde::Serialize;
use serde_json::Value;

/// Wake-up period of the engine thread; the engine itself paces `deck.state` (60 Hz) and `meter` (30 Hz).
const TICK: Duration = Duration::from_millis(4);
/// Events reach the webview at most this often, newest `deck.state` per deck and newest `meter` only.
const FLUSH_EVERY: Duration = Duration::from_millis(16);

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Status {
    Connected { stream: Value },
    Unavailable { reason: String },
}

pub enum Outgoing {
    /// Engine events as the protocol serialises them (`engine-event` schema).
    Batch(Vec<Value>),
    Status(Status),
}

pub type Sink = Arc<dyn Fn(Outgoing) + Send + Sync>;

/// Work that must run on the engine thread beside the engine (the hardware bridge, test drivers).
pub trait Pump: Send {
    /// Before the engine is polled: apply queued requests, advance an offline engine.
    fn before(&mut self, _engine: &mut Engine) {}
    /// With what the poll returned.
    fn after(&mut self, _events: &[Event]) {}
}

enum Msg {
    Command(String),
    Stop,
}

/// Keeps what a viewer needs: every event in order, except that a newer `deck.state` replaces an older one of its deck and a newer `meter` replaces an older one.
#[derive(Default)]
pub struct Batcher {
    ordered: Vec<Value>,
    states: BTreeMap<u8, Value>,
    meter: Option<Value>,
}

impl Batcher {
    pub fn push(&mut self, event: &Event) {
        let Ok(value) = serde_json::to_value(event) else { return };
        match &event.body {
            EventBody::DeckState { deck, .. } => {
                self.states.insert(serde_json::to_value(deck).ok().and_then(|d| d.as_u64()).unwrap_or(0) as u8, value);
            }
            EventBody::Meter { .. } => self.meter = Some(value),
            _ => self.ordered.push(value),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ordered.is_empty() && self.states.is_empty() && self.meter.is_none()
    }

    /// Answers to commands should not wait for the next flush.
    pub fn urgent(&self) -> bool {
        !self.ordered.is_empty()
    }

    pub fn take(&mut self) -> Vec<Value> {
        let mut out = std::mem::take(&mut self.ordered);
        out.extend(std::mem::take(&mut self.states).into_values());
        out.extend(self.meter.take());
        out
    }
}

pub struct EngineHost {
    commands: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
    status: Arc<Mutex<Status>>,
}

impl EngineHost {
    /// Opens the engine on its own thread. A failed open is a `Status::Unavailable` with the reason, not a panic.
    pub fn start(open: impl FnOnce() -> Result<Engine, String> + Send + 'static, pumps: Vec<Box<dyn Pump>>, sink: Sink) -> Self {
        let (commands, rx) = channel();
        let status = Arc::new(Mutex::new(Status::Unavailable { reason: "the engine is starting".into() }));
        let shared = status.clone();
        let thread = std::thread::Builder::new().name("mint-engine".into()).spawn(move || run(open, pumps, rx, sink, shared)).ok();
        Self { commands, thread, status }
    }

    pub fn status(&self) -> Status {
        self.status.lock().expect("status lock").clone()
    }

    /// Queues one protocol command (JSON text); the engine validates it and answers with `ack` or `error`.
    pub fn send(&self, text: String) -> Result<(), String> {
        self.commands.send(Msg::Command(text)).map_err(|_| "the engine is not running".to_owned())
    }
}

impl Drop for EngineHost {
    fn drop(&mut self) {
        let _ = self.commands.send(Msg::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn describe(engine: &Engine) -> Value {
    let info = engine.info();
    serde_json::json!({
        "host": info.host.and_then(|h| serde_json::to_value(h).ok()),
        "mode": serde_json::to_value(info.mode).ok(),
        "realtime": info.realtime,
        "device_id": info.device_id,
        "name": info.name,
        "sample_rate": info.sample_rate,
        "requested_frames": info.requested_frames,
        "granted_frames": info.granted_frames,
        "reported_latency_ms": info.reported_latency_ms,
        "realtime_priority": info.realtime_priority,
    })
}

fn run(open: impl FnOnce() -> Result<Engine, String>, mut pumps: Vec<Box<dyn Pump>>, rx: Receiver<Msg>, sink: Sink, status: Arc<Mutex<Status>>) {
    let publish = |next: Status| {
        *status.lock().expect("status lock") = next.clone();
        sink(Outgoing::Status(next));
    };
    let mut engine = match open() {
        Ok(engine) => engine,
        Err(reason) => return publish(Status::Unavailable { reason }),
    };
    let mut stream = describe(&engine);
    publish(Status::Connected { stream: stream.clone() });
    let (mut batch, mut flushed) = (Batcher::default(), Instant::now());
    loop {
        match rx.recv_timeout(TICK) {
            Ok(Msg::Command(text)) => engine.handle_text(&text),
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        loop {
            match rx.try_recv() {
                Ok(Msg::Command(text)) => engine.handle_text(&text),
                Ok(Msg::Stop) => return,
                Err(_) => break,
            }
        }
        for pump in &mut pumps {
            pump.before(&mut engine);
        }
        let events = engine.poll();
        for pump in &mut pumps {
            pump.after(&events);
        }
        // The output can change under the engine (`output.configure`, a lost device, a new rate announced by `hello`).
        if events.iter().any(|e| matches!(e.body, EventBody::Hello { .. } | EventBody::OutputState { .. } | EventBody::DeviceLost { .. } | EventBody::DeviceChanged { .. })) {
            let now = describe(&engine);
            if now != stream {
                stream = now;
                publish(Status::Connected { stream: stream.clone() });
            }
        }
        events.iter().for_each(|event| batch.push(event));
        if !batch.is_empty() && (batch.urgent() || flushed.elapsed() >= FLUSH_EVERY) {
            sink(Outgoing::Batch(batch.take()));
            flushed = Instant::now();
        }
    }
}

/// The device the user's machine plays through: WASAPI exclusive at 256 frames with the shared fallback on Windows, the default
/// host elsewhere. Without a usable device the engine still opens, on its null backend (`mode: none`), and the user attaches
/// a device later with `output.configure`.
pub fn open_default(cache: std::path::PathBuf) -> Result<Engine, String> {
    use mint_studio_engine::backend::StreamRequest;
    use mint_studio_engine::EngineConfig;
    let config = EngineConfig { cache, request: StreamRequest::default() };
    #[cfg(windows)]
    let opened = Engine::open(config, mint_studio_engine::backend::Wasapi);
    #[cfg(not(windows))]
    let opened = Engine::open(config, mint_studio_engine::backend::Cpal);
    opened.map_err(|e| e.to_string())
}

/// The shell's own `record.configure` for a freshly opened engine, so that a recording without a `path` lands in
/// `directory` and not in the process's working directory. It goes as `ui` with `seq` 0, which the webview (counting
/// from 1) never waits on.
pub fn record_configure(directory: &std::path::Path) -> String {
    serde_json::json!({"v": 1, "seq": 0, "client": "ui", "cmd": "record.configure", "directory": directory.to_string_lossy()}).to_string()
}
