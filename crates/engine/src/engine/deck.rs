//! Loading, transport, tempo, sync, loops and cues: everything that moves a deck's playhead.
use super::*;

/// Milliseconds of track time a jog tick bends by, and seeks by when searching (docs/engine-protocol.md, Jog).
const BEND_MS_PER_TICK: f64 = 1.0;
const SEARCH_MS_PER_TICK: f64 = 10.0;

#[derive(Clone, Copy)]
pub(super) struct RampPlan {
    pub frames: u64,
    pub curve: RampCurve,
}

/// What `deck.load` asks for.
pub(super) struct LoadSpec {
    pub index: usize,
    pub source: Source,
    pub grid: Option<BeatGrid>,
    pub start: Option<Position>,
    pub prepare: bool,
    pub gain_db: f64,
    pub cue_point: Option<Position>,
    pub hot_cues: Vec<SavedCue>,
    pub saved_loops: Vec<SavedLoopSlot>,
}

impl LoadSpec {
    /// Whether the load names a beat while giving no grid to find it on.
    fn beats_without_grid(&self) -> bool {
        let beat = |position: &Position| matches!(position, Position::Beat(_));
        self.grid.is_none() && (!self.saved_loops.is_empty() || self.start.iter().chain(&self.cue_point).chain(self.hot_cues.iter().map(|cue| &cue.position)).any(beat))
    }
}

impl Slot {
    /// A position as a source frame; none for a beat on a gridless deck.
    pub(super) fn position_frames(&self, position: Position) -> Option<f64> {
        match position {
            Position::Frame(p) => Some(p.frame as f64),
            Position::Ms(p) => Some(p.ms.get() * self.rate / 1000.0),
            Position::Beat(p) => self.grid.as_ref().map(|grid| grid.at(p.beat.get())),
        }
    }

    /// Source frames per output frame the control side expects: negative while the deck plays backwards.
    fn direction(&self) -> f64 {
        if self.backwards() {
            -self.ratio()
        } else {
            self.ratio()
        }
    }

    fn mark(&self, frame: f64) -> Mark {
        Mark { beat: self.grid.as_ref().map(|grid| non_negative(grid.beat(frame))), ms: non_negative(frame * 1000.0 / self.rate) }
    }
}

impl Engine {
    pub(super) fn load(&mut self, command: &Command, spec: LoadSpec) {
        if spec.beats_without_grid() {
            return self.fail(command, ErrorCode::InvalidValue, "a deck loaded without a beat grid takes no beat positions and no saved loops".into());
        }
        let slot = &mut self.slots[spec.index];
        slot.generation += 1;
        let request = Request { generation: slot.generation, seq: command.seq, client: command.client, requested: Instant::now(), spec };
        let (cache, rate) = (self.cache.clone(), self.rate);
        self.ack(command);
        let read = move |source: &Source| match source {
            Source::Stems(stems) => cache::load(&cache, &stems.track_hash, &stems.model_id, rate),
            Source::Mix(mix) => cache::load_mix(std::path::Path::new(mix.path.as_str()), rate),
        };
        if self.offline() {
            let stems = read(&request.spec.source);
            return self.finish_load(Loaded { request, stems });
        }
        let tx = self.loaded_tx.clone();
        std::thread::spawn(move || {
            let stems = read(&request.spec.source);
            // The engine being gone is the only way this fails, and then nobody waits for the track.
            tx.send(Loaded { request, stems }).ok();
        });
    }

    pub(super) fn finish_load(&mut self, Loaded { request, stems }: Loaded) {
        let Request { spec, generation, seq, client, requested } = request;
        let index = spec.index;
        if generation != self.slots[index].generation {
            return;
        }
        let deck = deck_of(index);
        let stems = match stems {
            Ok(stems) => stems,
            Err(e) => return self.error(Some(seq), Some(client), e.code, &e.message, Some(deck)),
        };
        let (frames, now, inline, rate) = (stems.frames, self.frame(), self.offline(), self.rate as f64);
        let old = &self.slots[index];
        // Quantize and slip belong to the deck, not the track.
        let (quantize, slip) = (old.quantize, old.slip);
        let mut slot = Slot { generation, epoch: old.epoch + 1, rate, quantize, slip, mix_only: matches!(spec.source, Source::Mix(_)), ..Slot::new(now) };
        let grid = spec.grid.as_ref().map(grid::GridSpec::of);
        slot.set_grid(grid.clone());
        if grid.is_some() && slot.grid.is_none() {
            return self.error(Some(seq), Some(client), ErrorCode::InvalidValue, "the beat grid needs two ascending beats", Some(deck));
        }
        slot.loaded_spec = grid;
        slot.transport.plan.clear();
        let at = |slot: &Slot, position: Option<Position>| position.and_then(|position| slot.position_frames(position)).map(|frame| frame.clamp(0.0, frames as f64));
        let start = at(&slot, spec.start).unwrap_or(0.0);
        slot.cue_point = at(&slot, spec.cue_point).unwrap_or(0.0);
        for cue in &spec.hot_cues {
            slot.hotcues[cue.index.get() as usize - 1] = at(&slot, Some(cue.position));
        }
        for saved in &spec.saved_loops {
            let begin = at(&slot, Some(saved.start)).unwrap_or(0.0);
            slot.saved_loops[saved.index.get() as usize - 1] = slot.grid.as_ref().map(|grid| (begin, grid.at(grid.beat(begin) + saved.beats.get())));
        }
        slot.target = start;
        let beat_frames = slot.beat_frames();
        let (worker, ring) = render::spawn(Arc::new(stems), slot.grid.clone(), self.rate, slot.epoch, start, inline, self.withdrawn_tx.clone());
        let rt = RtDeck::new(ring, beat_frames, slot.grid.clone(), slot.downbeat, slot.beats_per_bar);
        if slip {
            worker.event(0, NO_ACK, DeckEvent::Slip(true));
        }
        slot.worker = Some(worker);
        let (epoch, bpm, beats_per_bar, gridless) = (slot.epoch, slot.bpm, slot.beats_per_bar, slot.grid.is_none());
        let load_ms = requested.elapsed().as_secs_f64() * 1000.0;
        slot.waiting = (spec.prepare && !inline).then(|| Waiting { seq, start_frame: start as u64, load_ms, loaded: Instant::now() });
        if !spec.prepare {
            self.lead_ms.push(load_ms);
        }
        self.slots[index] = slot;
        if gridless {
            self.unsync(index);
        }
        let trim = TrimDb::try_from(spec.gain_db).expect("the load's trim was validated");
        self.settings.insert((Kind::Trim, index, 0, 0), ControlValue::Number(spec.gain_db));
        if !self.raw(None, Op::Load { deck: index, rt: Box::new(rt) }) || !self.raw(None, Op::Trim { deck: index, gain: db_gain(spec.gain_db) }) {
            return self.error(Some(seq), Some(client), ErrorCode::QueueFull, "the audio thread is not reading commands", Some(deck));
        }
        let model_id = match &spec.source {
            Source::Stems(stems) => Some(stems.model_id.clone()),
            Source::Mix(_) => None,
        };
        self.emit(EventBody::DeckLoaded {
            seq,
            deck,
            track_hash: spec.source.track_hash().clone(),
            model_id,
            duration_frames: Positive::try_from(frames as u64).expect("a loaded deck has frames"),
            sample_rate: rate as u32,
            bpm: (!gridless).then(|| Bpm::try_from(bpm).expect("a beat grid's tempo is in range")),
            beats_per_bar: (!gridless).then(|| BeatsPerBar::try_from(beats_per_bar).expect("a beat grid's bar is in range")),
            epoch,
            load_ms: non_negative(load_ms),
            gain_db: Some(trim),
        });
        self.cues_changed(index);
        if spec.prepare && inline {
            self.emit(EventBody::DeckReady { seq, deck, epoch, start_frame: start as u64, ahead_frames: 0, prime_ms: non_negative(0.0) });
        }
    }

    /// Where `at` falls on the engine's clock. A beat of a playing deck is resolved now, at the deck's current ratio.
    pub(super) fn resolve_at(&mut self, command: &Command) -> Result<Option<u64>, ()> {
        let (deck, beat) = match command.at {
            None => return Ok(None),
            Some(At::Frame(at)) => return Ok(Some(at.frame)),
            Some(At::Clock(at)) => {
                let (key, frame) = self.clock_key(at.clock);
                self.clock_key = Some(key);
                return Ok(Some(frame));
            }
            Some(At::Beat(at)) => (at.deck, at.beat.get()),
            // Without an edit list a deck's timeline is its source.
            Some(At::TimelineBeat(at)) => (at.deck, at.timeline_beat.get()),
        };
        let index = deck.get() as usize - 1;
        let now = self.frame();
        let slot = &self.slots[index];
        if slot.worker.is_none() {
            self.error(Some(command.seq), Some(command.client), ErrorCode::DeckEmpty, "the deck has no track", Some(deck));
            return Err(());
        }
        let refusal = if slot.grid.is_none() {
            Some("a deck without a beat grid has no beats to wait for")
        } else if !slot.transport.playing_at(now) {
            Some("a beat of a deck that is not playing never arrives")
        } else if slot.backwards() {
            Some("a deck playing backwards does not reach its beats in order")
        } else {
            None
        };
        if let Some(message) = refusal {
            self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, message, Some(deck));
            return Err(());
        }
        let grid = slot.grid.as_ref().expect("checked above");
        let ahead = (grid.at(beat) - self.predicted(index, now)) / slot.ratio().max(0.1);
        Ok(Some(now + ahead.max(0.0).round() as u64))
    }

    /// Where the deck will be at an engine frame, if its tempo and direction stay as they are and it does not loop.
    pub(super) fn predicted(&self, index: usize, frame: u64) -> f64 {
        let slot = &self.slots[index];
        let moved = slot.transport.consumed_at(frame) as f64 - slot.transport.consumed_at(self.frame()) as f64;
        (slot.position() + slot.direction() * moved).clamp(0.0, slot.frames())
    }

    /// Sends an event to the deck's worker for the deck frame that `frame` is.
    pub(super) fn deck_event(&mut self, index: usize, frame: u64, event: DeckEvent) {
        let slot = &self.slots[index];
        if let Some(worker) = &slot.worker {
            worker.event(slot.transport.consumed_at(frame), self.scheduling.as_ref().map_or(NO_ACK, |scheduling| scheduling.token), event);
        }
    }

    pub(super) fn deck_event_command(&mut self, command: &Command, deck: Deck, at: Option<u64>, event: DeckEvent, update: impl FnOnce(&mut Slot)) {
        let Some(index) = self.loaded(command, deck) else { return };
        let frame = at.unwrap_or(self.frame());
        self.deck_event(index, frame, event);
        update(&mut self.slots[index]);
        self.ack_at(command, frame);
    }

    pub(super) fn play(&mut self, command: &Command, deck: Deck, at: Option<u64>) {
        let Some(index) = self.loaded(command, deck) else { return };
        let frame = at.unwrap_or(self.frame());
        self.slots[index].waiting = None;
        self.slots[index].preview = None;
        self.slots[index].transport.play(frame);
        self.align_phase(index, frame);
        self.send(command, Some(deck), at, Op::Play { deck: index });
    }

    pub(super) fn pause(&mut self, command: &Command, deck: Deck, at: Option<u64>) {
        let Some(index) = self.loaded(command, deck) else { return };
        self.slots[index].preview = None;
        self.slots[index].transport.pause(at.unwrap_or(self.frame()));
        self.send(command, Some(deck), at, Op::Pause { deck: index });
    }

    fn play_now(&mut self, index: usize) {
        let now = self.frame();
        self.slots[index].transport.play(now);
        self.raw(None, Op::Play { deck: index });
    }

    fn pause_now(&mut self, index: usize) {
        let now = self.frame();
        self.slots[index].transport.pause(now);
        self.raw(None, Op::Pause { deck: index });
    }

    /// Starts a new epoch from the frame the callback has reached.
    fn reposition(&mut self, index: usize, frame: f64, keep: bool, shadow: Option<f64>, then: Option<DeckEvent>) {
        let now = self.frame();
        let played = self.slots[index].transport.consumed_at(now) / BLOCK as u64;
        let slot = &mut self.slots[index];
        slot.target = frame.clamp(0.0, slot.frames());
        slot.epoch += 1;
        slot.waiting = None;
        slot.transport.restart(now);
        if let Some(worker) = &slot.worker {
            worker.reposition(Reposition { epoch: slot.epoch, frame: slot.target, keep: keep.then_some(played), shadow, then });
        }
        let epoch = slot.epoch;
        self.raw(None, Op::Seek { deck: index, epoch });
    }

    /// Moves the playhead, and slip's shadow with it; the deck counts from zero again and drops its loop and pending
    /// events, but not its tempo.
    pub(super) fn seek_to(&mut self, index: usize, frame: f64) {
        let from = self.predicted(index, self.frame());
        let shadow = self.slots[index].shadow().map(|shadow| (shadow + frame - from).max(0.0));
        // The seek drops the worker's pending events; the deck keeps the tempo it was last given, sync's included.
        let tempo = DeckEvent::Tempo(self.slots[index].tempo);
        self.reposition(index, frame, false, shadow, Some(tempo));
    }

    /// Applies a performance event at once: a new epoch at the callback's position that keeps the loop, the pending
    /// events and slip's shadow, so it is heard within one device buffer.
    fn at_once(&mut self, index: usize, event: DeckEvent) {
        let (frame, shadow) = (self.predicted(index, self.frame()), self.slots[index].shadow());
        self.reposition(index, frame, true, shadow, Some(event));
    }

    /// The first beat the deck reaches at or after the render-ahead horizon, and the engine frame it reaches it at.
    fn next_beat(&self, index: usize) -> (f64, u64) {
        let slot = &self.slots[index];
        let grid = slot.grid.as_ref().expect("only a gridded deck quantizes");
        let horizon = self.frame() + TARGET_AHEAD as u64 + self.info.granted_frames as u64;
        let there = self.predicted(index, horizon);
        let beat = grid.beat(there).ceil();
        (beat, horizon + ((grid.at(beat) - there) / slot.ratio().max(0.01)).max(0.0).round() as u64)
    }

    /// Whether the deck moves forward at `frame`, so that a jump can wait for a beat.
    fn rolling_forward(&self, index: usize) -> bool {
        let slot = &self.slots[index];
        slot.transport.playing_at(self.frame()) && !slot.backwards()
    }

    pub(super) fn seek(&mut self, command: &Command, deck: Deck, to: SignedPosition, relative: bool, quantize: Option<bool>) {
        let Some(index) = self.loaded(command, deck) else { return };
        let slot = &self.slots[index];
        let quantize = quantize.unwrap_or(slot.quantize);
        if (quantize || matches!(to, SignedPosition::Beat(_))) && slot.grid.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the deck has no beat grid", Some(deck));
        }
        let now = self.predicted(index, self.frame());
        let target = if relative {
            match to {
                SignedPosition::Frame(p) => now + p.frame as f64,
                SignedPosition::Ms(p) => now + p.ms * slot.rate() / 1000.0,
                SignedPosition::Beat(p) => slot.grid.as_ref().map_or(now, |grid| grid.at(grid.beat(now) + p.beat)),
            }
        } else {
            match to.absolute().and_then(|position| slot.position_frames(position)) {
                Some(frame) => frame,
                None => return self.fail(command, ErrorCode::InvalidValue, "an absolute seek position is never negative".into()),
            }
        };
        self.slots[index].preview = None;
        if !quantize {
            self.seek_to(index, target);
            return self.ack(command);
        }
        let grid = self.slots[index].grid.clone().expect("checked above");
        let (here, there) = (grid.beat(now), grid.beat(target));
        // An absolute target snaps to the nearest beat; an offset is a whole number of beats.
        let to_beat = |from: f64| if relative { from + (there - here).round() } else { there.round() };
        if self.rolling_forward(index) {
            let (beat, frame) = self.next_beat(index);
            self.deck_event(index, frame, DeckEvent::BeatJump { from: beat, to: to_beat(beat) });
            return self.ack_at(command, frame);
        }
        self.seek_to(index, grid.at(to_beat(here)));
        self.ack(command);
    }

    pub(super) fn jog(&mut self, command: &Command, deck: Deck, delta: f64, mode: Option<JogMode>) {
        let Some(index) = self.loaded(command, deck) else { return };
        let playing = self.slots[index].transport.playing_at(self.frame());
        let bend = match mode.unwrap_or(JogMode::Auto) {
            JogMode::Scratch => return self.refuse(command, "deck.jog in scratch mode"),
            JogMode::Bend => true,
            JogMode::Search => false,
            JogMode::Auto => playing,
        };
        let rate = self.slots[index].rate();
        if bend {
            if let Some(worker) = &self.slots[index].worker {
                worker.bend(delta * BEND_MS_PER_TICK * rate / 1000.0);
            }
        } else {
            let target = self.predicted(index, self.frame()) + delta * SEARCH_MS_PER_TICK * rate / 1000.0;
            self.seek_to(index, target);
        }
        self.ack(command);
    }

    fn ramp_plan(&self, index: usize, ramp: Ramp, target: f64) -> RampPlan {
        let slot = &self.slots[index];
        match ramp {
            Ramp::Frames(r) => RampPlan { frames: r.frames.get(), curve: r.curve.unwrap_or(RampCurve::Linear) },
            Ramp::Beats(r) => RampPlan { frames: ((r.beats.get() * 60.0 * self.rate as f64 / (slot.bpm * target)).round() as u64).max(1), curve: r.curve.unwrap_or(RampCurve::Linear) },
        }
    }

    pub(super) fn tempo(&mut self, command: &Command, deck: Deck, ratio: Option<f64>, bpm: Option<f64>, ramp: Option<Ramp>, at: Option<u64>) {
        let Some(index) = self.loaded(command, deck) else { return };
        if self.slots[index].grid.is_none() && (bpm.is_some() || matches!(ramp, Some(Ramp::Beats(_)))) {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "a deck without a beat grid has no bpm and no beats", Some(deck));
        }
        let wanted = ratio.or(bpm.map(|bpm| bpm / self.slots[index].bpm)).unwrap_or(1.0);
        let Ok(target) = TempoRatio::try_from(wanted) else {
            return self.fail(command, ErrorCode::InvalidValue, format!("a tempo ratio of {wanted:.3} is outside 0.5 to 2"));
        };
        let frame = at.unwrap_or(self.frame());
        let plan = ramp.map(|ramp| self.ramp_plan(index, ramp, target.get()));
        self.slots[index].sync = SyncMode::Off;
        self.slots[index].sync_to = None;
        self.slots[index].sync_clock = false;
        self.apply_tempo(index, frame, target.get(), plan);
        self.ack_at(command, frame);
    }

    /// Sets a deck's tempo, and that of the decks that follow it.
    pub(super) fn apply_tempo(&mut self, index: usize, frame: u64, target: f64, plan: Option<RampPlan>) {
        self.slots[index].tempo = target;
        let event = match plan {
            Some(plan) => DeckEvent::Ramp { to: target, frames: plan.frames, curve: plan.curve },
            None => DeckEvent::Tempo(target),
        };
        self.deck_event(index, frame, event);
        let effective = target * self.slots[index].bpm;
        for follower in 0..DECKS {
            let slot = &self.slots[follower];
            if follower != index && slot.worker.is_some() && slot.sync != SyncMode::Off && slot.sync_to == Some(index) {
                let ratio = (effective / slot.bpm).clamp(0.5, 2.0);
                self.apply_tempo(follower, frame, ratio, plan);
            }
        }
        if !self.slots[index].sync_clock {
            self.lead_clock(index, frame, effective, plan);
        }
    }

    pub(super) fn sync(&mut self, command: &Command, deck: Deck, mode: SyncMode, to: Option<SyncTarget>) {
        let Some(index) = self.loaded(command, deck) else { return };
        if mode == SyncMode::Off {
            self.slots[index].sync = SyncMode::Off;
            self.slots[index].sync_to = None;
            return self.ack(command);
        }
        if self.slots[index].grid.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "a deck without a beat grid cannot sync", Some(deck));
        }
        let now = self.frame();
        let master = match to {
            Some(SyncTarget::Deck(other)) => Some(other.get() as usize - 1),
            _ => {
                let others = || (0..DECKS).filter(|other| *other != index && self.slots[*other].worker.is_some() && self.slots[*other].grid.is_some());
                others().find(|other| self.slots[*other].transport.playing_at(now)).or_else(|| others().next())
            }
        };
        let Some(master) = master.filter(|master| *master != index) else {
            return self.fail(command, ErrorCode::InvalidValue, "there is no other deck to sync to".into());
        };
        if self.slots[master].worker.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::DeckEmpty, "the deck to sync to has no track", Some(deck_of(master)));
        }
        if self.slots[master].grid.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the deck to sync to has no beat grid", Some(deck_of(master)));
        }
        let (mut leader, mut hops) = (Some(master), 0);
        while let Some(deck) = leader {
            if deck == index || hops > DECKS {
                return self.fail(command, ErrorCode::InvalidValue, "decks cannot sync to each other in a circle".into());
            }
            leader = self.slots[deck].sync_to;
            hops += 1;
        }
        let ratio = self.slots[master].tempo * self.slots[master].bpm / self.slots[index].bpm;
        if !(0.5..=2.0).contains(&ratio) {
            return self.fail(command, ErrorCode::InvalidValue, format!("syncing would need a tempo ratio of {ratio:.3}, outside 0.5 to 2"));
        }
        self.slots[index].sync = mode;
        self.slots[index].sync_to = Some(master);
        self.slots[index].sync_clock = false;
        self.apply_tempo(index, now, ratio, None);
        self.align_phase(index, now);
        self.ack(command);
    }

    /// Moves a deck to the beat phase of the deck (or the clock) it follows: a playing deck jumps at the next block, a
    /// paused one seeks.
    pub(super) fn align_phase(&mut self, index: usize, frame: u64) {
        if self.slots[index].sync != SyncMode::Phase {
            return;
        }
        let Some(grid) = self.slots[index].grid.clone() else { return };
        let playing = self.slots[index].transport.playing_at(frame);
        let consumed = self.slots[index].transport.consumed_at(frame);
        let extra = if playing { next_block(consumed) - consumed } else { 0 };
        let position = self.predicted(index, frame) + self.slots[index].ratio() * extra as f64;
        let fraction = if self.slots[index].sync_clock {
            let Some(fraction) = self.clock_fraction(index, frame + extra) else { return };
            fraction
        } else {
            let Some(master) = self.slots[index].sync_to else { return };
            let Some(master_grid) = self.slots[master].grid.clone().filter(|_| self.slots[master].transport.playing_at(frame)) else { return };
            master_grid.beat(self.predicted(master, frame + extra)).rem_euclid(1.0)
        };
        let target = (grid.beat(position) - fraction).round() + fraction;
        let landing = grid.at(target.max(0.0)).clamp(0.0, self.slots[index].frames());
        if (landing - position).abs() <= 2.0 {
            return;
        }
        if playing {
            self.deck_event(index, frame, DeckEvent::Jump(landing));
            // The clock servo measures the phase only once the jump is heard.
            let heard = self.frame() + TARGET_AHEAD as u64 + self.info.granted_frames as u64 + BLOCK as u64;
            let slot = &mut self.slots[index];
            slot.bend_until = slot.bend_until.max(heard);
        } else {
            self.seek_to(index, landing);
        }
    }

    pub(super) fn sync_locked(&self, index: usize) -> bool {
        let slot = &self.slots[index];
        if slot.sync_clock {
            return slot.sync != SyncMode::Off && slot.worker.is_some() && self.clock_locked(index);
        }
        let Some(master) = slot.sync_to.map(|master| &self.slots[master]).filter(|master| slot.sync != SyncMode::Off && master.worker.is_some()) else { return false };
        let (own, leading) = (slot.ratio() * slot.bpm, master.ratio() * master.bpm);
        if (own - leading).abs() > 0.001 * leading {
            return false;
        }
        let difference = (slot.beat(slot.position()) - master.beat(master.position())).rem_euclid(1.0);
        slot.sync == SyncMode::Tempo || difference.min(1.0 - difference) < 0.03
    }

    pub(super) fn cue_key(&mut self, command: &Command, deck: Deck, action: CueAction) {
        let Some(index) = self.loaded(command, deck) else { return };
        let now = self.frame();
        match action {
            CueAction::Set => {
                self.slots[index].cue_point = self.predicted(index, now);
                self.ack(command);
                return self.cues_changed(index);
            }
            CueAction::Press => {
                let playing = self.slots[index].transport.playing_at(now);
                self.seek_to(index, self.slots[index].cue_point);
                if playing {
                    self.pause_now(index);
                    self.slots[index].preview = None;
                } else {
                    self.play_now(index);
                    self.slots[index].preview = Some(Preview::Cue);
                }
            }
            CueAction::Release => {
                if self.slots[index].preview == Some(Preview::Cue) {
                    self.pause_now(index);
                    self.seek_to(index, self.slots[index].cue_point);
                    self.slots[index].preview = None;
                }
            }
        }
        self.ack(command);
    }

    pub(super) fn hotcue_set(&mut self, command: &Command, deck: Deck, cue: usize, position: Option<Position>) {
        let Some(index) = self.loaded(command, deck) else { return };
        let frame = match position {
            None => self.predicted(index, self.frame()),
            Some(position) => match self.slots[index].position_frames(position) {
                Some(frame) => frame,
                None => return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the deck has no beat grid", Some(deck)),
            },
        };
        self.slots[index].hotcues[cue] = Some(frame.clamp(0.0, self.slots[index].frames()));
        self.ack(command);
        self.cues_changed(index);
    }

    pub(super) fn hotcue_clear(&mut self, command: &Command, deck: Deck, cue: usize) {
        let Some(index) = self.loaded(command, deck) else { return };
        self.slots[index].hotcues[cue] = None;
        self.ack(command);
        self.cues_changed(index);
    }

    pub(super) fn hotcue_trigger(&mut self, command: &Command, deck: Deck, cue: usize, action: PressAction) {
        let Some(index) = self.loaded(command, deck) else { return };
        let now = self.frame();
        let slot = &self.slots[index];
        let (playing, hold, quantized, held, preview) = (slot.transport.playing_at(now), slot.slip, slot.quantize && slot.grid.is_some(), slot.held, slot.preview);
        match (action, slot.hotcues[cue]) {
            (PressAction::Press, None) => {
                self.slots[index].hotcues[cue] = Some(self.predicted(index, now));
                self.ack(command);
                return self.cues_changed(index);
            }
            (PressAction::Press, Some(frame)) if playing => {
                if hold {
                    self.slots[index].held = Some(cue);
                }
                if quantized && self.rolling_forward(index) {
                    let target = self.slots[index].beat(frame);
                    let (beat, at) = self.next_beat(index);
                    self.deck_event(index, at, DeckEvent::HotCue { landing: Landing::Beats { from: beat, to: target }, hold });
                    return self.ack_at(command, at);
                }
                if hold {
                    self.at_once(index, DeckEvent::HotCue { landing: Landing::Frame(frame), hold });
                } else {
                    self.seek_to(index, frame);
                }
            }
            (PressAction::Press, Some(frame)) => {
                self.seek_to(index, frame);
                self.play_now(index);
                self.slots[index].preview = Some(Preview::Hot(cue));
            }
            (PressAction::Release, _) if held == Some(cue) => {
                self.slots[index].held = None;
                self.at_once(index, DeckEvent::HotRelease);
            }
            (PressAction::Release, Some(frame)) => {
                if preview == Some(Preview::Hot(cue)) {
                    self.pause_now(index);
                    self.seek_to(index, frame);
                    self.slots[index].preview = None;
                }
            }
            (PressAction::Release, None) => {}
        }
        self.ack(command);
    }

    /// `deck.loop.set`: without `start` the loop starts where the deck is, on the nearest beat with `deck.quantize`.
    pub(super) fn loop_set(&mut self, command: &Command, deck: Deck, at: Option<u64>, beats: f64, start: Option<Position>, enable: bool) {
        let Some(index) = self.gridded(command, deck) else { return };
        let slot = &self.slots[index];
        let start = match start {
            Some(position) => slot.position_frames(position),
            None if slot.quantize => {
                let grid = slot.grid.as_ref().expect("checked above");
                Some(grid.at(grid.beat(self.predicted(index, at.unwrap_or(self.frame()))).round()).max(0.0))
            }
            None => None,
        };
        self.loop_command(command, deck, at, DeckEvent::LoopSet { beats, start, enable });
    }

    /// A loop command, which a gridless deck refuses.
    pub(super) fn loop_command(&mut self, command: &Command, deck: Deck, at: Option<u64>, event: DeckEvent) {
        if !matches!(event, DeckEvent::LoopClear) && self.gridded(command, deck).is_none() {
            return;
        }
        self.deck_event_command(command, deck, at, event, |_| {});
    }

    pub(super) fn saved_loop_set(&mut self, command: &Command, deck: Deck, saved: usize, value: Option<SavedLoop>) {
        let Some(index) = self.gridded(command, deck) else { return };
        let slot = &mut self.slots[index];
        slot.saved_loops[saved] = match value {
            None => None,
            Some(value) => {
                let grid = slot.grid.clone().expect("checked above");
                let start = slot.position_frames(value.start).expect("a gridded deck finds every position").clamp(0.0, slot.frames());
                Some((start, grid.at(grid.beat(start) + value.beats.get())))
            }
        };
        self.ack(command);
        self.cues_changed(index);
    }

    /// `deck.loop.recall`: sets the saved loop, activates it and jumps to its start (on the next beat with quantize).
    pub(super) fn saved_loop_recall(&mut self, command: &Command, deck: Deck, saved: usize) {
        let Some(index) = self.gridded(command, deck) else { return };
        let slot = &self.slots[index];
        let Some((start, end)) = slot.saved_loops[saved] else {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, &format!("saved loop {} is empty", saved + 1), Some(deck));
        };
        let beats = (slot.beat(end) - slot.beat(start)).clamp(0.0625, 64.0);
        let set = DeckEvent::LoopSet { beats, start: Some(start), enable: true };
        if slot.quantize && self.rolling_forward(index) {
            let target = slot.beat(start);
            let (beat, at) = self.next_beat(index);
            self.deck_event(index, at, set);
            self.deck_event(index, at, DeckEvent::HotCue { landing: Landing::Beats { from: beat, to: target }, hold: false });
            return self.ack_at(command, at);
        }
        self.seek_to(index, start);
        let now = self.frame();
        self.deck_event(index, now, set);
        self.ack(command);
    }

    pub(super) fn quantize(&mut self, command: &Command, deck: Deck, on: bool) {
        let index = deck.get() as usize - 1;
        if on && self.slots[index].worker.is_some() && self.slots[index].grid.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "a deck without a beat grid cannot quantize", Some(deck));
        }
        self.slots[index].quantize = on;
        self.ack(command);
    }

    /// `deck.slip`: a deck setting that also holds without a track; with one it takes effect at the deck's frame.
    pub(super) fn slip(&mut self, command: &Command, deck: Deck, at: Option<u64>, on: bool) {
        let index = deck.get() as usize - 1;
        let frame = at.unwrap_or(self.frame());
        self.deck_event(index, frame, DeckEvent::Slip(on));
        self.slots[index].slip = on;
        self.ack_at(command, frame);
    }

    /// `deck.reverse` and `deck.censor`: at once without `at` (a new epoch from the callback's position), at the deck's
    /// frame with it.
    pub(super) fn reverse(&mut self, command: &Command, deck: Deck, at: Option<u64>, on: bool, censor: bool) {
        let Some(index) = self.loaded(command, deck) else { return };
        let event = if censor { DeckEvent::Censor(on) } else { DeckEvent::Reverse(on) };
        let slot = &mut self.slots[index];
        if censor {
            slot.censor = on;
        } else {
            slot.reverse = on;
        }
        match at {
            Some(frame) => {
                self.deck_event(index, frame, event);
                self.ack_at(command, frame);
            }
            None => {
                self.at_once(index, event);
                self.ack(command);
            }
        }
    }

    /// Sends the deck's cue point, hot cues and saved loops, for the caller to keep.
    pub(super) fn cues_changed(&mut self, index: usize) {
        let slot = &self.slots[index];
        let hot_cues = slot.hotcues.iter().enumerate().filter_map(|(at, frame)| frame.map(|frame| (at, slot.mark(frame)))).map(|(at, mark)| HotCueMark { index: CueIndex::try_from(at as u8 + 1).expect("16 hot cues"), beat: mark.beat, ms: mark.ms }).collect();
        let saved_loops = match &slot.grid {
            None => Vec::new(),
            Some(grid) => slot
                .saved_loops
                .iter()
                .enumerate()
                .filter_map(|(at, saved)| saved.map(|saved| (at, saved)))
                .map(|(at, (start, end))| SavedLoopMark {
                    index: SavedIndex::try_from(at as u8 + 1).expect("8 saved loops"),
                    start_beat: non_negative(grid.beat(start)),
                    start_ms: non_negative(start * 1000.0 / slot.rate),
                    beats: LoopBeats::try_from((grid.beat(end) - grid.beat(start)).clamp(0.0625, 64.0)).expect("the beats were clamped"),
                })
                .collect(),
        };
        let cue_point = slot.mark(slot.cue_point);
        self.emit(EventBody::DeckCuesChanged { deck: deck_of(index), cue_point, hot_cues, saved_loops });
    }
}
