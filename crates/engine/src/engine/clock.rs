//! The master clock from the control side (feature `clock`): `clock.*`, `clock.state`, `at {clock}`, and decks synced
//! to the clock. The callback owns the clock; this side reads what it publishes and sends it commands.
use super::*;
use crate::clock::{Key, Snapshot};

const CLOCK_STATE_EVERY: Duration = Duration::from_micros(33_333);
/// A clock tempo change smaller than this is not reported on its own (the master deck's tempo is measured per block).
const BPM_CHANGE: f64 = 0.001;
/// A follower re-phases when its beat fraction is this far off the clock's, and counts as locked within `LOCKED`.
const PHASE_TOLERANCE: f64 = 0.01;
const LOCKED: f64 = 0.03;
/// A follower bends at most this much faster or slower (docs/engine-protocol.md, Jog).
const MAX_BEND: f64 = 0.1;

#[derive(Default)]
pub(super) struct ClockSide {
    /// `clock.source internal`, as last sent.
    internal: bool,
    taps: Vec<u64>,
    /// The last `clock.state` sent and when.
    last: Option<(Snapshot, Instant)>,
    /// Deck-timeline commands waiting for a clock time to come within the render-ahead window.
    pub deferred: Vec<Command>,
    /// Until this engine frame the followers glide with a ramp they were sent, and the servo leaves their tempo alone.
    ramp_until: u64,
}

/// `value` wrapped into `[-0.5, 0.5)`.
fn fraction_off(value: f64) -> f64 {
    (value + 0.5).rem_euclid(1.0) - 0.5
}

/// Whether a command is a deck-timeline command: with `at {clock}` it is resolved to a deck frame only once that frame
/// comes within the render-ahead window.
pub(super) fn deck_timeline(body: &CommandBody) -> Option<Deck> {
    match body {
        CommandBody::DeckTempo { deck, .. }
        | CommandBody::DeckKeylock { deck, .. }
        | CommandBody::DeckPitch { deck, .. }
        | CommandBody::DeckLoopSet { deck, .. }
        | CommandBody::DeckLoopActive { deck, .. }
        | CommandBody::DeckLoopResize { deck, .. }
        | CommandBody::DeckLoopMove { deck, .. }
        | CommandBody::DeckLoopRoll { deck, .. }
        | CommandBody::DeckLoopClear { deck }
        | CommandBody::DeckSlip { deck, .. }
        | CommandBody::DeckReverse { deck, .. }
        | CommandBody::DeckCensor { deck, .. } => Some(*deck),
        _ => None,
    }
}

impl Engine {
    /// The clock as the callback last published it.
    pub(super) fn snapshot(&self) -> Snapshot {
        self.telemetry.master_clock.read()
    }

    /// The clock's beat at an engine frame, if its tempo stays as it is.
    pub(super) fn clock_beat_at(&self, snapshot: &Snapshot, frame: u64) -> f64 {
        snapshot.beat + (frame as f64 - snapshot.frame as f64) * snapshot.bpm / (60.0 * self.rate as f64)
    }

    /// The callback's key for a clock time, and the engine frame it is expected at.
    pub(super) fn clock_key(&self, time: ClockTime) -> (Key, u64) {
        let snapshot = self.snapshot();
        let (key, beat) = match time {
            ClockTime::Beat(at) => (Key::Beat(at.beat.get()), Some(at.beat.get())),
            ClockTime::Bar(at) => (Key::Bar(at.bar), snapshot.bar_beat_of(at.bar)),
        };
        (key, beat.map_or(snapshot.frame, |beat| snapshot.frame_of(beat, self.rate)))
    }

    /// Takes a deck-timeline command with `at {clock}`: it waits on this side until its frame is near.
    pub(super) fn defer(&mut self, command: &Command, deck: Deck) {
        if self.loaded(command, deck).is_none() {
            return;
        }
        self.clock.deferred.push(command.clone());
    }

    /// Hands the deferred commands whose frame has come within the render-ahead window to the deck, at that frame.
    pub(super) fn release_deferred(&mut self) {
        if self.clock.deferred.is_empty() {
            return;
        }
        let now = self.frame();
        let horizon = now + TARGET_AHEAD as u64 + self.info.granted_frames as u64;
        let waiting = std::mem::take(&mut self.clock.deferred);
        for command in waiting {
            let Some(At::Clock(at)) = command.at else { continue };
            let (_, frame) = self.clock_key(at.clock);
            if frame > horizon {
                self.clock.deferred.push(command);
                continue;
            }
            self.late_release = frame < now;
            self.handle(Command { at: Some(At::Frame(AtFrame { frame: frame.max(now) })), ..command });
            self.late_release = false;
        }
    }

    pub(super) fn clock_set_tempo(&mut self, command: &Command, bpm: Option<f64>, beats_per_bar: Option<u8>, ramp: Option<Ramp>, at: Option<u64>) {
        if !self.clock.internal {
            return self.fail(command, ErrorCode::InvalidValue, "the clock follows the master deck; set the deck's tempo or switch the clock to internal".into());
        }
        let frames = match (ramp, bpm) {
            (Some(Ramp::Frames(r)), _) => Some((r.frames.get(), r.curve.unwrap_or(RampCurve::Linear))),
            (Some(Ramp::Beats(r)), Some(bpm)) => Some((((r.beats.get() * 60.0 * self.rate as f64 / bpm).round() as u64).max(1), r.curve.unwrap_or(RampCurve::Linear))),
            _ => None,
        };
        let frame = at.unwrap_or(self.frame());
        if let Some(bpm) = bpm {
            if let Some((length, _)) = frames {
                self.clock.ramp_until = frame + length + TARGET_AHEAD as u64;
            }
            // The decks that follow the clock glide with it from the same frame.
            for index in self.clock_followers() {
                let ratio = (bpm / self.slots[index].bpm).clamp(0.5, 2.0);
                let plan = frames.map(|(frames, curve)| deck::RampPlan { frames, curve });
                self.apply_tempo(index, frame, ratio, plan);
            }
        }
        self.send(command, None, at, Op::ClockTempo { bpm, beats_per_bar, ramp: frames });
    }

    pub(super) fn clock_tap(&mut self, command: &Command) {
        if !self.clock.internal {
            return self.fail(command, ErrorCode::InvalidValue, "clock.tap needs the internal clock".into());
        }
        let now = self.frame();
        let Some(mean) = grid::tapped(&mut self.clock.taps, now, self.rate as f64) else {
            return self.ack(command);
        };
        let bpm = ((60.0 / mean) * 100.0).round() / 100.0;
        if !(20.0..=400.0).contains(&bpm) {
            return self.fail(command, ErrorCode::InvalidValue, format!("the taps give {bpm} bpm, outside 20 to 400"));
        }
        for index in self.clock_followers() {
            let ratio = (bpm / self.slots[index].bpm).clamp(0.5, 2.0);
            self.apply_tempo(index, now, ratio, None);
        }
        self.send(command, None, None, Op::ClockTap { bpm, at: now });
    }

    pub(super) fn clock_nudge(&mut self, command: &Command, beats: f64) {
        if !self.clock.internal {
            return self.fail(command, ErrorCode::InvalidValue, "clock.nudge needs the internal clock; bend the master deck instead".into());
        }
        self.send(command, None, None, Op::ClockNudge(beats));
    }

    pub(super) fn clock_source(&mut self, command: &Command, source: ClockSource, deck: Option<Deck>) {
        let pinned = match deck {
            Some(deck) => {
                let Some(index) = self.gridded(command, deck) else { return };
                Some(index)
            }
            None => None,
        };
        let internal = source == ClockSource::Internal;
        self.clock.internal = internal;
        self.send(command, None, None, Op::ClockSource { internal, pinned });
    }

    /// The decks that follow the clock and do not lead it.
    fn clock_followers(&self) -> Vec<usize> {
        let master = self.snapshot().master;
        (0..DECKS).filter(|index| self.slots[*index].sync_clock && self.slots[*index].sync != SyncMode::Off && self.slots[*index].grid.is_some() && Some(*index) != master).collect()
    }

    /// The glide of a deck that leads the clock carries the decks that follow the clock with it.
    pub(super) fn lead_clock(&mut self, index: usize, frame: u64, effective_bpm: f64, plan: Option<deck::RampPlan>) {
        if self.snapshot().master != Some(index) {
            return;
        }
        if let Some(plan) = plan {
            self.clock.ramp_until = self.clock.ramp_until.max(frame + plan.frames + TARGET_AHEAD as u64);
        }
        for follower in self.clock_followers() {
            let ratio = (effective_bpm / self.slots[follower].bpm).clamp(0.5, 2.0);
            self.apply_tempo(follower, frame, ratio, plan);
        }
    }

    /// `deck.sync {mode, to: "master"}`: the deck follows the clock's tempo and, with `phase`, its beat fraction.
    pub(super) fn sync_master(&mut self, command: &Command, deck: Deck, mode: SyncMode) {
        let Some(index) = self.loaded(command, deck) else { return };
        if mode == SyncMode::Off {
            let slot = &mut self.slots[index];
            slot.sync = SyncMode::Off;
            slot.sync_to = None;
            slot.sync_clock = false;
            return self.ack(command);
        }
        if self.slots[index].grid.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "a deck without a beat grid cannot sync", Some(deck));
        }
        let snapshot = self.snapshot();
        let ratio = snapshot.bpm / self.slots[index].bpm;
        if !(0.5..=2.0).contains(&ratio) {
            return self.fail(command, ErrorCode::InvalidValue, format!("following the clock would need a tempo ratio of {ratio:.3}, outside 0.5 to 2"));
        }
        let now = self.frame();
        let slot = &mut self.slots[index];
        slot.sync = mode;
        slot.sync_to = None;
        slot.sync_clock = true;
        if snapshot.master != Some(index) {
            self.apply_tempo(index, now, ratio, None);
            self.align_phase(index, now);
        }
        self.ack(command);
    }

    /// The clock's beat fraction at `frame`, for a deck that follows it; none while the deck leads the clock.
    pub(super) fn clock_fraction(&self, index: usize, frame: u64) -> Option<f64> {
        let snapshot = self.snapshot();
        (snapshot.master != Some(index)).then(|| self.clock_beat_at(&snapshot, frame).rem_euclid(1.0))
    }

    /// Keeps the decks that follow the clock on it: their tempo follows the clock's, and a deck in `phase` that has
    /// drifted (a clock jump, a nudge, a new master) bends back by at most 10 %, never jumps.
    pub(super) fn follow_clock(&mut self) {
        let now = self.frame();
        for index in self.clock_followers() {
            let snapshot = self.snapshot();
            let slot = &self.slots[index];
            let target = (snapshot.bpm / slot.bpm).clamp(0.5, 2.0);
            if now >= self.clock.ramp_until && (slot.tempo - target).abs() > 1e-6 {
                self.apply_tempo(index, now, target, None);
            }
            let slot = &self.slots[index];
            if slot.sync != SyncMode::Phase || !slot.transport.playing_at(now) || slot.backwards() || now < slot.bend_until {
                continue;
            }
            let Some((deck_beat, clock_beat)) = self.phases(index) else { continue };
            let off = fraction_off(deck_beat - clock_beat);
            if off.abs() <= PHASE_TOLERANCE {
                continue;
            }
            let slot = &self.slots[index];
            let grid = slot.grid.as_ref().expect("a follower has a grid");
            let frames = -off * (grid.at(deck_beat + 1.0) - grid.at(deck_beat));
            let speed = slot.ratio().max(0.5);
            let until = now + TARGET_AHEAD as u64 + self.info.granted_frames as u64 + (frames.abs() / (MAX_BEND * speed)) as u64 + BLOCK as u64;
            if let Some(worker) = &slot.worker {
                worker.bend(frames);
            }
            self.slots[index].bend_until = until;
        }
    }

    /// The deck's beat and the clock's beat at the same engine frame (the end of the last callback).
    fn phases(&self, index: usize) -> Option<(f64, f64)> {
        let slot = &self.slots[index];
        let grid = slot.grid.as_ref()?;
        for _ in 0..4 {
            let before = self.snapshot();
            let position = slot.position();
            let after = self.snapshot();
            if before.frame == after.frame {
                return Some((grid.beat(position), after.beat));
            }
        }
        None
    }

    /// Whether a deck that follows the clock is on it: the master deck leads, so it always is.
    pub(super) fn clock_locked(&self, index: usize) -> bool {
        let slot = &self.slots[index];
        let snapshot = self.snapshot();
        if snapshot.master == Some(index) {
            return true;
        }
        let wanted = snapshot.bpm / slot.bpm;
        if !(0.5..=2.0).contains(&wanted) || (slot.ratio() * slot.bpm - snapshot.bpm).abs() > 0.001 * snapshot.bpm {
            return false;
        }
        slot.sync == SyncMode::Tempo || self.phases(index).is_some_and(|(deck, clock)| fraction_off(deck - clock).abs() < LOCKED)
    }

    /// `clock.state` on every tempo, source, master or epoch change, and 30 times a second.
    pub(super) fn clock_events(&mut self, now: Instant) {
        let snapshot = self.snapshot();
        let due = match &self.clock.last {
            None => true,
            Some((last, at)) => {
                (last.bpm - snapshot.bpm).abs() > BPM_CHANGE
                    || last.internal != snapshot.internal
                    || last.master != snapshot.master
                    || last.pinned != snapshot.pinned
                    || last.epoch != snapshot.epoch
                    || last.beats_per_bar != snapshot.beats_per_bar
                    || now - *at >= CLOCK_STATE_EVERY
            }
        };
        if !due || self.clock.last.is_some_and(|(last, _)| last == snapshot) {
            return;
        }
        self.clock.last = Some((snapshot, now));
        let body = EventBody::ClockState {
            bpm: Bpm::try_from(snapshot.bpm.clamp(20.0, 400.0)).expect("the clock's tempo is clamped"),
            beat: non_negative(snapshot.beat),
            bar: snapshot.bar,
            bar_beat: non_negative(snapshot.bar_beat()),
            beats_per_bar: BeatsPerBar::try_from(snapshot.beats_per_bar).expect("the clock's bar is in range"),
            source: if snapshot.internal { ClockSource::Internal } else { ClockSource::Deck },
            master_deck: snapshot.master.map(deck_of),
            pinned: snapshot.pinned.is_some(),
            epoch: snapshot.epoch,
        };
        self.events.push(Event { frame: snapshot.frame, body });
    }
}
