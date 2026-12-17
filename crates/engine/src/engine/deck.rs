//! Transport, tempo, sync, loops and cues: everything that moves a deck's playhead.
use super::*;

#[derive(Clone, Copy)]
struct RampPlan {
    frames: u64,
    curve: RampCurve,
}

impl Slot {
    pub(super) fn position_frames_with(&self, position: Position, rate: f64) -> f64 {
        match position {
            Position::Frame(p) => p.frame as f64,
            Position::Ms(p) => p.ms.get() * rate / 1000.0,
            Position::Beat(p) => self.grid.as_ref().map_or(0.0, |grid| grid.at(p.beat.get())),
        }
    }

    pub(super) fn position_frames(&self, position: Position) -> f64 {
        self.position_frames_with(position, self.rate())
    }
}

impl Engine {
    /// Where `at` falls on the engine's clock. A beat of a playing deck is resolved now, at the deck's current ratio.
    pub(super) fn resolve_at(&mut self, command: &Command) -> Result<Option<u64>, ()> {
        match command.at {
            None => Ok(None),
            Some(At::Frame(at)) => Ok(Some(at.frame)),
            Some(At::Beat(at)) => {
                let index = at.deck.get() as usize - 1;
                let now = self.frame();
                let slot = &self.slots[index];
                let Some(grid) = slot.grid.as_ref().filter(|_| slot.worker.is_some()) else {
                    self.error(Some(command.seq), Some(command.client), ErrorCode::DeckEmpty, "the deck has no track", Some(at.deck));
                    return Err(());
                };
                if !slot.transport.playing_at(now) {
                    self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "a beat of a deck that is not playing never arrives", Some(at.deck));
                    return Err(());
                }
                let ahead = (grid.at(at.beat.get()) - self.predicted(index, now)) / slot.ratio().max(0.1);
                Ok(Some(now + ahead.max(0.0).round() as u64))
            }
        }
    }

    /// Where the deck will be at an engine frame, if its tempo stays as it is and it does not loop.
    pub(super) fn predicted(&self, index: usize, frame: u64) -> f64 {
        let slot = &self.slots[index];
        let moved = slot.transport.consumed_at(frame) as f64 - slot.transport.consumed_at(self.frame()) as f64;
        (slot.position() + slot.ratio() * moved).clamp(0.0, slot.frames())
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

    /// Moves the playhead; the deck counts from zero again.
    pub(super) fn seek_to(&mut self, index: usize, frame: f64) {
        let now = self.frame();
        let slot = &mut self.slots[index];
        slot.target = frame.clamp(0.0, slot.frames());
        slot.epoch += 1;
        slot.waiting = None;
        slot.transport.restart(now);
        if let Some(worker) = &slot.worker {
            worker.seek(slot.epoch, slot.target);
        }
        let epoch = slot.epoch;
        self.raw(None, Op::Seek { deck: index, epoch });
    }

    pub(super) fn seek(&mut self, command: &Command, deck: Deck, to: SignedPosition, relative: bool) {
        let Some(index) = self.loaded(command, deck) else { return };
        let slot = &self.slots[index];
        let target = if relative {
            let now = self.predicted(index, self.frame());
            match to {
                SignedPosition::Frame(p) => now + p.frame as f64,
                SignedPosition::Ms(p) => now + p.ms * slot.rate() / 1000.0,
                SignedPosition::Beat(p) => slot.grid.as_ref().map_or(now, |grid| grid.at(grid.beat(now) + p.beat)),
            }
        } else {
            match to.absolute() {
                Some(position) => slot.position_frames(position),
                None => return self.fail(command, ErrorCode::InvalidValue, "an absolute seek position is never negative".into()),
            }
        };
        self.slots[index].preview = None;
        self.seek_to(index, target);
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
        let wanted = ratio.or(bpm.map(|bpm| bpm / self.slots[index].bpm)).unwrap_or(1.0);
        let Ok(target) = TempoRatio::try_from(wanted) else {
            return self.fail(command, ErrorCode::InvalidValue, format!("a tempo ratio of {wanted:.3} is outside 0.5 to 2"));
        };
        let frame = at.unwrap_or(self.frame());
        let plan = ramp.map(|ramp| self.ramp_plan(index, ramp, target.get()));
        self.slots[index].sync = SyncMode::Off;
        self.slots[index].sync_to = None;
        self.apply_tempo(index, frame, target.get(), plan);
        self.ack_at(command, frame);
    }

    /// Sets a deck's tempo, and that of the decks that follow it.
    fn apply_tempo(&mut self, index: usize, frame: u64, target: f64, plan: Option<RampPlan>) {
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
    }

    pub(super) fn sync(&mut self, command: &Command, deck: Deck, mode: SyncMode, to: Option<SyncTarget>) {
        let Some(index) = self.loaded(command, deck) else { return };
        if mode == SyncMode::Off {
            self.slots[index].sync = SyncMode::Off;
            self.slots[index].sync_to = None;
            return self.ack(command);
        }
        let now = self.frame();
        let master = match to {
            Some(SyncTarget::Deck(other)) => Some(other.get() as usize - 1),
            _ => {
                let others = || (0..DECKS).filter(|other| *other != index && self.slots[*other].worker.is_some());
                others().find(|other| self.slots[*other].transport.playing_at(now)).or_else(|| others().next())
            }
        };
        let Some(master) = master.filter(|master| *master != index) else {
            return self.fail(command, ErrorCode::InvalidValue, "there is no other deck to sync to".into());
        };
        if self.slots[master].worker.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::DeckEmpty, "the deck to sync to has no track", Some(deck_of(master)));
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
        self.apply_tempo(index, now, ratio, None);
        self.align_phase(index, now);
        self.ack(command);
    }

    /// Moves a deck to the beat phase of the deck it follows: a playing deck jumps at the next block, a paused one seeks.
    pub(super) fn align_phase(&mut self, index: usize, frame: u64) {
        let Some(master) = self.slots[index].sync_to else { return };
        if self.slots[index].sync != SyncMode::Phase || !self.slots[master].transport.playing_at(frame) {
            return;
        }
        let (Some(grid), Some(master_grid)) = (self.slots[index].grid.clone(), self.slots[master].grid.clone()) else { return };
        let playing = self.slots[index].transport.playing_at(frame);
        let consumed = self.slots[index].transport.consumed_at(frame);
        let extra = if playing { next_block(consumed) - consumed } else { 0 };
        let position = self.predicted(index, frame) + self.slots[index].ratio() * extra as f64;
        let beat = master_grid.beat(self.predicted(master, frame + extra));
        let fraction = beat - beat.floor();
        let target = (grid.beat(position) - fraction).round() + fraction;
        let landing = grid.at(target.max(0.0)).clamp(0.0, self.slots[index].frames());
        if (landing - position).abs() <= 2.0 {
            return;
        }
        if playing {
            self.deck_event(index, frame, DeckEvent::Jump(landing));
        } else {
            self.seek_to(index, landing);
        }
    }

    pub(super) fn sync_locked(&self, index: usize) -> bool {
        let slot = &self.slots[index];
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
            CueAction::Set => self.slots[index].cue_point = self.predicted(index, now),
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
        let frame = position.map_or_else(|| self.predicted(index, self.frame()), |position| self.slots[index].position_frames(position));
        self.slots[index].hotcues[cue] = Some(frame.clamp(0.0, self.slots[index].frames()));
        self.ack(command);
    }

    pub(super) fn hotcue_clear(&mut self, command: &Command, deck: Deck, cue: usize) {
        let Some(index) = self.loaded(command, deck) else { return };
        self.slots[index].hotcues[cue] = None;
        self.ack(command);
    }

    pub(super) fn hotcue_trigger(&mut self, command: &Command, deck: Deck, cue: usize, action: PressAction) {
        let Some(index) = self.loaded(command, deck) else { return };
        let now = self.frame();
        match (action, self.slots[index].hotcues[cue]) {
            (PressAction::Press, None) => self.slots[index].hotcues[cue] = Some(self.predicted(index, now)),
            (PressAction::Press, Some(frame)) => {
                let playing = self.slots[index].transport.playing_at(now);
                self.seek_to(index, frame);
                if !playing {
                    self.play_now(index);
                    self.slots[index].preview = Some(Preview::Hot(cue));
                }
            }
            (PressAction::Release, Some(frame)) => {
                if self.slots[index].preview == Some(Preview::Hot(cue)) {
                    self.pause_now(index);
                    self.seek_to(index, frame);
                    self.slots[index].preview = None;
                }
            }
            (PressAction::Release, None) => {}
        }
        self.ack(command);
    }
}
