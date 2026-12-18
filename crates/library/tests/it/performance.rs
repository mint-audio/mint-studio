//! 100 000 fictional tracks: a search page and a smart-crate page must each answer in under 50 ms.

use crate::support::*;
use mint_studio_library::*;
use serde_json::json;
use std::time::{Duration, Instant};

const TRACKS: usize = 100_000;
const WORDS: [&str; 24] = [
    "Glass", "Harbour", "Night", "Signal", "Tidal", "Lines", "Ember", "Drift", "Velvet", "Echo", "Neon", "Orbit", "Static", "Bloom", "Copper", "Mirage",
    "Pulse", "Saffron", "Cobalt", "Hollow", "Lantern", "Quartz", "Riven", "Solace",
];
const GENRES: [&str; 8] = ["Deep House", "Tech House", "Techno", "House", "Breaks", "Disco", "Ambient", "Minimal"];

/// A small deterministic generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[(self.next() % items.len() as u64) as usize]
    }
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn time(runs: usize, mut f: impl FnMut() -> Page) -> (Duration, Page) {
    let mut times = Vec::new();
    let mut page = None;
    for _ in 0..runs {
        let started = Instant::now();
        page = Some(f());
        times.push(started.elapsed());
    }
    (median(times), page.unwrap())
}

#[test]
fn search_and_smart_crate_pages_answer_in_under_50_ms_on_100k_tracks() {
    let t = open();
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let started = Instant::now();
    for batch in 0..(TRACKS / 5000) {
        t.lib
            .transaction(|tx| {
                for i in batch * 5000..(batch + 1) * 5000 {
                    let title = format!("{} {} {}", rng.pick(&WORDS), rng.pick(&WORDS), i);
                    let artist = format!("{} {}", rng.pick(&WORDS), rng.pick(&["Field", "Collective", "Unit", "Club"]));
                    let mut s = source(&format!("music/{i:06}.flac"), &title, &artist);
                    s.genre = Some(rng.pick(&GENRES).to_owned());
                    s.duration_sec = Some(180.0 + (rng.next() % 300) as f64);
                    let tr = tx.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None })?;
                    tx.tracks_set_content_hash(&SetContentHash { uid: tr.uid.clone(), content_hash: hash(i as u64 + 1) })?;
                    let bpm = 70.0 + (rng.next() % 11_000) as f64 / 100.0;
                    let k = key((rng.next() % 12) as u8, rng.next() % 2 == 0);
                    let energy = (rng.next() % 1000) as f64 / 1000.0;
                    tx.tracks_set_analysis(&SetAnalysis { content_hash: hash(i as u64 + 1), summary: summary(Some(bpm), Some(k), energy) })?;
                }
                Ok(())
            })
            .unwrap();
    }
    println!("inserted {TRACKS} tracks with analysis in {:.1} s", started.elapsed().as_secs_f64());

    // Search: text, relevance, first page of 100 with three facets.
    let search = Query { text: Some("glass harb".into()), facets: Some(vec![FacetField::Genre, FacetField::Key, FacetField::Bpm]), ..query(100) };
    let (search_ms, page) = time(5, || t.lib.tracks_query(&search).unwrap());
    assert!(page.total > 100, "{}", page.total);
    assert!(page.tracks.iter().all(|t| {
        let text = format!("{} {}", t.meta.title, t.meta.artist).to_lowercase();
        text.contains("glass") && text.contains("harb")
    }));
    let next = Query { cursor: page.next.clone(), ..search.clone() };
    let (next_ms, page2) = time(5, || t.lib.tracks_query(&next).unwrap());
    assert_eq!(page2.tracks.len(), 100);

    // The contract's budget query: text, a three-rule filter, a sort and three facets.
    let filter: RuleGroup = serde_json::from_value(json!({"match": "all", "rules": [
        {"field": "bpm", "op": "between", "value": [110, 130]},
        {"field": "genre", "op": "contains", "value": "house"},
        {"field": "energy", "op": "gte", "value": 0.2}
    ]}))
    .unwrap();
    let budget = Query {
        text: Some("night".into()),
        filter: Some(filter),
        sort: Some(vec![SortSpec { field: SortField::Bpm, dir: Dir::Asc }]),
        facets: Some(vec![FacetField::Genre, FacetField::Key, FacetField::Bpm]),
        ..query(100)
    };
    let (budget_ms, budget_page) = time(5, || t.lib.tracks_query(&budget).unwrap());
    let budget_next = Query { cursor: budget_page.next.clone(), ..budget.clone() };
    let (budget_next_ms, _) = time(5, || t.lib.tracks_query(&budget_next).unwrap());

    // Smart crate: bpm range, key compatibility and genre, sorted by energy.
    let smart = Smart {
        rules: serde_json::from_value(json!({"match": "all", "rules": [
            {"field": "bpm", "op": "between", "value": [120, 126]},
            {"field": "key", "op": "compatible_with", "value": {"tonic": 9, "mode": "minor"}},
            {"field": "genre", "op": "contains", "value": "house"}
        ]}))
        .unwrap(),
        limit: None,
    };
    let node = t.lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Smart, name: "Warm-up 120-126".into(), position: None, smart: Some(smart) }).unwrap();
    let crate_query = Query { scope: Some(Scope::Crate { crate_: node.uid.clone() }), sort: Some(vec![SortSpec { field: SortField::Energy, dir: Dir::Asc }]), ..query(100) };
    let (smart_ms, smart_page) = time(5, || t.lib.tracks_query(&crate_query).unwrap());
    assert!(smart_page.total > 100, "{}", smart_page.total);
    let energies: Vec<f64> = smart_page.tracks.iter().map(|t| t.analysis.as_ref().unwrap().energy.unwrap()).collect();
    assert!(energies.windows(2).all(|w| w[0] <= w[1]));
    assert!(smart_page.tracks.iter().all(|t| (120.0..=126.0).contains(&t.meta.bpm.unwrap())));

    println!(
        "median of 5 on {TRACKS} tracks: search page {:.1} ms (total {}), next search page {:.1} ms, \
         text+3 rules+sort+3 facets {:.1} ms, its next page {:.1} ms, smart-crate page {:.1} ms (total {})",
        search_ms.as_secs_f64() * 1000.0,
        page.total,
        next_ms.as_secs_f64() * 1000.0,
        budget_ms.as_secs_f64() * 1000.0,
        budget_next_ms.as_secs_f64() * 1000.0,
        smart_ms.as_secs_f64() * 1000.0,
        smart_page.total
    );
    assert!(search_ms < Duration::from_millis(50), "search page took {search_ms:?}");
    assert!(smart_ms < Duration::from_millis(50), "smart-crate page took {smart_ms:?}");
    assert!(budget_ms <= Duration::from_millis(100), "budget first page took {budget_ms:?}");
    assert!(budget_next_ms <= Duration::from_millis(30), "budget next page took {budget_next_ms:?}");
}
