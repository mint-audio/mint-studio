//! `schedule.cancel`: which commands accepted with a future `at` are still waiting, and putting back what the control
//! side assumed when it accepted one that is withdrawn.
use super::*;

/// The command with `at` being accepted: the token its op and deck events carry, and whether the callback holds it.
pub(super) struct Scheduling {
    pub token: u64,
    pub frame: Option<u64>,
    pub mixer: bool,
}

/// A command accepted with `at`, until it takes effect or is withdrawn.
pub(super) struct Scheduled {
    seq: u64,
    client: Client,
    tag: Option<Id>,
    frame: u64,
    /// The callback holds it and acks it when it fires; otherwise only deck workers do, and it was acked on acceptance.
    mixer: bool,
    /// It waits for a clock time, so `frame` is only where the clock was expected to reach it.
    clock: bool,
    cancelling: bool,
    undo: Undo,
}

/// What accepting the command changed on the control side.
struct Undo {
    /// The transport change of a `deck.play` or `deck.pause`: deck, frame, playing.
    transport: Option<(usize, u64, bool)>,
    /// The remembered control, its value before and the value the command gave it.
    setting: Option<(Setting, Option<ControlValue>, ControlValue)>,
    /// Decks whose mirror the command changed, before and after.
    decks: Vec<(usize, Mirror, Mirror)>,
    /// Effect slots (rack, slot) whose unit the command changed, before and after, and the slot's parameter values
    /// before, which a new unit cleared.
    units: Vec<((usize, usize), Unit, Unit, Vec<(Setting, ControlValue)>)>,
}

type Unit = Option<(FxUnitId, u8)>;

/// What the control side reports of a deck that a scheduled command changes on acceptance.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Mirror {
    tempo: f64,
    keylock: bool,
    pitch: f64,
    sync: SyncMode,
    sync_to: Option<usize>,
    sync_clock: bool,
    slip: bool,
    reverse: bool,
    censor: bool,
}

impl Mirror {
    fn of(slot: &Slot) -> Self {
        Self { tempo: slot.tempo, keylock: slot.keylock, pitch: slot.pitch, sync: slot.sync, sync_to: slot.sync_to, sync_clock: slot.sync_clock, slip: slot.slip, reverse: slot.reverse, censor: slot.censor }
    }

    /// Puts back each field the command changed that nothing has changed since.
    fn revert(slot: &mut Slot, before: Self, after: Self) {
        if slot.tempo == after.tempo {
            slot.tempo = before.tempo;
        }
        if slot.keylock == after.keylock {
            slot.keylock = before.keylock;
        }
        if slot.pitch == after.pitch {
            slot.pitch = before.pitch;
        }
        if slot.slip == after.slip {
            slot.slip = before.slip;
        }
        if slot.reverse == after.reverse {
            slot.reverse = before.reverse;
        }
        if slot.censor == after.censor {
            slot.censor = before.censor;
        }
        if slot.sync == after.sync && slot.sync_to == after.sync_to && slot.sync_clock == after.sync_clock {
            slot.sync = before.sync;
            slot.sync_to = before.sync_to;
            slot.sync_clock = before.sync_clock;
        }
    }
}

/// The control side as it was before the command was accepted.
pub(super) struct Before {
    decks: [Mirror; DECKS],
    units: [[Unit; FX_SLOTS]; RACKS],
    /// Every effect parameter set so far.
    params: Vec<(Setting, ControlValue)>,
    setting: Option<(Setting, Option<ControlValue>)>,
}

/// Whether a remembered setting is a parameter of the effect slot `slot` of rack `rack` (the decks, then the master).
fn of_slot(rack: usize, slot: usize, key: &Setting) -> bool {
    match *key {
        (Kind::FxParam, deck, at, _) => deck == rack && at == slot,
        (Kind::MasterFxParam, _, at, _) => rack == DECKS && at == slot,
        _ => false,
    }
}

/// A withdrawn deck-timeline command is reported for this long after its frame, as the worker's answer can lag.
const REPORT_GRACE_SECONDS: u64 = 1;

impl Engine {
    pub(super) fn begin_scheduling(&mut self, body: &CommandBody) -> Before {
        let token = self.take_token();
        self.scheduling = Some(Scheduling { token, frame: None, mixer: false });
        let setting = Self::setting_of(body).map(|(key, _)| (key, self.settings.get(&key).cloned()));
        let params = self.settings.iter().filter(|((kind, ..), _)| matches!(kind, Kind::FxParam | Kind::MasterFxParam)).map(|(key, value)| (*key, value.clone())).collect();
        Before { decks: std::array::from_fn(|index| Mirror::of(&self.slots[index])), units: self.units.clone(), params, setting }
    }

    pub(super) fn end_scheduling(&mut self, command: &Command, before: Before, accepted: bool) {
        let Some(Scheduling { token, frame: Some(frame), mixer }) = self.scheduling.take() else { return };
        if !accepted {
            return;
        }
        let transport = match command.body {
            CommandBody::DeckPlay { deck } => Some((deck.get() as usize - 1, frame, true)),
            CommandBody::DeckPause { deck } | CommandBody::DeckFxRelease { deck, .. } => Some((deck.get() as usize - 1, frame + FADE_FRAMES, false)),
            _ => None,
        };
        let setting = before.setting.and_then(|(key, was)| self.settings.get(&key).map(|now| (key, was, now.clone())));
        let decks = (0..DECKS).filter_map(|index| Some((index, before.decks[index], Mirror::of(&self.slots[index]))).filter(|(_, was, now)| was != now)).collect();
        let units = (0..RACKS)
            .flat_map(|rack| (0..FX_SLOTS).map(move |slot| (rack, slot)))
            .filter(|&(rack, slot)| before.units[rack][slot] != self.units[rack][slot])
            .map(|(rack, slot)| {
                let params = before.params.iter().filter(|(key, _)| of_slot(rack, slot, key)).cloned().collect();
                ((rack, slot), before.units[rack][slot].clone(), self.units[rack][slot].clone(), params)
            })
            .collect();
        let undo = Undo { transport, setting, decks, units };
        let clock = matches!(command.at, Some(At::Clock(_)));
        self.scheduled.insert(token, Scheduled { seq: command.seq, client: command.client, tag: command.tag.clone(), frame, mixer, clock, cancelling: false, undo });
    }

    /// A play or pause that waited for a clock time fired at `frame`, which the deck's transport mirror takes.
    pub(super) fn settle_transport(&mut self, token: u64, frame: u64) {
        let Some(Scheduled { clock: true, undo: Undo { transport: Some((index, expected, playing)), .. }, .. }) = self.scheduled.get(&token) else { return };
        let (index, expected, playing) = (*index, *expected, *playing);
        let actual = if playing { frame } else { frame + FADE_FRAMES };
        let transport = &mut self.slots[index].transport;
        if let Some(at) = transport.plan.iter().position(|change| *change == (expected, playing)) {
            transport.plan.remove(at);
            transport.set(actual, playing);
        }
    }

    pub(super) fn schedule_cancel(&mut self, command: &Command, filter: &ScheduleMatch) {
        let now = self.frame();
        let matched: Vec<(u64, bool)> = self.scheduled.iter().filter(|(_, s)| !s.cancelling && (s.frame > now || s.clock) && filter.matches(s.client, s.tag.as_ref())).map(|(token, s)| (*token, s.mixer)).collect();
        let (withdrawn, kept): (Vec<Command>, Vec<Command>) = std::mem::take(&mut self.clock.deferred).into_iter().partition(|deferred| filter.matches(deferred.client, deferred.tag.as_ref()));
        self.clock.deferred = kept;
        for (token, mixer) in matched {
            if mixer {
                if !self.raw(None, Op::Cancel { token }) {
                    return self.fail(command, ErrorCode::QueueFull, "the audio thread is not reading commands".into());
                }
            } else {
                self.cancel_deck_events(token);
            }
            if let Some(scheduled) = self.scheduled.get_mut(&token) {
                scheduled.cancelling = true;
            }
        }
        self.ack(command);
        for deferred in withdrawn {
            self.emit(EventBody::ScheduleCancelled { seq: deferred.seq, client: deferred.client, tag: deferred.tag });
        }
    }

    fn cancel_deck_events(&self, token: u64) {
        for worker in self.slots.iter().filter_map(|slot| slot.worker.as_ref()) {
            worker.cancel(token);
        }
    }

    /// The callback (`from_mixer`) or a deck worker has withdrawn what it held of a command.
    pub(super) fn withdrawn(&mut self, token: u64, from_mixer: bool) {
        // A worker dropping the deck events of a command the callback holds is not the command being withdrawn.
        if self.scheduled.get(&token).is_none_or(|scheduled| scheduled.mixer != from_mixer) {
            return;
        }
        let Some(scheduled) = self.scheduled.remove(&token) else { return };
        if scheduled.mixer {
            self.cancel_deck_events(token);
        }
        let Undo { transport, setting, decks, units } = scheduled.undo;
        for ((rack, slot), was, set, params) in units {
            if self.units[rack][slot] == set {
                self.units[rack][slot] = was;
                for (key, value) in params {
                    self.settings.entry(key).or_insert(value);
                }
            }
        }
        if let Some((index, frame, playing)) = transport {
            let plan = &mut self.slots[index].transport.plan;
            if let Some(at) = plan.iter().position(|change| *change == (frame, playing)) {
                plan.remove(at);
            }
        }
        if let Some((key, was, set)) = setting {
            if self.settings.get(&key) == Some(&set) {
                match was {
                    Some(value) => self.settings.insert(key, value),
                    None => self.settings.remove(&key),
                };
            }
        }
        for (index, was, set) in decks {
            Mirror::revert(&mut self.slots[index], was, set);
        }
        self.emit(EventBody::ScheduleCancelled { seq: scheduled.seq, client: scheduled.client, tag: scheduled.tag });
    }

    /// Drops deck-timeline commands whose frame is long past; the callback answers for the others.
    pub(super) fn forget_scheduled(&mut self) {
        let horizon = self.frame().saturating_sub(REPORT_GRACE_SECONDS * self.rate as u64);
        self.scheduled.retain(|_, scheduled| scheduled.mixer || scheduled.frame > horizon);
    }
}
