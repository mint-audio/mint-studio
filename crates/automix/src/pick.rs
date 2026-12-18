//! Where in a song to land and which stretches are worth playing.
//!
//! Ported in spirit from Mint `services/mix-rs/src/arrange.rs` (`pick`, `Picks`, `high`): Mint scored eight-bar windows by
//! the loudness of each part and the notes of the singer; Studio scores them by the analysed sections (voice, energy, kind).
use crate::facts::{energy_between, first_bar, kind_share, voice_share};
use crate::rng::Rng;
use crate::types::{SectionKind, Track};

/// A window of a song, by the track beat it starts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub beat: i64,
    pub score: f64,
}

#[derive(Clone, Debug)]
pub struct Picks {
    /// The best sung windows, the best first.
    pub sung: Vec<Piece>,
    /// Windows where the band plays strong, the best first.
    pub bed: Vec<Piece>,
    /// Every bar-aligned phrase start, in song order: the last resort for a landing.
    pub phrases: Vec<i64>,
}

/// Eight bars: Mint's unit of a good stretch.
pub const EIGHT: i64 = 8;
const PHRASE_BARS: i64 = 4;

fn sorted(mut pieces: Vec<Piece>, apart: i64) -> Vec<Piece> {
    pieces.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.beat.cmp(&b.beat)));
    let mut best: Vec<Piece> = Vec::new();
    for piece in pieces {
        if best.iter().all(|other| (other.beat - piece.beat).abs() >= apart) {
            best.push(piece);
        }
    }
    best
}

pub fn pick(track: &Track, length: f64, rng: &mut Rng) -> Picks {
    let bpb = i64::from(track.beats_per_bar);
    let first = first_bar(track.downbeat_index, track.beats_per_bar);
    let sections = &track.sections;
    let phrase = PHRASE_BARS * bpb;
    let window = EIGHT * bpb;
    // Windows start on phrases of four bars and leave two bars at the end.
    let last = length as i64 - window - 2 * bpb;
    let mut starts: Vec<i64> = (0..).map(|k| first + k * phrase).take_while(|beat| *beat <= last).collect();
    for section in &track.sections {
        let beat = first + ((section.start_beat - first as f64) / bpb as f64).round() as i64 * bpb;
        if beat >= first && beat <= last {
            starts.push(beat);
        }
    }
    starts.sort_unstable();
    starts.dedup();

    let mut sung = Vec::new();
    let mut bed = Vec::new();
    for beat in &starts {
        let (from, to) = (*beat as f64, (*beat + window) as f64);
        let sings = voice_share(sections, from, to);
        let loud = energy_between(sections, track.energy, from, to);
        let chorus = kind_share(sections, from, to, &[SectionKind::Chorus, SectionKind::Drop]);
        let intro = kind_share(sections, from, to, &[SectionKind::Intro]);
        let outro = kind_share(sections, from, to, &[SectionKind::Outro]);
        // A singer who already sings before the first beat would be cut off.
        let before = if *beat >= bpb { voice_share(sections, from - bpb as f64, from) } else { 0.0 };
        let luck = rng.jitter(0.05);
        if sings > 0.25 {
            sung.push(Piece { beat: *beat, score: (sings / 0.7).min(1.0) * 1.2 + loud * 0.5 + chorus * 0.9 - before * 0.15 - intro * 0.3 + luck });
        }
        bed.push(Piece { beat: *beat, score: loud + 0.3 * chorus - 0.5 * intro - 0.5 * outro + luck });
    }
    Picks { sung: sorted(sung, window), bed: sorted(bed, phrase), phrases: starts }
}
