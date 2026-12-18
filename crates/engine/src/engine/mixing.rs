//! Effects, and the outputs: reconfiguring the master stream and opening the headphone stream.
use super::*;
use crate::fx::Effect;

/// The fields of `output.configure`.
pub(super) struct Configure<'a> {
    pub host: Option<Host>,
    pub mode: Option<OutputMode>,
    pub buffer_frames: Option<BufferFrames>,
    pub sample_rate: Option<OutputRate>,
    pub sample_format: Option<SampleFormat>,
    pub allow_fallback: Option<bool>,
    pub master: Option<&'a Route>,
    pub cue: Option<&'a Option<Route>>,
}

/// How often the engine looks for a lost device's return.
const RESTORE_EVERY: Duration = Duration::from_millis(500);

/// The devices that went away and whose role moves back to them when they return.
#[derive(Default)]
pub(super) struct Lost {
    master: Option<String>,
    cue: Option<String>,
    checked: Option<Instant>,
}

/// Plays what the mixer writes to the headphone ring; silence when it has nothing, and it skips ahead when it has too much.
fn aux_render(mut ring: Consumer<f32>) -> Render {
    Box::new(move |out| {
        let backlog = ring.slots();
        if backlog > out.len() * 3 {
            for _ in 0..backlog - out.len() * 2 {
                ring.pop().ok();
            }
        }
        for sample in out.iter_mut() {
            *sample = ring.pop().unwrap_or(0.0);
        }
    })
}

/// The device mode an `output.configure` mode asks for; `none` is not a device.
fn device_mode(mode: OutputMode) -> Option<Mode> {
    match mode {
        OutputMode::Exclusive => Some(Mode::Exclusive),
        OutputMode::Shared => Some(Mode::Shared),
        OutputMode::Asio => Some(Mode::Asio),
        OutputMode::None => None,
    }
}

/// The remembered control of an effect slot's parameter.
pub(super) fn param_setting(rack: Rack, slot: usize, param: usize) -> Setting {
    match rack {
        Rack::Deck(deck) => (Kind::FxParam, deck, slot, param),
        Rack::Master => (Kind::MasterFxParam, 0, slot, param),
    }
}

impl Engine {
    /// `deck.fx.unit` and `fx.master.unit`. The new instance starts at its catalog defaults, which its parameter
    /// controls then read.
    pub(super) fn fx_unit(&mut self, command: &Command, rack: Rack, slot: usize, unit: Option<&FxUnitId>, stems: Option<&[Stem]>, at: Option<u64>) {
        if let Rack::Deck(index) = rack {
            if self.slots[index].mix_only && stems.is_some_and(|stems| stems.len() < 4) {
                return self.error(Some(command.seq), Some(command.client), ErrorCode::StemsNotReady, "the deck plays the unsplit mix, so a slot processes all of it", Some(deck_of(index)));
            }
        }
        let created: Option<Box<dyn Effect>> = match unit {
            None => None,
            Some(id) => {
                let made = locked(&self.registry).create(id.as_str(), self.rate);
                if made.is_none() {
                    return self.fail(command, ErrorCode::InvalidValue, format!("there is no effect unit {:?}", id.as_str()));
                }
                made
            }
        };
        let mask = stems.map_or(0b1111, |stems| stems.iter().fold(0u8, |mask, stem| mask | 1 << stem.index()));
        self.units[rack.index()][slot] = unit.map(|id| (id.clone(), mask));
        for param in 0..8 {
            self.settings.remove(&param_setting(rack, slot, param));
        }
        self.send(command, None, at, Op::FxUnit { rack, slot, unit: created, stems: mask });
    }

    /// The wire value a slot's parameter has: as last set, else the default of the unit the slot holds.
    pub(super) fn fx_param(&self, rack: Rack, slot: usize, param: usize) -> f64 {
        if let Some(ControlValue::Number(value)) = self.settings.get(&param_setting(rack, slot, param)) {
            return *value;
        }
        let registry = locked(&self.registry);
        let info = self.units[rack.index()][slot].as_ref().and_then(|(id, _)| registry.info(id.as_str()));
        info.and_then(|info| info.params.iter().find(|p| p.index.get() as usize == param + 1)).map_or(0.5, |p| p.default.get())
    }

    /// `deck.fx.release` (echo-out): at the deck's next beat, or at `at`, the deck pauses and the slot rings out.
    pub(super) fn fx_release(&mut self, command: &Command, deck: Deck, slot: usize, at: Option<u64>) {
        let index = deck.get() as usize - 1;
        let releases = self.units[index][slot].as_ref().is_some_and(|(id, _)| locked(&self.registry).info(id.as_str()).is_some_and(|info| info.release));
        if !releases {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the slot holds no unit that can ring out", Some(deck));
        }
        if self.settings.get(&(Kind::FxOn, index, slot, 0)) != Some(&ControlValue::Bool(true)) {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the slot is off", Some(deck));
        }
        let Some(index) = self.loaded(command, deck) else { return };
        let frame = at.or_else(|| self.next_release_beat(index));
        self.slots[index].preview = None;
        self.slots[index].transport.pause(frame.unwrap_or(self.frame()));
        self.send(command, Some(deck), frame, Op::Release { deck: index, slot });
    }

    /// The engine frame of the next beat a deck playing forwards on a grid reaches after the device's next buffer;
    /// none for any other deck, which releases at the next block.
    fn next_release_beat(&self, index: usize) -> Option<u64> {
        let slot = &self.slots[index];
        let grid = slot.grid.as_ref()?;
        let now = self.frame();
        if !slot.transport.playing_at(now) || slot.backwards() {
            return None;
        }
        let horizon = now + self.info.granted_frames as u64;
        let there = self.predicted(index, horizon);
        let beat = grid.beat(there).ceil();
        Some(horizon + ((grid.at(beat) - there) / slot.ratio().max(0.01)).max(0.0).round() as u64)
    }

    /// Whether a new device may bring its own sample rate: no deck or pad is loaded, no clip is on its way into a pad
    /// and nothing is being recorded at the current one.
    fn may_adopt(&self) -> bool {
        self.slots.iter().all(|slot| slot.worker.is_none()) && !self.pads.any_occupied() && !self.recording()
    }

    fn open_device(&self, request: &StreamRequest, device: Option<&str>) -> Result<Box<dyn Stream>, BackendError> {
        self.backend.open(request, device, factory(self.mixer.clone(), self.rate, self.may_adopt()))
    }

    /// Moves the master to the null backend, which keeps the clock running with no device.
    fn open_null(&mut self) {
        self.stream = None;
        self.close_cue();
        match Null.open(&null_request(&self.request, self.rate), None, factory(self.mixer.clone(), self.rate, false)) {
            Ok(stream) => self.attach(stream),
            Err(e) => self.error(None, None, e.code, &e.message, None),
        }
    }

    /// Takes a new master stream. At another sample rate (only possible while nothing is loaded) the engine adopts it:
    /// effect units are made again at the new rate and clients hear `hello` again.
    fn attach(&mut self, stream: Box<dyn Stream>) {
        self.info = stream.info().clone();
        self.stream = Some(stream);
        self.last_output = None;
        if self.info.sample_rate == self.rate {
            return;
        }
        self.rate = self.info.sample_rate;
        self.request.sample_rate = self.rate;
        for slot in &mut self.slots {
            slot.rate = self.rate as f64;
        }
        for rack in (0..DECKS).map(Rack::Deck).chain([Rack::Master]) {
            for slot in 0..FX_SLOTS {
                let Some((id, stems)) = self.units[rack.index()][slot].clone() else { continue };
                let Some(mut unit) = locked(&self.registry).create(id.as_str(), self.rate) else { continue };
                for param in 0..8 {
                    if let Some(ControlValue::Number(value)) = self.settings.get(&param_setting(rack, slot, param)) {
                        unit.set_param(param, *value as f32);
                    }
                }
                self.raw(None, Op::FxUnit { rack, slot, unit: Some(unit), stems });
            }
        }
        self.hello();
    }

    pub(super) fn output_configure(&mut self, command: &Command, wanted: Configure) {
        if self.offline() {
            return self.refuse(command, "output.configure on an offline engine");
        }
        if wanted.mode == Some(OutputMode::None) {
            self.lost.master = None;
            self.open_null();
            return self.ack(command);
        }
        if let Some(host) = wanted.host.filter(|host| Some(*host) != self.backend.host()) {
            return self.fail(command, ErrorCode::DeviceNotFound, format!("the {host:?} host is not available"));
        }
        if wanted.sample_rate.is_some_and(|rate| rate.get() != self.rate) {
            return self.refuse(command, &format!("a sample rate other than the engine's {} Hz", self.rate));
        }
        if let Some(route) = wanted.master.filter(|route| route.channel_pair.is_some_and(|pair| pair.get() != 0)) {
            return self.fail(command, ErrorCode::FormatUnsupported, format!("only the first channel pair of {} is supported", route.device_id.as_str()));
        }
        let on_null = self.on_null();
        let attach = on_null && (wanted.master.is_some() || wanted.host.is_some() || wanted.mode.is_some());
        if on_null && !attach && matches!(wanted.cue, Some(Some(_))) {
            return self.fail(command, ErrorCode::InvalidValue, "there is no master device to add a headphone output to; attach one first".into());
        }
        let mut request = self.request.clone();
        request.mode = wanted.mode.and_then(device_mode).unwrap_or(request.mode);
        request.buffer_frames = wanted.buffer_frames.map_or(request.buffer_frames, BufferFrames::get);
        request.sample_format = wanted.sample_format.or(request.sample_format);
        request.allow_fallback = wanted.allow_fallback.unwrap_or(request.allow_fallback);
        let device = wanted.master.map_or_else(|| self.master_device.clone(), |route| Some(route.device_id.as_str().to_owned()));
        let changed = request.mode != self.request.mode || request.buffer_frames != self.request.buffer_frames || request.sample_format != self.request.sample_format || request.allow_fallback != self.request.allow_fallback || device != self.master_device;
        if attach || (changed && !on_null) {
            // An exclusive device can have one stream, so the old one goes first.
            self.stream = None;
            match self.open_device(&request, device.as_deref()) {
                Ok(stream) => {
                    self.request = request;
                    self.master_device = device;
                    self.attach(stream);
                    let device_id = text(&self.info.device_id);
                    self.emit(EventBody::DeviceChanged { role: DeviceRole::Master, device_id, reason: DeviceChangeReason::User });
                }
                Err(e) => {
                    // Back to what played before: the null backend, or the previous device if it still opens.
                    let previous = if on_null { None } else { self.open_device(&self.request, self.master_device.as_deref()).ok() };
                    match previous {
                        Some(stream) => self.attach(stream),
                        None => self.open_null(),
                    }
                    return self.fail(command, e.code, e.message);
                }
            }
        } else if changed {
            // Without a device the request waits for the next one.
            self.request = request;
            self.master_device = device;
        }
        match wanted.cue {
            None => {}
            Some(None) => self.close_cue(),
            Some(Some(route)) => {
                if let Err(e) = self.open_cue(route) {
                    return self.fail(command, e.code, e.message);
                }
                let device_id = route.device_id.clone();
                self.emit(EventBody::DeviceChanged { role: DeviceRole::Cue, device_id, reason: DeviceChangeReason::User });
            }
        }
        // A route the user chose replaces one the engine was waiting to restore.
        if wanted.master.is_some() || wanted.host.is_some() || wanted.mode.is_some() {
            self.lost.master = None;
        }
        if wanted.cue.is_some() {
            self.lost.cue = None;
        }
        self.last_output = None;
        self.ack(command);
    }

    /// A device that went away: the master moves to the default device, or to the null backend so the clock runs on;
    /// a lost headphone output is closed. Either comes back to its device when the device returns.
    pub(super) fn watch_devices(&mut self) {
        if self.cue.as_ref().is_some_and(|aux| aux.stream.lost()) {
            let device_id = self.cue.as_ref().map(|aux| aux.route.device_id.clone()).expect("checked above");
            self.close_cue();
            self.lost.cue = Some(device_id.as_str().to_owned());
            self.emit(EventBody::DeviceLost { role: DeviceRole::Cue, device_id, fallback_device_id: None });
        }
        if self.stream.as_ref().is_some_and(|stream| stream.lost()) {
            let device_id = text(&self.info.device_id);
            self.stream = None;
            match self.open_device(&self.request, None) {
                Ok(stream) => {
                    self.master_device = None;
                    self.attach(stream);
                    let fallback = text(&self.info.device_id);
                    // The default device may be the one that went away and came straight back.
                    self.lost.master = (fallback != device_id).then(|| device_id.as_str().to_owned());
                    self.emit(EventBody::DeviceLost { role: DeviceRole::Master, device_id, fallback_device_id: Some(fallback) });
                }
                Err(_) => {
                    self.open_null();
                    self.lost.master = Some(device_id.as_str().to_owned());
                    self.emit(EventBody::DeviceLost { role: DeviceRole::Master, device_id, fallback_device_id: None });
                }
            }
        }
        self.restore_devices();
    }

    /// Moves a role back to its lost device once the backend lists the device again. One attempt per loss: a device
    /// that returns but does not open (another sample rate while something is loaded) is no longer waited for.
    fn restore_devices(&mut self) {
        if self.lost.master.is_none() && self.lost.cue.is_none() {
            return;
        }
        let now = Instant::now();
        if self.lost.checked.is_some_and(|at| now - at < RESTORE_EVERY) {
            return;
        }
        self.lost.checked = Some(now);
        let present: Vec<String> = self.backend.devices().into_iter().map(|device| device.id).collect();
        if let Some(id) = self.lost.master.take_if(|id| present.contains(id)) {
            let on_null = self.on_null();
            // An exclusive device can have one stream, so the fallback goes first.
            self.stream = None;
            match self.open_device(&self.request, Some(&id)) {
                Ok(stream) => {
                    self.master_device = Some(id);
                    self.attach(stream);
                    let device_id = text(&self.info.device_id);
                    self.emit(EventBody::DeviceChanged { role: DeviceRole::Master, device_id, reason: DeviceChangeReason::Restored });
                }
                Err(_) => match (!on_null).then(|| self.open_device(&self.request, None).ok()).flatten() {
                    Some(stream) => self.attach(stream),
                    None => self.open_null(),
                },
            }
        }
        if self.on_null() {
            // A headphone output needs a master device.
            return;
        }
        if let Some(id) = self.lost.cue.take_if(|id| present.contains(id)) {
            let route = Route { device_id: text(&id), channel_pair: None };
            if self.open_cue(&route).is_ok() {
                let device_id = route.device_id;
                self.emit(EventBody::DeviceChanged { role: DeviceRole::Cue, device_id, reason: DeviceChangeReason::Restored });
            }
        }
    }

    fn close_cue(&mut self) {
        if self.cue.take().is_some() {
            self.raw(None, Op::CueSink(None));
        }
    }

    fn open_cue(&mut self, route: &Route) -> Result<(), BackendError> {
        if route.channel_pair.is_some_and(|pair| pair.get() != 0) {
            return Err(BackendError::new(ErrorCode::FormatUnsupported, "the headphone output uses the first channel pair of its device"));
        }
        self.close_cue();
        let (producer, consumer) = RingBuffer::new(CUE_RING);
        let rate = self.rate;
        let factory: RenderFactory = Box::new(move |granted, _| {
            if granted == rate {
                Ok(aux_render(consumer))
            } else {
                Err(BackendError::new(ErrorCode::FormatUnsupported, format!("the headphone device gave {granted} Hz, the engine runs at {rate} Hz")))
            }
        });
        let stream = self.backend.open(&self.request, Some(route.device_id.as_str()), factory)?;
        let info = stream.info().clone();
        self.cue = Some(Aux { route: ActiveRoute { device_id: text(&info.device_id), name: text(&info.name), channel_pair: ChannelPair::try_from(0).expect("zero is a channel pair") }, stream });
        if self.raw(None, Op::CueSink(Some(producer))) {
            Ok(())
        } else {
            Err(BackendError::new(ErrorCode::QueueFull, "the audio thread is not reading commands"))
        }
    }
}
