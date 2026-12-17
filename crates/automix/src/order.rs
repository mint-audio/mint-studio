//! Which songs of a few make the best set, and in which order.
//!
//! Ported from Mint `services/mix-rs/src/order.rs` (`Gap`, `force`, `gap`, `cost`, `curve`, `best`, `walk`), see PORTING.md.
//! Mint measured speed, notes and drum weight in the stems; Studio reads tempo, key and energy from the analysis, and the
//! share of a song that is sung from its sections. Mint gave up above 16 songs; here a greedy walk with 2-opt takes over.
use crate::rng::Rng;
use crate::tune::{best_agree, counts, key_gap, speed};
use crate::types::{Key, Vibe};
use libm::log;

/// What the order needs to know of a song.
#[derive(Clone, Copy, Debug)]
pub struct Subject<'a> {
    pub bpm: f64,
    pub key: Option<Key>,
    pub energy: f64,
    /// 0 to 1: how much of the song somebody sings.
    pub sung: f64,
    pub artist: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct Order {
    pub vibe: Vibe,
    pub lead: bool,
    /// How many of the songs are wanted.
    pub size: usize,
}

/// What changes between two songs, each from 0 for nothing to 1 for a lot.
#[derive(Clone, Copy, Debug)]
pub struct Gap {
    pub speed: f64,
    pub key: f64,
    pub force: f64,
}

impl Gap {
    pub fn all(&self) -> f64 {
        (self.speed * 0.5 + self.key * 0.4 + self.force * 0.1).max(self.speed * 0.8).max(self.key * 0.6)
    }
}

/// How hard a song hits: its energy and its speed.
fn force(song: &Subject) -> f64 {
    0.5 * song.energy + 0.5 * (log(song.bpm / 80.0) / 0.7).clamp(0.0, 1.0)
}

pub fn gap(a: &Subject, b: &Subject) -> Gap {
    // A song may count two beats for one of the other, but that still feels like another speed.
    let (by, own) = (log(speed(a.bpm, b.bpm)).abs(), counts(a.bpm, b.bpm));
    Gap {
        speed: ((by - 0.02).max(0.0) / 0.16 + if own == 1.0 { 0.0 } else { 0.2 }).min(1.0),
        key: key_gap(a.key, b.key),
        force: ((force(a) - force(b)).abs() / 0.35).min(1.0),
    }
}

/// How well one song's singer may go over the other's band; unknown keys say little.
pub fn sings_over(singer: &Subject, bed: &Subject) -> f64 {
    let fit = match (singer.key, bed.key) {
        (Some(a), Some(b)) => best_agree(a, b),
        _ => 0.3,
    };
    fit.clamp(0.0, 1.0) * (singer.sung / 0.5).min(1.0)
}

fn cost(a: &Subject, b: &Subject) -> f64 {
    let sings = sings_over(a, b).max(sings_over(b, a)).clamp(0.0, 1.0);
    let sum = gap(a, b).all() + 0.3 * (1.0 - sings);
    // One terrible change is worse than two that are so-so.
    sum + sum * sum
}

/// How lively the set should be at a share of its length.
fn curve(vibe: Vibe, at: f64) -> Option<f64> {
    match vibe {
        Vibe::Smooth => None,
        Vibe::Build => Some(at),
        Vibe::Wind => Some(1.0 - at),
        Vibe::Party => Some(0.4 + 0.6 * at),
    }
}

/// The places of the chosen songs in `songs`, the first song first.
pub fn best(songs: &[Subject], order: Order, rng: &mut Rng) -> Vec<usize> {
    let count = songs.len();
    let size = order.size.clamp(1, count.max(1)).min(count);
    if count < 2 {
        return (0..size).collect();
    }
    let mut costs = vec![vec![0.0; count]; count];
    for a in 0..count {
        for b in a + 1..count {
            let pair = cost(&songs[a], &songs[b]) + if songs[a].artist == songs[b].artist { 0.25 } else { 0.0 };
            let pair = (pair + rng.jitter(0.03)).max(0.0);
            (costs[a][b], costs[b][a]) = (pair, pair);
        }
    }
    let forces: Vec<f64> = songs.iter().map(force).collect();
    let rank: Vec<f64> = forces.iter().map(|own| forces.iter().filter(|other| *other < own).count() as f64 / (count - 1) as f64).collect();
    let away = |song: usize, slot: usize| curve(order.vibe, slot as f64 / (size - 1).max(1) as f64).map_or(0.0, |wanted| 0.3 * (rank[song] - wanted).abs());
    if count <= 16 {
        walk(&costs, size, order.lead, &away)
    } else {
        walk_large(&costs, size, order.lead, &away)
    }
}

/// The cheapest way through `size` of the songs. It knows the cheapest way through every set of them, so nothing is missed.
fn walk(costs: &[Vec<f64>], size: usize, lead: bool, away: &dyn Fn(usize, usize) -> f64) -> Vec<usize> {
    let count = costs.len();
    let at = |set: usize, last: usize| set * count + last;
    let mut sums = vec![f64::INFINITY; count << count];
    let mut from = vec![u8::MAX; count << count];
    for song in 0..if lead { 1 } else { count } {
        sums[at(1 << song, song)] = away(song, 0);
    }
    let mut best = (f64::INFINITY, 0, 0);
    for set in 1usize..1 << count {
        let slot = set.count_ones() as usize;
        if slot > size {
            continue;
        }
        for last in (0..count).filter(|last| set >> last & 1 == 1) {
            let sum = sums[at(set, last)];
            if !sum.is_finite() {
                continue;
            }
            if slot == size {
                if sum < best.0 {
                    best = (sum, set, last);
                }
                continue;
            }
            for next in (0..count).filter(|next| set >> next & 1 == 0) {
                let (place, sum) = (at(set | 1 << next, next), sum + costs[last][next] + away(next, slot));
                if sum < sums[place] {
                    (sums[place], from[place]) = (sum, last as u8);
                }
            }
        }
    }
    let (_, mut set, mut last) = best;
    let mut way = vec![last];
    while from[at(set, last)] != u8::MAX {
        let before = from[at(set, last)] as usize;
        set &= !(1 << last);
        last = before;
        way.push(last);
    }
    way.reverse();
    way
}

/// For more songs than the exact walk can take: the nearest song each time, then reversals of stretches while they help.
fn walk_large(costs: &[Vec<f64>], size: usize, lead: bool, away: &dyn Fn(usize, usize) -> f64) -> Vec<usize> {
    let count = costs.len();
    let first = if lead { 0 } else { (0..count).fold((0, f64::INFINITY), |best, song| if away(song, 0) < best.1 { (song, away(song, 0)) } else { best }).0 };
    let mut way = vec![first];
    let mut used = vec![false; count];
    used[first] = true;
    while way.len() < size {
        let last = way[way.len() - 1];
        let slot = way.len();
        let mut next = (usize::MAX, f64::INFINITY);
        for song in (0..count).filter(|song| !used[*song]) {
            let value = costs[last][song] + away(song, slot);
            if value < next.1 {
                next = (song, value);
            }
        }
        used[next.0] = true;
        way.push(next.0);
    }
    let total = |way: &[usize]| way.iter().enumerate().map(|(slot, song)| away(*song, slot)).sum::<f64>() + way.windows(2).map(|pair| costs[pair[0]][pair[1]]).sum::<f64>();
    let start = usize::from(lead);
    for _ in 0..4 {
        let mut better = false;
        for i in start..size {
            for j in i + 1..size {
                let mut tried = way.clone();
                tried[i..=j].reverse();
                if total(&tried) + 1e-12 < total(&way) {
                    way = tried;
                    better = true;
                }
            }
        }
        if !better {
            break;
        }
    }
    way
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_way_is_found_and_the_odd_one_stays_out() {
        // Songs on a line, and one far away from all of them.
        let places: [f64; 6] = [3.0, 0.0, 90.0, 1.0, 4.0, 2.0];
        let costs: Vec<Vec<f64>> = places.iter().map(|a| places.iter().map(|b| (a - b).abs()).collect()).collect();
        let way = walk(&costs, 5, false, &|_, _| 0.0);
        assert!(way == [1, 3, 5, 0, 4] || way == [4, 0, 5, 3, 1], "{way:?}");
        let way = walk(&costs, 6, true, &|_, _| 0.0);
        assert_eq!((way[0], way[5], way.len()), (0, 2, 6));
    }

    #[test]
    fn the_large_walk_keeps_the_lead_and_visits_each_song_once() {
        let places: Vec<f64> = (0..40).map(|i| f64::from((i * 37) % 41)).collect();
        let costs: Vec<Vec<f64>> = places.iter().map(|a| places.iter().map(|b| (a - b).abs()).collect()).collect();
        let way = walk_large(&costs, 30, true, &|_, _| 0.0);
        let mut seen = way.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!((way[0], way.len(), seen.len()), (0, 30, 30));
    }
}
