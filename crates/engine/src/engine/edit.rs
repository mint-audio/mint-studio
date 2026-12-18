//! `deck.edit.set` and `deck.load edit` (feature `edit_list`): checking regions against the deck's grid and putting
//! a new edit list on a deck (docs/engine-protocol.md, Edit list).
use super::*;

/// Whether `regions` make an edit list on `grid`: each starts on a downbeat, is whole bars long and ends at or before
/// the grid's last beat.
pub(super) fn check(regions: &[Region], grid: &GridSpec) -> Result<(), String> {
    let (per_bar, last) = (grid.beats_per_bar as u64, grid.beats.len() as u64 - 1);
    for (index, region) in regions.iter().enumerate() {
        let (start, beats) = (region.source_beat, region.beats.get());
        if (start as i64 - grid.downbeat_index as i64).rem_euclid(per_bar as i64) != 0 {
            return Err(format!("region {index} starts on beat {start}, which is not a downbeat of the grid"));
        }
        if beats % per_bar != 0 {
            return Err(format!("region {index} is {beats} beats long, which is not whole bars of {per_bar}"));
        }
        if start + beats > last {
            return Err(format!("region {index} ends on beat {}, after the grid's last beat {last}", start + beats));
        }
    }
    Ok(())
}

/// The regions as `(source_beat, beats)`.
pub(super) fn pairs(regions: &[Region]) -> Vec<(u64, u64)> {
    regions.iter().map(|region| (region.source_beat, region.beats.get())).collect()
}

impl Engine {
    /// `deck.edit.set`: the playhead keeps its source frame if a region holds it (its first occurrence), else it moves to
    /// the timeline's start; either way a new epoch starts and the pending deck-timeline events are dropped, as for a
    /// seek. Clearing the list keeps the source frame.
    pub(super) fn edit_set(&mut self, command: &Command, deck: Deck, regions: Option<&[Region]>) {
        let Some(index) = self.loaded(command, deck) else { return };
        let slot = &self.slots[index];
        let edit = match regions {
            None => None,
            Some(regions) => {
                let (Some(spec), Some(grid)) = (slot.spec.as_ref(), slot.grid.as_ref()) else {
                    return self.error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "a deck without a beat grid takes no edit list", Some(deck));
                };
                if let Err(message) = check(regions, spec) {
                    return self.fail(command, ErrorCode::InvalidValue, message);
                }
                Some(Arc::new(EditList::new(&pairs(regions), grid)))
            }
        };
        let now = self.frame();
        let (from, here) = (self.predicted_line(index, now), self.predicted(index, now));
        let line = match &edit {
            None => here,
            Some(edit) => edit.first(here).map_or(0.0, |region| edit.timeline(here, region)),
        };
        // Slip's shadow keeps its distance from the playhead along the timeline, as on a seek.
        let shadow = self.slots[index].shadow().map(|shadow| (shadow + line - from).max(0.0));
        self.slots[index].edit = edit.clone();
        let tempo = DeckEvent::Tempo(self.slots[index].tempo);
        self.new_epoch(index, line, false, shadow, Some(tempo), Some(edit));
        self.ack(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(source_beat: u64, beats: u64) -> Region {
        Region { source_beat, beats: Positive::try_from(beats).unwrap() }
    }

    #[test]
    fn regions_start_on_downbeats_are_whole_bars_and_end_inside_the_grid() {
        let grid = GridSpec { beats: (0..=17).map(|beat| beat as f64 * 0.5).collect(), bpm: 120.0, downbeat_index: 1, beats_per_bar: 4 };
        assert!(check(&[region(1, 4), region(9, 8), region(1, 16)], &grid).is_ok());
        assert!(check(&[region(0, 4)], &grid).unwrap_err().contains("downbeat"));
        assert!(check(&[region(1, 6)], &grid).unwrap_err().contains("whole bars"));
        assert!(check(&[region(5, 16)], &grid).unwrap_err().contains("last beat"));
    }
}
