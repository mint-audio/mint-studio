//! `control.set` and the state subscriptions: the control catalog read and written through the commands behind it.
use super::*;
use crate::controls::{self, Entry, Kind};

const MAX_SUBSCRIPTIONS: usize = 16;

struct Subscription {
    every: Duration,
    last: Option<Instant>,
    sent: HashMap<usize, ControlValue>,
    /// The catalog entries the patterns match, in catalog order.
    matched: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Session {
    subscriptions: Vec<((Client, String), Subscription)>,
}

fn number(value: f64) -> ControlValue {
    ControlValue::Number(value)
}

fn name<T: serde::Serialize>(value: &T) -> ControlValue {
    ControlValue::Text(serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default())
}

impl Engine {
    /// Writes the control as the command it stands for, and answers as that command does.
    pub(super) fn control_set(&mut self, command: &Command, path: &ControlPath, value: &ControlValue) {
        let index = controls::index();
        let Some(entry) = index.by_path.get(path.as_str()).map(|at| &index.entries[*at]) else {
            return self.fail(command, ErrorCode::UnknownControl, format!("there is no control {}", path.as_str()));
        };
        if !served(entry.kind) {
            return self.refuse(command, path.as_str());
        }
        match entry.command(value) {
            Ok(body) => self.handle(Command { seq: command.seq, client: command.client, at: command.at, tag: command.tag.clone(), body }),
            Err((code, message)) => self.fail(command, code, message),
        }
    }

    /// Keeps what the callback is told, since the callback offers no way to ask it back.
    pub(super) fn remember(&mut self, body: &CommandBody) {
        if let Some((key, value)) = Self::setting_of(body) {
            self.settings.insert(key, value);
        }
    }

    /// The control a command sets, and its value.
    pub(super) fn setting_of(body: &CommandBody) -> Option<(Setting, ControlValue)> {
        match body {
            CommandBody::DeckStemGain { deck, stem, gain } => Some(((Kind::StemGain, deck.get() as usize - 1, stem.index(), 0), number(gain.get()))),
            CommandBody::DeckStemKill { deck, stem, on } => Some(((Kind::StemKill, deck.get() as usize - 1, stem.index(), 0), ControlValue::Bool(*on))),
            CommandBody::DeckStemSolo { deck, stem, on } => Some(((Kind::StemSolo, deck.get() as usize - 1, stem.index(), 0), ControlValue::Bool(*on))),
            CommandBody::DeckFxOn { deck, slot, on } => Some(((Kind::FxOn, deck.get() as usize - 1, slot.get() as usize - 1, 0), ControlValue::Bool(*on))),
            CommandBody::DeckFxMix { deck, slot, mix } => Some(((Kind::FxMix, deck.get() as usize - 1, slot.get() as usize - 1, 0), number(mix.get()))),
            CommandBody::DeckFxParam { deck, slot, param, value } => Some(((Kind::FxParam, deck.get() as usize - 1, slot.get() as usize - 1, param.get() as usize - 1), number(value.get()))),
            CommandBody::DeckEq { deck, band, gain } => Some(((Kind::Eq, deck.get() as usize - 1, *band as usize, 0), number(gain.get()))),
            CommandBody::DeckEqKill { deck, band, on } => Some(((Kind::EqKill, deck.get() as usize - 1, *band as usize, 0), ControlValue::Bool(*on))),
            CommandBody::DeckFilter { deck, value } => Some(((Kind::Filter, deck.get() as usize - 1, 0, 0), number(value.get()))),
            CommandBody::MixerDeckGain { deck, gain } => Some(((Kind::Gain, deck.get() as usize - 1, 0, 0), number(gain.get()))),
            CommandBody::MixerDeckFader { deck, value } => Some(((Kind::Fader, deck.get() as usize - 1, 0, 0), number(value.get()))),
            CommandBody::MixerDeckXfade { deck, side } => Some(((Kind::Xfade, deck.get() as usize - 1, 0, 0), name(side))),
            CommandBody::MixerCueRoute { deck, on } => Some(((Kind::Pfl, deck.get() as usize - 1, 0, 0), ControlValue::Bool(*on))),
            CommandBody::MixerCrossfader { value } => Some(((Kind::Crossfader, 0, 0, 0), number(value.get()))),
            CommandBody::MixerCrossfaderCurve { curve } => Some(((Kind::CrossfaderCurve, 0, 0, 0), name(curve))),
            CommandBody::MixerCueMix { value } => Some(((Kind::CueMix, 0, 0, 0), number(value.get()))),
            CommandBody::MixerCueGain { gain } => Some(((Kind::CueGain, 0, 0, 0), number(gain.get()))),
            CommandBody::MixerMasterGain { gain } => Some(((Kind::MasterGain, 0, 0, 0), number(gain.get()))),
            CommandBody::DeckTrim { deck, gain_db } => Some(((Kind::Trim, deck.get() as usize - 1, 0, 0), number(gain_db.get()))),
            CommandBody::FxMasterOn { slot, on } => Some(((Kind::MasterFxOn, 0, slot.get() as usize - 1, 0), ControlValue::Bool(*on))),
            CommandBody::FxMasterMix { slot, mix } => Some(((Kind::MasterFxMix, 0, slot.get() as usize - 1, 0), number(mix.get()))),
            CommandBody::FxMasterParam { slot, param, value } => Some((mixing::param_setting(crate::mixer::Rack::Master, slot.get() as usize - 1, param.get() as usize - 1), number(value.get()))),
            CommandBody::RowGain { row, gain } => Some(((Kind::RowGain, 0, row.get() as usize - 1, 0), number(gain.get()))),
            CommandBody::RowMute { row, on } => Some(((Kind::RowMute, 0, row.get() as usize - 1, 0), ControlValue::Bool(*on))),
            CommandBody::RowFilter { row, value } => Some(((Kind::RowFilter, 0, row.get() as usize - 1, 0), number(value.get()))),
            CommandBody::RowCue { row, on } => Some(((Kind::RowCue, 0, row.get() as usize - 1, 0), ControlValue::Bool(*on))),
            _ => None,
        }
    }

    /// The value a control has now; none for a control that cannot be read.
    fn read(&self, entry: &Entry) -> Option<ControlValue> {
        use ControlValue::Bool;
        let index = entry.deck;
        let slot = &self.slots[index];
        let loaded = slot.worker.is_some();
        let position = slot.position();
        let looping = slot.worker.as_ref().and_then(|w| w.shared.looping());
        let clock = self.snapshot();
        Some(match entry.kind {
            Kind::Play => Bool(self.telemetry.playing[index].load(Relaxed)),
            Kind::Cue => Bool(slot.preview.is_some()),
            Kind::Tempo => number(slot.tempo),
            Kind::Keylock => Bool(slot.keylock),
            Kind::Pitch => number(slot.pitch),
            Kind::Sync => name(&slot.sync),
            Kind::SyncLocked => Bool(self.sync_locked(index)),
            Kind::LoopActive => Bool(looping.is_some_and(|(_, _, active)| active)),
            Kind::LoopBeats => number(looping.map_or(0.0, |(start, end, _)| slot.beat(end) - slot.beat(start))),
            Kind::HotcueActive => Bool(slot.hotcues[entry.a].is_some()),
            Kind::Loaded => Bool(loaded),
            Kind::Ready => Bool(loaded && slot.waiting.is_none()),
            // A gridless deck has no bpm and reads 0, as its beat phase does.
            Kind::Bpm => number(if !loaded { 120.0 } else if slot.grid.is_some() { slot.bpm * slot.ratio() } else { 0.0 }),
            Kind::Quantize => Bool(slot.quantize),
            Kind::Slip => Bool(slot.slip),
            Kind::Reverse => Bool(slot.reverse),
            Kind::SavedPresent => Bool(slot.saved_loops[entry.a].is_some()),
            Kind::Position => number(if slot.frames() > 0.0 { position / slot.frames() } else { 0.0 }),
            Kind::BeatPhase => number(slot.beat(position).rem_euclid(1.0)),
            Kind::Level => number(self.levels.deck[index] as f64),
            Kind::StemLevel => number(self.levels.stem[index][entry.a] as f64),
            Kind::MasterLevel => number(self.levels.master as f64),
            Kind::CueLevel => number(self.levels.cue as f64),
            Kind::RecordActive => Bool(self.recording()),
            Kind::Master => Bool(clock.master == Some(index)),
            Kind::ClockBpm => number(clock.bpm),
            Kind::ClockSource => name(&if clock.internal { ClockSource::Internal } else { ClockSource::Deck }),
            Kind::ClockMasterDeck => number(clock.master.map_or(0.0, |master| master as f64 + 1.0)),
            Kind::ClockBeatPhase => number(clock.beat.rem_euclid(1.0)),
            Kind::ClockBarPhase => number(clock.bar_beat() / clock.beats_per_bar as f64),
            Kind::ClipState => name(&self.pads.state(entry.a, entry.b)),
            Kind::RowLevel => number(self.levels.row[entry.a] as f64),
            Kind::GridQuantize => name(&self.pads.quantize),
            Kind::FxParam => number(self.fx_param(Rack::Deck(index), entry.a, entry.b)),
            Kind::MasterFxParam => number(self.fx_param(Rack::Master, entry.a, entry.b)),
            Kind::CueSet
            | Kind::SeekBeats
            | Kind::Jog
            | Kind::JogSearch
            | Kind::JogTouch
            | Kind::BeatgridShift
            | Kind::BeatgridTap
            | Kind::BeatgridSetDownbeat
            | Kind::LoopHalve
            | Kind::LoopDouble
            | Kind::LoopMove
            | Kind::HotcueTrigger
            | Kind::HotcueSet
            | Kind::HotcueClear
            | Kind::BeatJump
            | Kind::Censor
            | Kind::LoopRoll
            | Kind::SavedRecall
            | Kind::FxRelease
            | Kind::ClockTap
            | Kind::ClockNudge
            | Kind::ClipLaunch
            | Kind::RowStop
            | Kind::ColumnLaunch
            | Kind::GridStop => return None,
            kind => self.settings.get(&(kind, entry.deck, entry.a, entry.b)).cloned().unwrap_or_else(|| controls::default(kind, entry.deck)),
        })
    }

    pub(super) fn subscribe(&mut self, command: &Command, id: &Id, patterns: &[ControlPattern], rate_hz: u32) {
        let key = (command.client, id.as_str().to_owned());
        let replaces = self.session.subscriptions.iter().any(|(k, _)| *k == key);
        if !replaces && self.session.subscriptions.iter().filter(|((client, _), _)| *client == command.client).count() >= MAX_SUBSCRIPTIONS {
            return self.fail(command, ErrorCode::TooManySubscriptions, format!("a client has at most {MAX_SUBSCRIPTIONS} subscriptions"));
        }
        let matched: Vec<usize> = controls::index().entries.iter().enumerate().filter(|(_, entry)| served(entry.kind) && patterns.iter().any(|pattern| pattern.matches(&entry.path))).map(|(at, _)| at).collect();
        let mut subscription = Subscription { every: Duration::from_secs_f64(1.0 / rate_hz.max(1) as f64), last: Some(Instant::now()), sent: HashMap::new(), matched };
        self.session.subscriptions.retain(|(k, _)| *k != key);
        self.ack(command);
        let changes = self.changes(&mut subscription);
        if !changes.is_empty() {
            self.emit(EventBody::ControlChanged { subscription: id.clone(), snapshot: true, changes });
        }
        self.session.subscriptions.push((key, subscription));
    }

    pub(super) fn unsubscribe(&mut self, command: &Command, id: &Id) {
        let before = self.session.subscriptions.len();
        self.session.subscriptions.retain(|((client, key), _)| !(*client == command.client && key == id.as_str()));
        if self.session.subscriptions.len() == before {
            self.fail(command, ErrorCode::UnknownSubscription, format!("there is no subscription {}", id.as_str()));
        } else {
            self.ack(command);
        }
    }

    /// What has moved since the subscription was last told.
    fn changes(&self, subscription: &mut Subscription) -> Vec<Change> {
        let index = controls::index();
        let mut changes = Vec::new();
        for at in &subscription.matched {
            let entry = &index.entries[*at];
            let Some(value) = self.read(entry) else { continue };
            if subscription.sent.get(at).is_none_or(|sent| !same(sent, &value)) {
                changes.push(Change { path: ControlPath::try_from(entry.path.clone()).expect("catalog paths are paths"), value: value.clone() });
                subscription.sent.insert(*at, value);
            }
        }
        changes
    }

    pub(super) fn session_events(&mut self, now: Instant) {
        let mut subscriptions = std::mem::take(&mut self.session.subscriptions);
        for ((_, id), subscription) in &mut subscriptions {
            if subscription.last.is_some_and(|last| now - last < subscription.every) {
                continue;
            }
            subscription.last = Some(now);
            let changes = self.changes(subscription);
            if !changes.is_empty() {
                self.emit(EventBody::ControlChanged { subscription: Id::try_from(id.clone()).expect("the id was accepted"), snapshot: false, changes });
            }
        }
        self.session.subscriptions = subscriptions;
    }
}

/// Whether the engine serves the feature a control belongs to; the controls of the others answer `unsupported_command`.
fn served(kind: Kind) -> bool {
    kind.feature().is_none_or(serves)
}

/// Meters and positions jitter in the last digits; a change is anything a UI could show.
fn same(a: &ControlValue, b: &ControlValue) -> bool {
    match (a, b) {
        (ControlValue::Number(a), ControlValue::Number(b)) => (a - b).abs() < 1e-4,
        _ => a == b,
    }
}
