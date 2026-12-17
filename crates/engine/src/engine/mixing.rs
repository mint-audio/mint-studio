//! Effects, and the outputs: reconfiguring the master stream and opening the headphone stream.
use super::*;
use crate::fx::Effect;

/// The fields of `output.configure`.
pub(super) struct Configure<'a> {
    pub host: Option<Host>,
    pub mode: Option<Mode>,
    pub buffer_frames: Option<BufferFrames>,
    pub sample_rate: Option<OutputRate>,
    pub sample_format: Option<SampleFormat>,
    pub allow_fallback: Option<bool>,
    pub master: Option<&'a Route>,
    pub cue: Option<&'a Option<Route>>,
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

impl Engine {
    fn reopen_factory(&self) -> RenderFactory {
        let (mixer, rate) = (self.mixer.clone(), self.rate);
        Box::new(move |granted, _| {
            if granted == rate {
                Ok(render_with(mixer))
            } else {
                Err(BackendError::new(ErrorCode::FormatUnsupported, format!("the mixer runs at {rate} Hz and the device gave {granted} Hz")))
            }
        })
    }

    pub(super) fn fx_unit(&mut self, command: &Command, deck: Deck, slot: FxSlot, unit: Option<&FxUnitId>, stems: Option<&[Stem]>, at: Option<u64>) {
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
        self.send(command, None, at, Op::FxUnit { deck: deck.get() as usize - 1, slot: slot.get() as usize - 1, unit: created, stems: mask });
    }

    pub(super) fn output_configure(&mut self, command: &Command, wanted: Configure) {
        if self.offline() {
            return self.refuse(command, "output.configure on an offline engine");
        }
        if let Some(host) = wanted.host.filter(|host| Some(*host) != self.info.host) {
            return self.fail(command, ErrorCode::DeviceNotFound, format!("the {host:?} host is not available"));
        }
        if let Some(rate) = wanted.sample_rate.filter(|rate| rate.get() != self.rate) {
            return self.fail(command, ErrorCode::FormatUnsupported, format!("the engine runs at {} Hz; decks are loaded at that rate, so {} Hz needs a restart", self.rate, rate.get()));
        }
        if let Some(route) = wanted.master.filter(|route| route.channel_pair.is_some_and(|pair| pair.get() != 0)) {
            return self.fail(command, ErrorCode::FormatUnsupported, format!("only the first channel pair of {} is supported", route.device_id.as_str()));
        }
        let mut request = self.request.clone();
        request.mode = wanted.mode.unwrap_or(request.mode);
        request.buffer_frames = wanted.buffer_frames.map_or(request.buffer_frames, BufferFrames::get);
        request.sample_format = wanted.sample_format.or(request.sample_format);
        request.allow_fallback = wanted.allow_fallback.unwrap_or(request.allow_fallback);
        let device = wanted.master.map_or_else(|| self.master_device.clone(), |route| Some(route.device_id.as_str().to_owned()));
        let changed = request.mode != self.request.mode || request.buffer_frames != self.request.buffer_frames || request.sample_format != self.request.sample_format || request.allow_fallback != self.request.allow_fallback || device != self.master_device;
        if changed {
            // An exclusive device can have one stream, so the old one goes first.
            self.stream = None;
            match self.backend.open(&request, device.as_deref(), self.reopen_factory()) {
                Ok(stream) => {
                    self.info = stream.info().clone();
                    self.stream = Some(stream);
                    self.request = request;
                    self.master_device = device;
                    let device_id = text(&self.info.device_id);
                    self.emit(EventBody::DeviceChanged { role: DeviceRole::Master, device_id, reason: DeviceChangeReason::User });
                }
                Err(e) => {
                    self.stream = self.backend.open(&self.request, self.master_device.as_deref(), self.reopen_factory()).ok();
                    return self.fail(command, e.code, e.message);
                }
            }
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
        self.last_output = None;
        self.ack(command);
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
        self.cue = Some(Aux { route: ActiveRoute { device_id: text(&info.device_id), name: text(&info.name), channel_pair: ChannelPair::try_from(0).expect("zero is a channel pair") }, _stream: stream });
        if self.raw(None, Op::CueSink(Some(producer))) {
            Ok(())
        } else {
            Err(BackendError::new(ErrorCode::QueueFull, "the audio thread is not reading commands"))
        }
    }
}
