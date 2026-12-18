//! Owns connected devices: hot-plug, dispatch, feedback and learn, on one input thread.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::dispatch::{CommandFire, Dispatcher};
use crate::feedback::OutputEngine;
use crate::learn::{Captured, Learner};
use crate::mapping::{LoadError, Mapping, MidiSend};
use crate::mux::{Multiplexer, Wants};
use crate::ports::{port_ids, MidiBackend, MidiOut, PortEvent, PortId, PortWatcher};
use crate::registry::{LoadedMapping, Registry};
use crate::sink::{ControlSink, Rejection, StateChange, StateSource};
use crate::state::{Axis, GridSize, MappingState};

pub type DeviceId = u64;

/// Tells the UI what happened; notices never block the input thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    DeviceConnected { device: DeviceId, port: String, mapping: String, device_index: usize, has_output: bool },
    DeviceDisconnected { device: DeviceId, port: String, mapping: String },
    /// The engine refused a write or subscription from this layer.
    Rejected(Rejection),
    OpenFailed { port: String, error: String },
    OutputError { device: DeviceId, error: String },
    Learned { device: DeviceId, captured: Captured },
    /// A binding fired a registry command: the host runs `fire.command` with `fire.params` through the
    /// control executor as client kind `hardware` named `fire.mapping`, and reports a refusal back with
    /// [`Command::CommandFailed`].
    Command { device: DeviceId, fire: CommandFire },
    /// A bound command failed; sent once per binding and error code.
    CommandFailed { device: DeviceId, mapping: String, binding: String, command: String, code: String },
    /// Focus, pad modes and grid offsets of a 1.1 instance changed (or it connected), for an on-screen echo.
    InstanceState { device: DeviceId, focus: Option<u8>, pad_modes: Vec<(u8, String)>, row_offset: u8, column_offset: u8 },
    /// The mapping loaded with a binding that will not act (once per mapping and run).
    MappingWarning { mapping: String, warning: LoadError },
}

pub enum Command {
    Midi { device: DeviceId, at: Instant, bytes: Vec<u8> },
    State(StateChange),
    /// An engine refusal, as found by `EngineEnd::rejections`.
    Rejected(Rejection),
    /// Swaps in a freshly validated mapping set; devices whose mapping changed reconnect.
    ReplaceMappings(Vec<LoadedMapping>),
    StartLearn { device: DeviceId },
    CancelLearn { device: DeviceId },
    /// Raw bytes to a device's output, for probing which message lights a control.
    SendRaw { device: DeviceId, bytes: Vec<u8> },
    /// The workspace changed; while Booth is active, commands the registry does not offer in Booth do nothing.
    Workspace { booth: bool },
    /// The control executor answered a [`Notice::Command`] with an error `code` (`invalid_params`, `failed`, `refused_*`).
    CommandFailed { device: DeviceId, binding: String, command: String, code: String },
    Shutdown,
}

pub struct Settings {
    /// What this client may use of the engine's 16 subscriptions.
    pub max_subscriptions: usize,
    pub poll_interval: Duration,
    /// Port name -> mapping id; overrides matching.
    pub pins: HashMap<String, String>,
    /// The engine's pad grid from `hello.grid`; `None` when the engine does not list `pad_grid`, which
    /// leaves every grid view cell inert.
    pub engine_grid: Option<GridSize>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { max_subscriptions: 12, poll_interval: Duration::from_millis(250), pins: HashMap::new(), engine_grid: None }
    }
}

struct Device {
    id: DeviceId,
    port: PortId,
    mapping: LoadedMapping,
    index: usize,
    dispatcher: Dispatcher,
    outputs: OutputEngine,
    input: Option<Box<dyn Send>>,
    output: Option<Box<dyn MidiOut>>,
    learner: Option<Learner>,
    output_failed: bool,
}

impl Device {
    fn wants(&self) -> Wants {
        let mut paths = self.dispatcher.watched_paths();
        paths.extend(self.outputs.paths().map(String::from));
        Wants { key: self.id, id: format!("mapping.{}.{}", self.mapping.mapping.id, self.index), paths, rate_hz: self.outputs.rate_hz() }
    }
}

pub struct Runtime {
    backend: Box<dyn MidiBackend>,
    sink: Box<dyn ControlSink + Send>,
    source: Box<dyn StateSource + Send>,
    notices: Sender<Notice>,
    commands: Sender<Command>,
    registry: Registry,
    settings: Settings,
    watcher: PortWatcher,
    mux: Multiplexer,
    devices: Vec<Device>,
    next_id: DeviceId,
    next_poll: Instant,
    /// Instance state by mapping id and device index, kept across reconnects for the life of the app.
    kept: HashMap<(String, usize), MappingState>,
    booth: bool,
    warned: HashSet<String>,
    failures: HashSet<(String, String, String)>,
}

impl Runtime {
    /// `commands` is the sending half of the channel that [`Runtime::run`] drains; input callbacks use it.
    pub fn new(
        backend: Box<dyn MidiBackend>,
        sink: Box<dyn ControlSink + Send>,
        source: Box<dyn StateSource + Send>,
        registry: Registry,
        settings: Settings,
        notices: Sender<Notice>,
        commands: Sender<Command>,
    ) -> Self {
        let mux = Multiplexer::new(settings.max_subscriptions);
        Self {
            backend,
            sink,
            source,
            notices,
            commands,
            registry,
            settings,
            watcher: PortWatcher::new(),
            mux,
            devices: Vec::new(),
            next_id: 1,
            next_poll: Instant::now(),
            kept: HashMap::new(),
            booth: false,
            warned: HashSet::new(),
            failures: HashSet::new(),
        }
    }

    pub fn device_count(&self) -> usize {
        self.devices.len()
    }

    /// Lists input ports and connects or disconnects what changed. Call every `poll_interval`.
    pub fn poll_ports(&mut self, now: Instant) {
        self.next_poll = now + self.settings.poll_interval;
        let Ok(names) = self.backend.input_ports() else { return };
        for event in self.watcher.observe(&names) {
            match event {
                PortEvent::Appeared(port) => self.connect(&port),
                PortEvent::Disappeared(port) => self.disconnect(&port),
            }
        }
    }

    fn connect(&mut self, port: &PortId) {
        if self.devices.iter().any(|d| d.port == *port) {
            return;
        }
        let Ok(inputs) = self.backend.input_ports() else { return };
        let Some(position) = port_ids(&inputs).iter().position(|p| p == port) else { return };
        let pin = self.settings.pins.get(&port.name).map(String::as_str);
        let Some(loaded) = self.registry.choose(&port.name, pin).cloned() else { return };
        let mapping = Arc::clone(&loaded.mapping);
        let matching: Vec<usize> = inputs.iter().enumerate().filter(|(_, n)| mapping.matcher.input.is_match(n)).map(|(i, _)| i).collect();
        let rank = matching.iter().position(|i| *i == position).unwrap_or(0);
        if mapping.matcher.port_index.is_some_and(|p| p != rank) {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let commands = self.commands.clone();
        let handler = Box::new(move |bytes: &[u8]| {
            let _ = commands.send(Command::Midi { device: id, at: Instant::now(), bytes: bytes.to_vec() });
        });
        let input = match self.backend.open_input(position, &port.name, handler) {
            Ok(input) => input,
            Err(error) => {
                self.notify(Notice::OpenFailed { port: port.name.clone(), error });
                return;
            }
        };
        let mut output = self.open_output(&mapping, mapping.matcher.port_index.unwrap_or(rank), &port.name);
        for send in &mapping.init {
            send_one(output.as_mut(), send);
        }
        let index = (0..).find(|i| !self.devices.iter().any(|d| d.mapping.mapping.id == mapping.id && d.index == *i)).unwrap_or(0);
        self.notify(Notice::DeviceConnected { device: id, port: port.name.clone(), mapping: mapping.id.clone(), device_index: index, has_output: output.is_some() });
        if self.warned.insert(mapping.id.clone()) {
            for warning in &mapping.warnings {
                self.notify(Notice::MappingWarning { mapping: mapping.id.clone(), warning: warning.clone() });
            }
        }
        let mut instance = MappingState::new(&mapping.state, self.settings.engine_grid);
        if let Some(previous) = self.kept.get(&(mapping.id.clone(), index)) {
            instance.restore(previous);
        }
        let mut dispatcher = Dispatcher::with_state(Arc::clone(&mapping), instance);
        dispatcher.set_booth(self.booth);
        let outputs = OutputEngine::new(Arc::clone(&mapping), dispatcher.instance());
        self.devices.push(Device { id, port: port.clone(), mapping: loaded, index, dispatcher, outputs, input: Some(input), output, learner: None, output_failed: false });
        if let Some(d) = self.devices.last_mut() {
            let mut out = Vec::new();
            d.outputs.refresh(Instant::now(), d.dispatcher.instance(), &mut out);
            for bytes in out {
                send_bytes(d, &bytes, &self.notices);
            }
            if mapping.v1_1 {
                let _ = self.notices.send(instance_notice(d));
            }
        }
        self.replan();
    }

    fn open_output(&mut self, mapping: &Mapping, rank: usize, port_name: &str) -> Option<Box<dyn MidiOut>> {
        let pattern = mapping.matcher.output.as_ref()?;
        let outputs = self.backend.output_ports().ok()?;
        let index = outputs.iter().enumerate().filter(|(_, n)| pattern.is_match(n)).map(|(i, _)| i).nth(rank)?;
        match self.backend.open_output(index, &outputs[index]) {
            Ok(out) => Some(out),
            Err(error) => {
                self.notify(Notice::OpenFailed { port: port_name.to_string(), error });
                None
            }
        }
    }

    /// Closes the port handles first (WinMM otherwise holds a vanished device's handle), then releases
    /// everything the device held. Engine state is left as it is.
    fn disconnect(&mut self, port: &PortId) {
        let Some(at) = self.devices.iter().position(|d| d.port == *port) else { return };
        let mut device = self.devices.remove(at);
        device.input = None;
        device.output = None;
        device.dispatcher.release_all(self.sink.as_mut());
        for fire in device.dispatcher.take_fired() {
            self.notify(Notice::Command { device: device.id, fire });
        }
        self.kept.insert((device.mapping.mapping.id.clone(), device.index), device.dispatcher.instance().clone());
        self.notify(Notice::DeviceDisconnected { device: device.id, port: port.name.clone(), mapping: device.mapping.mapping.id.clone() });
        self.replan();
    }

    fn replan(&mut self) {
        let wants = self.devices.iter().map(Device::wants).collect();
        self.mux.plan(wants, self.source.as_mut());
    }

    fn notify(&self, notice: Notice) {
        let _ = self.notices.send(notice);
    }

    /// Returns false once a shutdown was handled.
    pub fn handle(&mut self, now: Instant, command: Command) -> bool {
        match command {
            Command::Midi { device, at, bytes } => {
                let sink = self.sink.as_mut();
                if let Some(d) = self.devices.iter_mut().find(|d| d.id == device) {
                    match d.learner.as_mut() {
                        Some(learner) => learner.feed(at, &bytes),
                        None => {
                            d.dispatcher.handle(at, &bytes, sink);
                            after_dispatch(d, now, &self.notices);
                        }
                    }
                }
            }
            Command::Workspace { booth } => {
                self.booth = booth;
                for d in &mut self.devices {
                    d.dispatcher.set_booth(booth);
                }
            }
            Command::CommandFailed { device, binding, command, code } => {
                let Some(d) = self.devices.iter().find(|d| d.id == device) else { return true };
                let mapping = d.mapping.mapping.id.clone();
                if self.failures.insert((mapping.clone(), binding.clone(), code.clone())) {
                    self.notify(Notice::CommandFailed { device, mapping, binding, command, code });
                }
            }
            Command::State(change) => self.on_state(now, &change),
            Command::Rejected(rejection) => self.notify(Notice::Rejected(rejection)),
            Command::ReplaceMappings(all) => self.replace_mappings(all),
            Command::StartLearn { device } => self.set_learner(device, Some(Learner::new())),
            Command::CancelLearn { device } => self.set_learner(device, None),
            Command::SendRaw { device, bytes } => {
                if let Some(d) = self.devices.iter_mut().find(|d| d.id == device) {
                    send_bytes(d, &bytes, &self.notices);
                }
            }
            Command::Shutdown => {
                self.shutdown();
                return false;
            }
        }
        true
    }

    fn set_learner(&mut self, device: DeviceId, learner: Option<Learner>) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id == device) {
            d.learner = learner;
        }
    }

    fn on_state(&mut self, now: Instant, change: &StateChange) {
        for (key, changes) in self.mux.route(change) {
            let Some(d) = self.devices.iter_mut().find(|d| d.id == key) else { continue };
            for (path, value) in &changes {
                d.dispatcher.on_state(now, path, value);
            }
            let mut out = Vec::new();
            d.outputs.apply(now, &changes, change.snapshot, d.dispatcher.instance(), &mut out);
            for bytes in out {
                send_bytes(d, &bytes, &self.notices);
            }
        }
    }

    fn replace_mappings(&mut self, all: Vec<LoadedMapping>) {
        self.registry = Registry::new(all);
        let stale: Vec<PortId> = self
            .devices
            .iter()
            .filter(|d| {
                let pin = self.settings.pins.get(&d.port.name).map(String::as_str);
                !self.registry.choose(&d.port.name, pin).is_some_and(|m| Arc::ptr_eq(&m.mapping, &d.mapping.mapping))
            })
            .map(|d| d.port.clone())
            .collect();
        for port in &stale {
            self.disconnect(port);
        }
        for port in self.watcher.ports().to_vec() {
            self.connect(&port);
        }
    }

    /// Fires due long presses, flushes rate-limited feedback and finishes learn captures.
    pub fn tick(&mut self, now: Instant) {
        if now >= self.next_poll {
            self.poll_ports(now);
        }
        let sink = self.sink.as_mut();
        for d in &mut self.devices {
            d.dispatcher.tick(now, sink);
            after_dispatch(d, now, &self.notices);
            let mut out = Vec::new();
            d.outputs.flush(now, &mut out);
            for bytes in out {
                send_bytes(d, &bytes, &self.notices);
            }
            if let Some(captured) = d.learner.as_mut().and_then(|l| l.poll(now)) {
                d.learner = None;
                let _ = self.notices.send(Notice::Learned { device: d.id, captured });
            }
        }
    }

    pub fn next_deadline(&self) -> Instant {
        self.devices
            .iter()
            .flat_map(|d| [d.dispatcher.next_deadline(), d.outputs.next_deadline(), d.learner.as_ref().and_then(Learner::next_deadline)])
            .flatten()
            .fold(self.next_poll, Instant::min)
    }

    /// Releases held controls, sends each mapping's `reset` and closes every port.
    fn shutdown(&mut self) {
        for mut d in self.devices.drain(..) {
            d.dispatcher.release_all(self.sink.as_mut());
            for fire in d.dispatcher.take_fired() {
                let _ = self.notices.send(Notice::Command { device: d.id, fire });
            }
            for send in &d.mapping.mapping.reset {
                send_one(d.output.as_mut(), send);
            }
            d.input = None;
            d.output = None;
        }
        self.mux.plan(Vec::new(), self.source.as_mut());
    }

    /// Runs until `Shutdown` or until every sender is gone.
    pub fn run(mut self, commands: Receiver<Command>) {
        self.poll_ports(Instant::now());
        loop {
            let wait = self.next_deadline().saturating_duration_since(Instant::now());
            match commands.recv_timeout(wait) {
                Ok(command) => {
                    if !self.handle(Instant::now(), command) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.shutdown();
                    return;
                }
            }
            self.tick(Instant::now());
        }
    }
}

/// Forwards fired commands and, after a focus, pad mode or offset change, re-sends the outputs it
/// switched and echoes the state.
fn after_dispatch(d: &mut Device, now: Instant, notices: &Sender<Notice>) {
    for fire in d.dispatcher.take_fired() {
        let _ = notices.send(Notice::Command { device: d.id, fire });
    }
    if d.dispatcher.take_instance_changed() {
        let mut out = Vec::new();
        d.outputs.refresh(now, d.dispatcher.instance(), &mut out);
        for bytes in out {
            send_bytes(d, &bytes, notices);
        }
        let _ = notices.send(instance_notice(d));
    }
}

fn instance_notice(d: &Device) -> Notice {
    let s = d.dispatcher.instance();
    Notice::InstanceState {
        device: d.id,
        focus: s.focus(),
        pad_modes: s.pad_modes().into_iter().map(|(deck, mode)| (deck, mode.to_string())).collect(),
        row_offset: s.offset(Axis::Row),
        column_offset: s.offset(Axis::Column),
    }
}

fn send_one(output: Option<&mut Box<dyn MidiOut>>, send: &MidiSend) {
    if let Some(out) = output {
        let _ = out.send(&send.to.encode(send.value.unwrap_or(0), &[]));
    }
}

fn send_bytes(device: &mut Device, bytes: &[u8], notices: &Sender<Notice>) {
    let Some(out) = device.output.as_mut() else { return };
    if let Err(error) = out.send(bytes) {
        if !std::mem::replace(&mut device.output_failed, true) {
            let _ = notices.send(Notice::OutputError { device: device.id, error });
        }
    }
}

/// A running hardware thread.
pub struct Hardware {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Hardware {
    pub fn start(
        backend: Box<dyn MidiBackend>,
        sink: Box<dyn ControlSink + Send>,
        source: Box<dyn StateSource + Send>,
        registry: Registry,
        settings: Settings,
        notices: Sender<Notice>,
    ) -> Self {
        let (commands, rx) = std::sync::mpsc::channel();
        let runtime = Runtime::new(backend, sink, source, registry, settings, notices, commands.clone());
        let thread = std::thread::Builder::new().name("mint-hardware".into()).spawn(move || runtime.run(rx)).ok();
        Self { commands, thread }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Stops the thread after it released held controls, sent each `reset` and closed the ports.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Hardware {
    fn drop(&mut self) {
        self.stop();
    }
}
