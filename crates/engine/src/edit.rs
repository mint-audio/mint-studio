//! The edit list (docs/engine-protocol.md, Edit list): bar-snapped regions of the source that a deck plays in order,
//! and the timeline they make.
//!
//! Positions on the wire stay in source frames and beats. The timeline is where the deck is in the edited track: a
//! timeline frame names one moment, while a source frame can occur in several regions or in none. Without an edit list
//! the timeline is the source, and the free functions here are the identity, so a deck without one does exactly what it
//! did before edit lists existed.
use mint_studio_mix::track::BeatMap;

/// A source frame is inside a region (or a loop inside one) within this much rounding.
const SLACK: f64 = 0.5;

/// One region: where it is in the source and where it starts on the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    /// The region as the wire gives it: its first source beat and its length in beats.
    pub source_beat: u64,
    pub beats: u64,
    /// Its start and end in the source, in source frames.
    pub start: f64,
    pub end: f64,
    /// Where it starts on the timeline, in timeline frames and in timeline beats.
    pub at: f64,
    pub at_beat: f64,
}

#[derive(Debug, PartialEq)]
pub struct EditList {
    spans: Vec<Span>,
    frames: f64,
    beats: f64,
}

impl EditList {
    /// The regions `(source_beat, beats)` on `grid`, which the control side has checked against it.
    pub fn new(regions: &[(u64, u64)], grid: &BeatMap) -> Self {
        let (mut at, mut at_beat) = (0.0, 0.0);
        let spans = regions
            .iter()
            .map(|&(source_beat, beats)| {
                let (start, end) = (grid.at(source_beat as f64), grid.at((source_beat + beats) as f64));
                let span = Span { source_beat, beats, start, end, at, at_beat };
                at += end - start;
                at_beat += beats as f64;
                span
            })
            .collect();
        Self { spans, frames: at, beats: at_beat }
    }

    /// The same regions on another grid (after `deck.beatgrid.shift`, which keeps every beat's index).
    pub fn regrid(&self, grid: &BeatMap) -> Self {
        Self::new(&self.regions().collect::<Vec<_>>(), grid)
    }

    /// The regions as the wire gives them.
    pub fn regions(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.spans.iter().map(|span| (span.source_beat, span.beats))
    }

    pub fn len(&self) -> usize {
        self.spans.len()
    }

    pub fn span(&self, region: usize) -> &Span {
        &self.spans[region.min(self.spans.len() - 1)]
    }

    /// The timeline's length in timeline frames (source frames at tempo 1) and in beats.
    pub fn frames(&self) -> f64 {
        self.frames
    }

    pub fn beats(&self) -> f64 {
        self.beats
    }

    /// The region that timeline frame `line` is in; the first before the timeline and the last after it.
    pub fn region_at(&self, line: f64) -> usize {
        self.spans.partition_point(|span| span.at <= line).saturating_sub(1)
    }

    /// The source frame and region of timeline frame `line`.
    pub fn source(&self, line: f64) -> (f64, usize) {
        let region = self.region_at(line);
        let span = &self.spans[region];
        (span.start + line - span.at, region)
    }

    /// The timeline frame of source frame `frame` played in `region`.
    pub fn timeline(&self, frame: f64, region: usize) -> f64 {
        let span = self.span(region);
        span.at + frame - span.start
    }

    /// The first region that plays source frame `frame`.
    pub fn first(&self, frame: f64) -> Option<usize> {
        self.spans.iter().position(|span| span.start <= frame && frame < span.end)
    }

    /// Whether `region` holds the source frames from `start` to `end`.
    pub fn holds(&self, region: usize, start: f64, end: f64) -> bool {
        let span = self.span(region);
        span.start - SLACK <= start && end <= span.end + SLACK
    }

    /// The source beat and region of timeline beat `beat`.
    pub fn source_beat(&self, beat: f64) -> (f64, usize) {
        let region = self.spans.partition_point(|span| span.at_beat <= beat).saturating_sub(1);
        let span = &self.spans[region];
        (span.source_beat as f64 + beat - span.at_beat, region)
    }

    /// The timeline beat of source beat `beat` played in `region`.
    pub fn timeline_beat(&self, beat: f64, region: usize) -> f64 {
        let span = self.span(region);
        span.at_beat + beat - span.source_beat as f64
    }

    /// The source spans that timeline beats `from` to `to` (whole beats) play, in order; neighbours that continue each
    /// other in the source are one span.
    pub fn spans_between(&self, from: u64, to: u64) -> Vec<(u64, u64)> {
        let mut out: Vec<(u64, u64)> = Vec::new();
        for span in &self.spans {
            let (first, last) = (span.at_beat as u64, span.at_beat as u64 + span.beats);
            let (lo, hi) = (from.max(first), to.min(last));
            if lo >= hi {
                continue;
            }
            let source = span.source_beat + (lo - first);
            match out.last_mut() {
                Some((start, beats)) if *start + *beats == source => *beats += hi - lo,
                _ => out.push((source, hi - lo)),
            }
        }
        out
    }
}

/// The source frame and region of timeline frame `line`; without an edit list, the frame itself.
pub fn source(edit: Option<&EditList>, line: f64) -> (f64, usize) {
    edit.map_or((line, 0), |edit| edit.source(line))
}

/// The timeline frame of source frame `frame` in `region`; without an edit list, the frame itself.
pub fn timeline(edit: Option<&EditList>, frame: f64, region: usize) -> f64 {
    edit.map_or(frame, |edit| edit.timeline(frame, region))
}

/// The timeline beat of source frame `frame` in `region`; without an edit list, its beat.
pub fn timeline_beat(edit: Option<&EditList>, grid: &BeatMap, frame: f64, region: usize) -> f64 {
    let beat = grid.beat(frame);
    edit.map_or(beat, |edit| edit.timeline_beat(beat, region))
}

/// The timeline frame of timeline beat `beat`; without an edit list, where that beat is.
pub fn at_timeline_beat(edit: Option<&EditList>, grid: &BeatMap, beat: f64) -> f64 {
    match edit {
        None => grid.at(beat),
        Some(edit) => {
            let (source_beat, region) = edit.source_beat(beat);
            edit.timeline(grid.at(source_beat), region)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> BeatMap {
        BeatMap::new((0..=32).map(|beat| beat as f64 * 100.0).collect()).unwrap()
    }

    #[test]
    fn the_timeline_plays_the_regions_in_order() {
        let grid = grid();
        let edit = EditList::new(&[(0, 4), (16, 8), (0, 4)], &grid);
        assert_eq!((edit.frames(), edit.beats(), edit.len()), (1600.0, 16.0, 3));
        assert_eq!(edit.source(0.0), (0.0, 0));
        assert_eq!(edit.source(399.0), (399.0, 0));
        assert_eq!(edit.source(400.0), (1600.0, 1));
        assert_eq!(edit.source(1250.0), (50.0, 2));
        assert_eq!(edit.timeline(50.0, 2), 1250.0);
        assert_eq!(edit.first(50.0), Some(0));
        assert_eq!(edit.first(1650.0), Some(1));
        assert_eq!(edit.first(900.0), None);
        assert_eq!(edit.source_beat(5.5), (17.5, 1));
        assert_eq!(edit.timeline_beat(2.0, 2), 14.0);
        assert_eq!(at_timeline_beat(Some(&edit), &grid, 13.0), 1300.0);
        assert!(edit.holds(1, 1600.0, 2400.0) && !edit.holds(1, 1500.0, 1700.0));
    }

    #[test]
    fn spans_follow_the_timeline_and_join_where_the_source_continues() {
        let edit = EditList::new(&[(0, 4), (4, 4), (16, 4)], &grid());
        assert_eq!(edit.spans_between(2, 10), [(2, 6), (16, 2)]);
        assert_eq!(edit.spans_between(8, 12), [(16, 4)]);
    }

    #[test]
    fn without_an_edit_list_the_timeline_is_the_source() {
        let grid = grid();
        assert_eq!(source(None, 1234.5), (1234.5, 0));
        assert_eq!(timeline(None, 1234.5, 3), 1234.5);
        assert_eq!(timeline_beat(None, &grid, 250.0, 0), grid.beat(250.0));
        assert_eq!(at_timeline_beat(None, &grid, 2.5), grid.at(2.5));
    }
}
