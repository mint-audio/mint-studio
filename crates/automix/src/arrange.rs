//! How one song goes into the next, where each song lands and how long it stays.
//!
//! Ported from Mint `services/mix-rs/src/arrange.rs` (`Into`, `Change`, `Stay`, `Bold`, the scoring of the next change in
//! `arrange`, `ready`) and the transition shapes of `mash.rs`, see PORTING.md. Mint cut each part from any bar of its song;
//! on Studio's decks the four stems of a song share one playhead, so a song lands once and plays on, and every transition
//! is expressed as when each stem comes in and goes out. Mint's filters, echoes, rolls, shakes and kicks are not ported:
//! the engine protocol has no command for them.
use crate::order::{gap, Subject};
use crate::pick::{Picks, EIGHT};
use crate::rng::Rng;
use crate::tune::{agree, speed};
use crate::types::{Bold, Counting, Stay, TransitionKind};
use libm::log;

/// How a song comes in and goes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The first song: its tune and bass alone, then the drums and the singer.
    Opening,
    Cut,
    Swap,
    Tease,
    Drop,
    Fade,
    /// The last song's tail.
    Ending,
}

impl Role {
    /// How many bars of the mix the change takes.
    pub fn bars(self) -> i64 {
        match self {
            Role::Cut => 0,
            Role::Swap | Role::Drop | Role::Opening | Role::Ending => 4,
            Role::Tease | Role::Fade => 8,
        }
    }

    /// The change that plays a transition kind.
    pub fn of(kind: TransitionKind) -> Role {
        match kind {
            TransitionKind::Cut => Role::Cut,
            TransitionKind::Swap => Role::Swap,
            TransitionKind::Tease => Role::Tease,
            TransitionKind::Drop => Role::Drop,
            TransitionKind::Fade => Role::Fade,
        }
    }

    pub fn kind(self) -> Option<TransitionKind> {
        match self {
            Role::Opening | Role::Ending => None,
            Role::Cut => Some(TransitionKind::Cut),
            Role::Swap => Some(TransitionKind::Swap),
            Role::Tease => Some(TransitionKind::Tease),
            Role::Drop => Some(TransitionKind::Drop),
            Role::Fade => Some(TransitionKind::Fade),
        }
    }

    /// For each stem in `Stem::ALL` order: when it comes in (mix beats after the song starts) and how long it takes.
    pub fn comes_in(self, l: f64) -> [(f64, f64); 4] {
        match self {
            Role::Opening => [(l, 0.0), (l, 0.0), (0.0, 0.0), (0.0, 0.0)],
            Role::Swap => [(l, 0.0), (0.0, l / 4.0), (0.0, l / 4.0), (0.0, l / 4.0)],
            Role::Tease => [(0.0, l / 8.0), (l, 0.0), (l, 0.0), (l, 0.0)],
            Role::Drop => [(l, 0.0), (l, 0.0), (0.0, l / 4.0), (0.0, l / 4.0)],
            Role::Fade => [(l, 0.0), (l / 4.0, l * 3.0 / 16.0), (l * 3.0 / 4.0, l / 8.0), (l / 2.0, l / 8.0)],
            Role::Cut | Role::Ending => [(0.0, 0.0); 4],
        }
    }

    /// For each stem: when it is gone (mix beats after the change starts) and how long it takes to go.
    pub fn goes_out(self, l: f64) -> [(f64, f64); 4] {
        match self {
            Role::Ending => [(l, l); 4],
            Role::Swap => [(l, 2.0), (l / 4.0, l / 4.0), (l / 4.0, l / 4.0), (l / 4.0, l / 4.0)],
            Role::Tease => [(2.0, 2.0), (l, 2.0), (l, 2.0), (l, 2.0)],
            Role::Drop => [(l / 8.0, l / 8.0), (l, 1.0), (l / 8.0, l / 8.0), (l / 8.0, l / 8.0)],
            Role::Fade => [(2.0, 2.0), (l * 3.0 / 4.0, l * 3.0 / 16.0), (l * 3.0 / 8.0, l / 8.0), (l / 2.0, l / 8.0)],
            Role::Cut | Role::Opening => [(0.0, 0.0); 4],
        }
    }

    /// `comes_in` for a song that plays its full mix: one lane, which rises over the whole change.
    pub fn mix_comes_in(self, l: f64) -> (f64, f64) {
        match self {
            Role::Opening | Role::Cut | Role::Ending => (0.0, 0.0),
            Role::Swap | Role::Tease | Role::Drop | Role::Fade => (0.0, l),
        }
    }

    /// `goes_out` for a song that plays its full mix: one lane, which falls over the whole change.
    pub fn mix_goes_out(self, l: f64) -> (f64, f64) {
        match self {
            Role::Opening | Role::Cut => (0.0, 0.0),
            Role::Swap | Role::Tease | Role::Drop | Role::Fade | Role::Ending => (l, l),
        }
    }
}

/// What the choice of a change needs of one side.
#[derive(Clone, Copy, Debug)]
pub struct Side<'a> {
    pub subject: Subject<'a>,
    pub shift: i64,
    pub mix_bpm: f64,
    /// The song plays its stems; without them on both sides only a fade or a cut can join two songs.
    pub stems: bool,
}

fn fit(a: &Side, b: &Side) -> Option<f64> {
    Some(agree(a.subject.key?, a.shift, b.subject.key?, b.shift))
}

/// Below this, two tunes are not heard together.
const SOUR: f64 = 0.15;

/// What the choice of a change weighs.
#[derive(Clone, Copy, Debug)]
pub struct Choice {
    /// `order::gap(from, to).all()`.
    pub far: f64,
    /// How well the two keys agree; `None` when either is unknown.
    pub fit: Option<f64>,
    pub from_sung: f64,
    pub to_sung: f64,
    /// Sped up or slowed down so far that a singer no longer sounds like anybody.
    pub strained: bool,
    pub bold: Bold,
}

/// The changes the choice allows, each with its score, in the order drop, fade, swap, tease. `before` is the change into
/// the previous song (a repeat scores lower) and `luck` the jitter of each of the four, in that order.
pub fn scores(choice: &Choice, before: Option<Role>, luck: [f64; 4]) -> Vec<(f64, Role)> {
    let far = choice.far;
    let again = |role: Role| if before == Some(role) { 0.35 } else { 0.0 };
    let bolder = if choice.bold == Bold::Wild { 0.1 } else { 0.0 };
    let mut scored = Vec::with_capacity(4);
    scored.push((0.35 - far * 0.5 - again(Role::Drop) + bolder + luck[0], Role::Drop));
    let fade = if choice.bold == Bold::Subtle { 0.2 } else { 0.0 } + far * 1.1;
    scored.push((fade - again(Role::Fade) * if far > 0.6 { 0.0 } else { 1.0 } + luck[1], Role::Fade));
    if let Some(fit) = choice.fit.filter(|fit| choice.from_sung > 0.35 && *fit > SOUR + 0.2 && far < 0.6) {
        scored.push((fit - far * 0.5 - again(Role::Swap) + luck[2], Role::Swap));
    }
    if let Some(fit) = choice.fit.filter(|fit| choice.to_sung > 0.35 && *fit > SOUR && choice.bold != Bold::Subtle && !choice.strained) {
        scored.push((fit + 0.25 - far * 0.5 - again(Role::Tease) + bolder + luck[3], Role::Tease));
    }
    scored
}

/// The scored changes, the best first; equal scores keep the order drop, fade, swap, tease.
pub fn best_first(scored: Vec<(f64, Role)>) -> Vec<Role> {
    let mut order: Vec<(usize, f64, Role)> = scored.into_iter().enumerate().map(|(i, (score, role))| (i, score, role)).collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    order.into_iter().map(|(_, _, role)| role).collect()
}

/// The changes that may follow `from`, the best first; a hard cut is always the last resort.
pub fn ranked(from: &Side, to: &Side, before: Option<Role>, bold: Bold, rng: &mut Rng) -> Vec<Role> {
    let choice = Choice {
        far: gap(&from.subject, &to.subject).all(),
        fit: fit(from, to),
        from_sung: from.subject.sung,
        to_sung: to.subject.sung,
        strained: log(speed(from.mix_bpm, to.subject.bpm)).abs() > 0.13,
        bold,
    };
    let luck = [rng.jitter(0.04), rng.jitter(0.04), rng.jitter(0.04), rng.jitter(0.04)];
    let stems = from.stems && to.stems;
    let mut roles = best_first(scores(&choice, before, luck).into_iter().filter(|(_, role)| stems || *role == Role::Fade).collect());
    roles.push(Role::Cut);
    roles
}

/// Where a song lands and how many bars it may then stay (a multiple of four).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    pub beat: i64,
    pub wanted: i64,
}

const MOST: [i64; 3] = [EIGHT, 24, 88];

pub struct Need {
    /// Track beats the song needs before its landing.
    pub before: f64,
    /// Track beats the song needs after the end of its body.
    pub after: f64,
}

/// The first place, best first, where a song can land with what it needs around it.
pub fn find_landing(bpb: i64, length: f64, picks: &Picks, stay: Stay, need: &Need) -> Option<Landing> {
    let available = |beat: i64| (((length - beat as f64 - need.after) / bpb as f64).floor() as i64).div_euclid(4) * 4;
    let feasible = |beat: i64| {
        beat as f64 >= need.before && available(beat) >= EIGHT
    };
    let general: Vec<i64> = picks.sung.iter().chain(&picks.bed).map(|piece| piece.beat).chain(picks.phrases.iter().copied()).collect();
    let chosen = match stay {
        Stay::Short => general.iter().copied().find(|beat| feasible(*beat)),
        Stay::Medium => picks
            .sung
            .iter()
            .take(4)
            .map(|piece| piece.beat)
            .find(|beat| feasible(*beat) && available(*beat) >= MOST[1])
            .or_else(|| general.iter().copied().find(|beat| feasible(*beat))),
        Stay::Long => {
            let top = picks.bed.first().map_or(0.0, |piece| piece.score);
            let mut band: Vec<i64> = picks.bed.iter().filter(|piece| piece.score >= top - 0.3).map(|piece| piece.beat).collect();
            band.sort_unstable();
            band.into_iter().find(|beat| feasible(*beat)).or_else(|| general.iter().copied().find(|beat| feasible(*beat)))
        }
    }?;
    let room = available(chosen);
    let wanted = match stay {
        Stay::Short => MOST[0],
        Stay::Medium => room.min(MOST[1]),
        Stay::Long => (room * 4 / 5 / 4 * 4).clamp(EIGHT, MOST[2]),
    };
    Some(Landing { beat: chosen, wanted })
}

/// A song that is placed on the timeline, in mix beats.
#[derive(Clone, Debug)]
pub struct Item {
    pub track: usize,
    pub mix_bpm: f64,
    pub shift: i64,
    pub counting: Counting,
    pub role_in: Role,
    pub role_out: Role,
    pub lin: f64,
    pub lout: f64,
    /// The track beat reached when the change in is over.
    pub landing: i64,
    /// Mix beats the song plays between its change in and its change out.
    pub body: f64,
    pub at: f64,
    /// Where the body ends and the change into the next song starts.
    pub t0: f64,
}

impl Item {
    pub fn start_beat(&self) -> f64 {
        self.landing as f64 - self.lin * self.counting.value()
    }

    pub fn beats(&self) -> f64 {
        self.lin + self.body + self.lout
    }
}

/// Places the songs one after the other from `start`, each starting where the body of the one before ends.
pub fn layout(items: &mut [Item], start: f64) {
    let mut at = start;
    for item in items.iter_mut() {
        item.at = at;
        item.t0 = at + item.lin + item.body;
        at = item.t0;
    }
}
