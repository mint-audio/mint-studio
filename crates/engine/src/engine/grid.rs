//! Beat grid edits (`deck.beatgrid.*`, feature `beatgrid_edit`) and the grid a deck holds, as the wire carries it.
use super::*;

/// Taps further apart than this start over (docs/engine-protocol.md, Master clock).
const TAP_GAP_SECONDS: f64 = 2.0;
/// The taps a tempo is taken from, at most.
const TAP_WINDOW: usize = 8;

/// Adds a tap at engine frame `now` to `taps` and, from the fourth on, gives the mean interval in seconds of the last
/// (up to 8) taps; taps more than 2 s apart start over.
pub(super) fn tapped(taps: &mut Vec<u64>, now: u64, rate: f64) -> Option<f64> {
    if taps.last().is_some_and(|last| now.saturating_sub(*last) as f64 > TAP_GAP_SECONDS * rate) {
        taps.clear();
    }
    taps.push(now);
    if taps.len() > TAP_WINDOW {
        taps.remove(0);
    }
    (taps.len() >= 4).then(|| (now - taps[0]) as f64 / (taps.len() - 1) as f64 / rate)
}

/// A beat grid: beat times in seconds from the start of the track, ascending, at least two.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GridSpec {
    pub beats: Vec<f64>,
    pub bpm: f64,
    pub downbeat_index: u32,
    pub beats_per_bar: u8,
}

impl GridSpec {
    pub fn of(grid: &BeatGrid) -> Self {
        Self { beats: grid.beats.iter().map(|beat| beat.get()).collect(), bpm: grid.bpm.get(), downbeat_index: grid.downbeat_index, beats_per_bar: grid.beats_per_bar.map_or(4, |b| b.get()) }
    }

    /// The grid in source frames at `rate`.
    pub fn map(&self, rate: f64) -> Option<BeatMap> {
        BeatMap::new(self.beats.iter().map(|seconds| seconds * rate).collect())
    }

    pub fn wire(&self) -> FullBeatGrid {
        FullBeatGrid {
            beats: self.beats.iter().map(|seconds| non_negative(*seconds)).collect(),
            bpm: Bpm::try_from(self.bpm).expect("an edited grid's tempo is checked"),
            downbeat_index: self.downbeat_index,
            beats_per_bar: BeatsPerBar::try_from(self.beats_per_bar).expect("a grid's bar is in range"),
        }
    }

    /// The beat nearest `seconds`.
    fn nearest(&self, seconds: f64) -> usize {
        let after = self.beats.partition_point(|beat| *beat < seconds);
        match after {
            0 => 0,
            n if n == self.beats.len() => n - 1,
            n if seconds - self.beats[n - 1] <= self.beats[n] - seconds => n - 1,
            n => n,
        }
    }

    /// Where beat `index` sits in its bar.
    fn bar_position(&self, index: usize) -> i64 {
        (index as i64 - self.downbeat_index as i64).rem_euclid(self.beats_per_bar as i64)
    }

    /// A uniform grid at `bpm` with a beat at `anchor` seconds that sits `bar_position` beats into its bar, from the
    /// earliest beat at or after 0 s to the end of the track.
    fn uniform(bpm: f64, anchor: f64, bar_position: i64, beats_per_bar: u8, duration: f64) -> Self {
        let period = 60.0 / bpm;
        let before = (anchor / period + 1e-9).floor() as i64;
        let first = anchor - before as f64 * period;
        let count = (((duration - first) / period).floor() as i64 + 1).max(2);
        let beats = (0..count).map(|k| first + k as f64 * period).collect();
        let downbeat_index = (before - bar_position).rem_euclid(beats_per_bar as i64) as u32;
        Self { beats, bpm, downbeat_index, beats_per_bar }
    }

    /// Whether an index of `old` now names another beat: the nearest beat of the new grid to it has another index.
    fn renumbers(old: &Self, new: &Self) -> bool {
        let span = new.beats[0]..=*new.beats.last().expect("a grid has beats");
        old.beats.iter().enumerate().filter(|(_, seconds)| span.contains(seconds)).any(|(index, seconds)| new.nearest(*seconds) != index)
    }
}

/// Which beat a uniform grid goes through: its time and where it sits in its bar.
struct Anchor {
    seconds: f64,
    bar_position: i64,
    beats_per_bar: u8,
}

impl Slot {
    /// Puts a grid on the deck, or none; the deck's beat values follow.
    pub(super) fn set_grid(&mut self, spec: Option<GridSpec>) {
        self.grid = spec.as_ref().and_then(|spec| spec.map(self.rate)).map(Arc::new);
        let spec = spec.filter(|_| self.grid.is_some());
        self.bpm = spec.as_ref().map_or(CLOCK_BPM, |spec| spec.bpm);
        self.beats_per_bar = spec.as_ref().map_or(4, |spec| spec.beats_per_bar);
        self.downbeat = spec.as_ref().map_or(0.0, |spec| spec.downbeat_index as f64);
        self.spec = spec;
    }

    fn seconds(&self, frame: f64) -> f64 {
        frame / self.rate
    }
}

impl Engine {
    /// The deck's index when it has a track and a grid; `invalid_value` for a gridless deck.
    pub(super) fn gridded(&mut self, command: &Command, deck: Deck) -> Option<usize> {
        let index = self.loaded(command, deck)?;
        if self.slots[index].grid.is_some() {
            return Some(index);
        }
        self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the deck has no beat grid", Some(deck));
        None
    }

    /// Whether the deck plays an edit list, which only `deck.beatgrid.shift` keeps valid; the others answer
    /// `invalid_value` until the list is cleared.
    fn edited(&mut self, command: &Command, deck: Deck) -> bool {
        let edited = self.slots[deck.get() as usize - 1].edit.is_some();
        if edited {
            self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "only deck.beatgrid.shift edits the grid of a deck with an edit list; clear the list first", Some(deck));
        }
        edited
    }

    pub(super) fn beatgrid_shift(&mut self, command: &Command, deck: Deck, ms: f64) {
        let Some(index) = self.gridded(command, deck) else { return };
        let mut spec = self.slots[index].spec.clone().expect("a gridded deck has its grid");
        let by = ms / 1000.0;
        if spec.beats[0] + by < 0.0 {
            return self.fail(command, ErrorCode::InvalidValue, format!("shifting by {ms} ms moves the first beat before the start of the track"));
        }
        spec.beats.iter_mut().for_each(|beat| *beat += by);
        self.regrid(command, index, Some(spec), GridReason::Shift, None);
    }

    pub(super) fn beatgrid_set_bpm(&mut self, command: &Command, deck: Deck, bpm: f64) {
        if self.edited(command, deck) {
            return;
        }
        let Some(index) = self.loaded(command, deck) else { return };
        let playhead = self.slots[index].seconds(self.predicted(index, self.frame()));
        let anchor = self.anchor(index, playhead, false);
        self.uniform_grid(command, index, bpm, anchor, GridReason::SetBpm);
    }

    pub(super) fn beatgrid_set_downbeat(&mut self, command: &Command, deck: Deck, position: Option<Position>) {
        if self.edited(command, deck) {
            return;
        }
        let Some(index) = self.gridded(command, deck) else { return };
        let frame = match position {
            Some(position) => match self.slots[index].position_frames(position) {
                Some(frame) => frame,
                None => return self.fail(command, ErrorCode::InvalidValue, "the position names a beat the deck does not have".into()),
            },
            None => self.predicted(index, self.frame()),
        };
        let slot = &self.slots[index];
        let mut spec = slot.spec.clone().expect("a gridded deck has its grid");
        let beat = spec.nearest(slot.seconds(frame));
        spec.downbeat_index = (beat % spec.beats_per_bar as usize) as u32;
        self.regrid(command, index, Some(spec), GridReason::SetDownbeat, None);
    }

    pub(super) fn beatgrid_tap(&mut self, command: &Command, deck: Deck) {
        if self.edited(command, deck) {
            return;
        }
        let Some(index) = self.loaded(command, deck) else { return };
        let (now, rate) = (self.frame(), self.rate as f64);
        let slot = &mut self.slots[index];
        let Some(mean) = tapped(&mut slot.taps, now, rate) else {
            return self.ack(command);
        };
        // The taps follow what is heard, which plays at the deck's tempo ratio.
        let bpm = (60.0 / mean / slot.ratio().max(0.01) * 100.0).round() / 100.0;
        let playhead = self.predicted(index, now) / self.slots[index].rate;
        let anchor = self.anchor(index, playhead, true);
        self.uniform_grid(command, index, bpm, anchor, GridReason::Tap);
    }

    pub(super) fn beatgrid_scale(&mut self, command: &Command, deck: Deck, factor: f64) {
        if self.edited(command, deck) {
            return;
        }
        let Some(index) = self.gridded(command, deck) else { return };
        let old = self.slots[index].spec.clone().expect("a gridded deck has its grid");
        let bpm = old.bpm * factor;
        if !(20.0..=400.0).contains(&bpm) {
            return self.fail(command, ErrorCode::InvalidValue, format!("scaling gives {bpm} bpm, outside 20 to 400"));
        }
        let spec = if factor > 1.0 {
            let mut beats = Vec::with_capacity(old.beats.len() * 2);
            for pair in old.beats.windows(2) {
                beats.extend([pair[0], (pair[0] + pair[1]) / 2.0]);
            }
            beats.push(*old.beats.last().expect("a grid has beats"));
            GridSpec { beats, bpm, downbeat_index: old.downbeat_index * 2, ..old.clone() }
        } else {
            let keep = old.downbeat_index as usize % 2;
            let beats: Vec<f64> = old.beats.iter().skip(keep).step_by(2).copied().collect();
            if beats.len() < 2 {
                return self.fail(command, ErrorCode::InvalidValue, "halving leaves fewer than two beats".into());
            }
            GridSpec { beats, bpm, downbeat_index: (old.downbeat_index - keep as u32) / 2 % old.beats_per_bar as u32, ..old.clone() }
        };
        let renumbered = GridSpec::renumbers(&old, &spec);
        self.regrid(command, index, Some(spec), GridReason::Scale, Some(renumbered));
    }

    pub(super) fn beatgrid_reset(&mut self, command: &Command, deck: Deck) {
        if self.edited(command, deck) {
            return;
        }
        let Some(index) = self.loaded(command, deck) else { return };
        let slot = &self.slots[index];
        let (old, loaded) = (slot.spec.clone(), slot.loaded_spec.clone());
        if old.is_none() && loaded.is_none() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the deck was loaded without a beat grid and still has none", Some(deck));
        }
        let renumbered = match (&old, &loaded) {
            (Some(old), Some(new)) => Some(GridSpec::renumbers(old, new)),
            (None, Some(_)) => Some(true),
            _ => None,
        };
        self.regrid(command, index, loaded, GridReason::Reset, renumbered);
    }

    /// The beat a new uniform grid goes through: the beat nearest the playhead, or (`at_playhead`, for taps) the playhead
    /// itself, in the bar position of the beat nearest it. A gridless deck gets a downbeat at the playhead.
    fn anchor(&self, index: usize, playhead: f64, at_playhead: bool) -> Anchor {
        match &self.slots[index].spec {
            Some(spec) => {
                let nearest = spec.nearest(playhead);
                Anchor { seconds: if at_playhead { playhead } else { spec.beats[nearest] }, bar_position: spec.bar_position(nearest), beats_per_bar: spec.beats_per_bar }
            }
            None => Anchor { seconds: playhead, bar_position: 0, beats_per_bar: 4 },
        }
    }

    fn uniform_grid(&mut self, command: &Command, index: usize, bpm: f64, anchor: Anchor, reason: GridReason) {
        if !(20.0..=400.0).contains(&bpm) {
            return self.fail(command, ErrorCode::InvalidValue, format!("{bpm} bpm is outside 20 to 400"));
        }
        let slot = &self.slots[index];
        let duration = slot.seconds(slot.frames());
        let spec = GridSpec::uniform(bpm, anchor.seconds.max(0.0), anchor.bar_position, anchor.beats_per_bar, duration);
        let renumbered = slot.spec.as_ref().is_none_or(|old| GridSpec::renumbers(old, &spec));
        self.regrid(command, index, Some(spec), reason, Some(renumbered));
    }

    /// Puts the edited grid on the deck and tells everyone: the ack, `deck.beatgrid.changed` and `deck.cues.changed`.
    fn regrid(&mut self, command: &Command, index: usize, spec: Option<GridSpec>, reason: GridReason, renumbered: Option<bool>) {
        let now = self.frame();
        let wire = spec.as_ref().map(GridSpec::wire);
        let slot = &mut self.slots[index];
        slot.set_grid(spec);
        // A shift keeps every beat's index, so the edit list names the same bars on the new grid.
        slot.edit = slot.edit.as_ref().zip(slot.grid.as_ref()).map(|(edit, grid)| Arc::new(edit.regrid(grid)));
        if let Some(worker) = &slot.worker {
            worker.set_grid(slot.grid.clone(), slot.edit.clone());
        }
        let frames = slot.beat_frames();
        let (grid, downbeat, beats_per_bar) = (slot.grid.clone(), slot.downbeat, slot.beats_per_bar);
        self.raw(None, Op::BeatFrames { deck: index, frames });
        self.raw(None, Op::DeckGrid { deck: index, grid, downbeat, beats_per_bar });
        if self.slots[index].grid.is_none() {
            self.unsync(index);
        } else {
            self.follow_grid(index, now);
        }
        self.ack(command);
        self.emit(EventBody::DeckBeatgridChanged { deck: deck_of(index), reason, renumbered, beat_grid: wire });
        self.cues_changed(index);
    }

    /// A deck that lost its grid neither follows nor leads.
    pub(super) fn unsync(&mut self, index: usize) {
        for (other, slot) in self.slots.iter_mut().enumerate() {
            if other == index || slot.sync_to == Some(index) {
                slot.sync = SyncMode::Off;
                slot.sync_to = None;
                slot.sync_clock = false;
            }
        }
    }

    /// After a tempo change of the grid, a follower matches its leader again and the deck's followers match it. A deck
    /// in neither role keeps its tempo, and any ramp it is in.
    fn follow_grid(&mut self, index: usize, now: u64) {
        let slot = &self.slots[index];
        if let Some(leader) = slot.sync_to.filter(|_| slot.sync != SyncMode::Off) {
            let target = (self.slots[leader].tempo * self.slots[leader].bpm / slot.bpm).clamp(0.5, 2.0);
            return self.apply_tempo(index, now, target, None);
        }
        let effective = slot.tempo * slot.bpm;
        for follower in 0..DECKS {
            let other = &self.slots[follower];
            if follower != index && other.worker.is_some() && other.sync != SyncMode::Off && other.sync_to == Some(index) {
                let ratio = (effective / other.bpm).clamp(0.5, 2.0);
                self.apply_tempo(follower, now, ratio, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(beats: &[f64], downbeat_index: u32) -> GridSpec {
        GridSpec { beats: beats.to_vec(), bpm: 120.0, downbeat_index, beats_per_bar: 4 }
    }

    #[test]
    fn a_uniform_grid_starts_at_the_earliest_beat_and_keeps_the_anchor_in_its_bar() {
        // A beat at 1.25 s that is the third of its bar, at 120 bpm over 4 s.
        let grid = GridSpec::uniform(120.0, 1.25, 2, 4, 4.0);
        assert_eq!(grid.beats, vec![0.25, 0.75, 1.25, 1.75, 2.25, 2.75, 3.25, 3.75]);
        assert_eq!(grid.bar_position(2), 2);
        assert_eq!(grid.downbeat_index, 0);
    }

    #[test]
    fn renumbering_is_reported_only_when_an_index_names_another_beat() {
        let old = spec(&[0.5, 1.0, 1.5, 2.0], 0);
        assert!(!GridSpec::renumbers(&old, &spec(&[0.51, 1.01, 1.51, 2.01], 0)));
        assert!(GridSpec::renumbers(&old, &spec(&[0.0, 0.5, 1.0, 1.5, 2.0], 0)));
    }
}
