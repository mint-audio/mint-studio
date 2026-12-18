//! Crates, folders, smart crates, search, rules, sort, keyset paging and facets.

use crate::support::*;
use mint_studio_library::*;
use serde_json::json;

fn node(lib: &Library, parent: Option<&str>, kind: NodeKind, name: &str, smart: Option<Smart>) -> CrateNode {
    lib.crates_create(&CrateCreate { parent: parent.map(str::to_owned), kind, name: name.into(), position: None, smart }).unwrap()
}

fn rules(v: serde_json::Value) -> RuleGroup {
    serde_json::from_value(v).unwrap()
}

fn titles(page: &Page) -> Vec<String> {
    page.tracks.iter().map(|t| t.meta.title.clone()).collect()
}

/// Five analysed tracks with known tempo, key, energy and genre.
fn five(lib: &Library) -> Vec<Track> {
    let rows = [
        ("Glass Harbour", "Nova Field", "Deep House", 122.0, key(9, true), 0.62),
        ("Night Signal", "Example Artist", "Techno", 128.0, key(4, true), 0.80),
        ("Tidal Lines", "Nova Field", "House", 124.0, key(0, false), 0.55),
        ("Café Lumière", "Ünder Ground", "Deep House", 64.5, key(9, true), 0.30),
        ("Unknown Tempo", "Nobody", "Ambient", 90.0, key(2, false), 0.10),
    ];
    rows.iter()
        .enumerate()
        .map(|(i, (title, artist, genre, bpm, k, energy))| {
            let mut s = source(&format!("music/{title}.flac"), title, artist);
            s.genre = Some(genre.to_string());
            let tr = lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: Some(FileFacts { path: format!("/music/{title}.flac"), size_bytes: 10 }) }).unwrap();
            analyse(lib, &tr.uid, i as u64 + 1, *bpm, *k, *energy);
            lib.tracks_get(&Uids { uids: vec![tr.uid] }).unwrap().tracks.remove(0)
        })
        .collect()
}

#[test]
fn the_crate_tree_keeps_dense_positions_unique_names_and_no_cycles() {
    let t = open();
    let gigs = node(&t.lib, None, NodeKind::Folder, "Gigs", None);
    let club = node(&t.lib, Some(&gigs.uid), NodeKind::Crate, "Harbour Club", None);
    let first = t.lib.crates_create(&CrateCreate { parent: Some(gigs.uid.clone()), kind: NodeKind::Crate, name: "Opening".into(), position: Some(0), smart: None }).unwrap();
    assert_eq!(first.position, 0);
    let e = t.lib.crates_create(&CrateCreate { parent: Some(gigs.uid.clone()), kind: NodeKind::Crate, name: "harbour CLUB".into(), position: None, smart: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::DuplicateName);
    let e = t.lib.crates_create(&CrateCreate { parent: Some(club.uid.clone()), kind: NodeKind::Crate, name: "x".into(), position: None, smart: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotAFolder);
    let e = t.lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Smart, name: "x".into(), position: None, smart: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let inner = node(&t.lib, Some(&gigs.uid), NodeKind::Folder, "Archive", None);
    let e = t.lib.crates_update(&CrateUpdate { uid: gigs.uid.clone(), parent: Some(Some(inner.uid.clone())), ..CrateUpdate::default() }).unwrap_err();
    assert_eq!(e.code, ErrorCode::Cycle);

    // Moving to the top level renumbers both sibling lists.
    t.lib.crates_update(&CrateUpdate { uid: first.uid.clone(), parent: Some(None), position: Some(0), ..CrateUpdate::default() }).unwrap();
    let tree = t.lib.crates_tree().unwrap();
    assert_schema("library-crates", &tree);
    let shape: Vec<(&str, u32)> = tree.nodes.iter().map(|n| (n.name.as_str(), n.position)).collect();
    assert_eq!(shape, [("Opening", 0), ("Gigs", 1), ("Harbour Club", 0), ("Archive", 1)]);

    let deleted = t.lib.crates_delete(&UidArg { uid: gigs.uid }).unwrap();
    assert_eq!(deleted.deleted, 3);
    assert_eq!(t.lib.crates_tree().unwrap().nodes.len(), 1);
}

#[test]
fn crate_entries_keep_their_hand_set_order() {
    let t = open();
    let tracks = five(&t.lib);
    let uids: Vec<String> = tracks.iter().map(|t| t.uid.clone()).collect();
    let c = node(&t.lib, None, NodeKind::Crate, "Set", None);
    let r = t.lib.crates_add(&CratesAdd { crate_: c.uid.clone(), tracks: vec![uids[0].clone(), uids[1].clone(), uids[0].clone()], position: None }).unwrap();
    assert_eq!((r.added, r.already_present), (1 + 1, 1));
    t.lib.crates_add(&CratesAdd { crate_: c.uid.clone(), tracks: vec![uids[2].clone()], position: Some(1) }).unwrap();
    let scoped = |lib: &Library| titles(&lib.tracks_query(&Query { scope: Some(Scope::Crate { crate_: c.uid.clone() }), ..query(10) }).unwrap());
    assert_eq!(scoped(&t.lib), ["Glass Harbour", "Tidal Lines", "Night Signal"]);
    t.lib.crates_reorder(&CratesRemove { crate_: c.uid.clone(), tracks: vec![uids[1].clone(), uids[0].clone(), uids[2].clone()] }).unwrap();
    assert_eq!(scoped(&t.lib), ["Night Signal", "Glass Harbour", "Tidal Lines"]);
    let e = t.lib.crates_reorder(&CratesRemove { crate_: c.uid.clone(), tracks: vec![uids[1].clone()] }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let removed = t.lib.crates_remove(&CratesRemove { crate_: c.uid.clone(), tracks: vec![uids[0].clone()] }).unwrap();
    assert_eq!(removed.removed, 1);
    assert_eq!(scoped(&t.lib), ["Night Signal", "Tidal Lines"]);
    // Removing a track from the library closes the gap in its crates.
    t.lib.tracks_remove(&Uids { uids: vec![uids[1].clone()] }).unwrap();
    assert_eq!(scoped(&t.lib), ["Tidal Lines"]);
    let e = t.lib.tracks_query(&Query { sort: Some(vec![SortSpec { field: SortField::Position, dir: Dir::Asc }]), ..query(10) }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidQuery);
}

#[test]
fn search_folds_diacritics_prefixes_the_last_word_and_ranks_titles_first() {
    let t = open();
    five(&t.lib);
    let find = |text: &str| titles(&t.lib.tracks_query(&Query { text: Some(text.into()), ..query(10) }).unwrap());
    assert_eq!(find("glass harb"), ["Glass Harbour"]);
    assert_eq!(find("cafe lumi"), ["Café Lumière"]);
    assert_eq!(find("under"), ["Café Lumière"], "artist Ünder Ground");
    assert_eq!(find("\"tidal lines\""), ["Tidal Lines"]);
    // A title hit (weight 4) ranks above an album hit (weight 1).
    let mut tidal = source("music/x.flac", "Something", "Wave Maker");
    tidal.album = Some("Tidal Lines".into());
    t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: tidal, file: None }).unwrap();
    assert_eq!(find("tidal"), ["Tidal Lines", "Something"]);
    let e = t.lib.tracks_query(&Query { sort: Some(vec![SortSpec { field: SortField::Relevance, dir: Dir::Desc }]), ..query(10) }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidQuery);
}

#[test]
fn rules_cover_text_numbers_bpm_near_key_compatibility_tags_and_dates() {
    let t = open();
    let tracks = five(&t.lib);
    let filter = |v: serde_json::Value| {
        let mut out = titles(&t.lib.tracks_query(&Query { filter: Some(rules(v)), sort: Some(vec![SortSpec { field: SortField::Title, dir: Dir::Asc }]), ..query(50) }).unwrap());
        out.sort();
        out
    };
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "bpm", "op": "between", "value": [120, 126]}]})), ["Glass Harbour", "Tidal Lines"]);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "genre", "op": "contains", "value": "HOUSE"}]})), ["Café Lumière", "Glass Harbour", "Tidal Lines"]);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "artist", "op": "starts_with", "value": "under"}]})), ["Café Lumière"]);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "title", "op": "is", "value": "cafe lumiere"}]})), ["Café Lumière"]);
    // 128 ± 2 %, also halves: 64.5 is within 2 % of 64.
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "bpm", "op": "near", "value": {"bpm": 128, "pct": 2, "half_double": true}}]})), ["Café Lumière", "Night Signal"]);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "bpm", "op": "near", "value": {"bpm": 128, "pct": 2, "half_double": false}}]})), ["Night Signal"]);
    // A minor (8A): compatible 8A, 7A, 9A, 8B (C major). E minor is 9A.
    assert_eq!(
        filter(json!({"match": "all", "rules": [{"field": "key", "op": "compatible_with", "value": {"tonic": 9, "mode": "minor"}}]})),
        ["Café Lumière", "Glass Harbour", "Night Signal", "Tidal Lines"]
    );
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "key", "op": "is", "value": {"tonic": 2, "mode": "major"}}]})), ["Unknown Tempo"]);
    assert_eq!(filter(json!({"match": "any", "rules": [{"field": "energy", "op": "gte", "value": 0.8}, {"field": "energy", "op": "lt", "value": 0.2}]})), ["Night Signal", "Unknown Tempo"]);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "date_added", "op": "in_last_days", "value": 1}, {"field": "analyzed", "op": "is", "value": true}]})).len(), 5);
    assert!(filter(json!({"match": "all", "rules": [{"field": "last_played", "op": "in_last_days", "value": 30}]})).is_empty());
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "last_played", "op": "not_in_last_days", "value": 30}]})).len(), 5);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "date_added", "op": "before", "value": "2000-01-01"}]})).len(), 0);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "comment", "op": "is_empty"}, {"field": "source", "op": "is", "value": LOCAL}]})).len(), 5);

    let genre = t.lib.tags_catalog().unwrap().categories[0].uid.clone();
    let deep = t.lib.tags_create(&TagCreate { category: genre, name: "Deep".into(), position: None }).unwrap();
    t.lib.tracks_tag(&TagTracks { uids: vec![tracks[0].uid.clone(), tracks[3].uid.clone()], add: vec![deep.uid.clone()], remove: vec![] }).unwrap();
    t.lib.tracks_update(&TrackUpdate { uid: tracks[1].uid.clone(), rating: Some(5), colour: Some(Some(Colour::Red)), ..TrackUpdate::default() }).unwrap();
    assert_eq!(
        filter(json!({"match": "all", "rules": [{"match": "any", "rules": [{"field": "tag", "op": "has_any", "value": [deep.uid]}, {"field": "rating", "op": "gte", "value": 4}]}]})),
        ["Café Lumière", "Glass Harbour", "Night Signal"]
    );
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "tag", "op": "has_none", "value": [deep.uid]}]})).len(), 3);
    assert_eq!(filter(json!({"match": "all", "rules": [{"field": "colour", "op": "not_in", "value": ["red"]}]})).len(), 4);

    let refused = |v: serde_json::Value| t.lib.tracks_query(&Query { filter: Some(rules(v)), ..query(10) }).unwrap_err().code;
    assert_eq!(refused(json!({"match": "all", "rules": [{"field": "bpm", "op": "between", "value": [130, 120]}]})), ErrorCode::InvalidRule);
    assert_eq!(refused(json!({"match": "all", "rules": [{"field": "tag", "op": "has_any", "value": ["01JF8Z3K7Q0000000000000000"]}]})), ErrorCode::InvalidRule);
    let deep5 = json!({"match": "all", "rules": [{"match": "all", "rules": [{"match": "all", "rules": [{"match": "all", "rules": [{"match": "all", "rules": [{"field": "rating", "op": "eq", "value": 1}]}]}]}]}]});
    assert_eq!(refused(deep5), ErrorCode::InvalidRule);
}

#[test]
fn smart_crates_evaluate_on_read_honour_limits_and_refuse_recursion() {
    let t = open();
    let tracks = five(&t.lib);
    let smart = Smart {
        rules: rules(json!({"match": "all", "rules": [{"field": "key", "op": "compatible_with", "value": {"tonic": 9, "mode": "minor"}}]})),
        limit: Some(SmartLimit { count: 2, sort: vec![SortSpec { field: SortField::Energy, dir: Dir::Asc }] }),
    };
    let folder = node(&t.lib, None, NodeKind::Folder, "Prep", None);
    let warm = node(&t.lib, Some(&folder.uid), NodeKind::Smart, "Warm-up", Some(smart));
    assert_eq!(warm.count, 2);
    let page = t.lib.tracks_query(&Query { scope: Some(Scope::Crate { crate_: warm.uid.clone() }), sort: Some(vec![SortSpec { field: SortField::Energy, dir: Dir::Asc }]), ..query(10) }).unwrap();
    assert_eq!(titles(&page), ["Café Lumière", "Tidal Lines"]);
    // Evaluated on read: a new matching low-energy track enters.
    let mut s = source("music/new.flac", "Quiet Harbour", "X");
    s.genre = Some("Ambient".into());
    let new = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None }).unwrap();
    analyse(&t.lib, &new.uid, 99, 100.0, key(4, true), 0.05);
    let page = t.lib.tracks_query(&Query { scope: Some(Scope::Crate { crate_: warm.uid.clone() }), sort: Some(vec![SortSpec { field: SortField::Energy, dir: Dir::Asc }]), ..query(10) }).unwrap();
    assert_eq!(titles(&page), ["Quiet Harbour", "Café Lumière"]);

    // A folder scope unions its crates and smart crates.
    let hand = node(&t.lib, Some(&folder.uid), NodeKind::Crate, "Hand", None);
    t.lib.crates_add(&CratesAdd { crate_: hand.uid.clone(), tracks: vec![tracks[1].uid.clone(), tracks[3].uid.clone()], position: None }).unwrap();
    let all = t.lib.tracks_query(&Query { scope: Some(Scope::Crate { crate_: folder.uid.clone() }), ..query(10) }).unwrap();
    assert_eq!(all.total, 3);
    let tree = t.lib.crates_tree().unwrap();
    assert_eq!(tree.nodes.iter().find(|n| n.uid == folder.uid).unwrap().count, 3);
    assert_schema("library-crates", &tree);

    // Crate rules: a crate or folder is fine, a smart crate is refused.
    let in_hand = rules(json!({"match": "all", "rules": [{"field": "crate", "op": "in", "value": folder.uid}]}));
    assert_eq!(t.lib.tracks_query(&Query { filter: Some(in_hand), ..query(10) }).unwrap().total, 2);
    let e = t
        .lib
        .crates_create(&CrateCreate {
            parent: None,
            kind: NodeKind::Smart,
            name: "Loop".into(),
            position: None,
            smart: Some(Smart { rules: rules(json!({"match": "all", "rules": [{"field": "crate", "op": "in", "value": warm.uid}]})), limit: None }),
        })
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidRule);
}

#[test]
fn keyset_pages_cover_every_row_once_with_nulls_last_and_facets_on_the_first_page() {
    let t = open();
    // 23 tracks: bpm 120..131 repeating, every fifth without analysis (null bpm).
    let mut uids = Vec::new();
    for i in 0..23u64 {
        let tr = ensure(&t.lib, &format!("t{i:02}.flac"), &format!("Track {i:02}"), &format!("Artist {}", i % 3));
        if i % 5 != 0 {
            analyse(&t.lib, &tr.uid, 1000 + i, 120.0 + (i % 12) as f64, key((i % 12) as u8, i % 2 == 0), 0.5);
        }
        uids.push(tr.uid);
    }
    for dir in [Dir::Asc, Dir::Desc] {
        let mut q = Query {
            sort: Some(vec![SortSpec { field: SortField::Bpm, dir }]),
            facets: Some(vec![FacetField::Bpm, FacetField::Key, FacetField::Artist, FacetField::Source]),
            ..query(4)
        };
        let mut seen = Vec::new();
        let mut bpms = Vec::new();
        let mut pages = 0;
        loop {
            let page = t.lib.tracks_query(&q).unwrap();
            assert_schema("library-page", &page);
            assert_eq!(page.total, 23);
            if pages == 0 {
                let facets = page.facets.as_ref().unwrap();
                assert_eq!(facets[&FacetField::Artist].iter().map(|f| f.count).sum::<u64>(), 23);
                assert_eq!(facets[&FacetField::Source], [FacetValue { value: json!(LOCAL), count: 23 }]);
                let null_bpm = facets[&FacetField::Bpm].iter().find(|f| f.value.is_null()).unwrap();
                assert_eq!(null_bpm.count, 5);
                assert!(facets[&FacetField::Key].iter().any(|f| f.value == json!("3B")));
            } else {
                assert!(page.facets.is_none());
            }
            pages += 1;
            seen.extend(page.tracks.iter().map(|t| t.uid.clone()));
            bpms.extend(page.tracks.iter().map(|t| t.meta.bpm));
            match page.next {
                Some(next) => q.cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(pages, 6);
        let mut sorted = seen.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 23, "every track exactly once");
        let known: Vec<f64> = bpms.iter().flatten().copied().collect();
        assert_eq!(known.len(), 18);
        assert!(bpms[18..].iter().all(Option::is_none), "nulls last in {dir:?}");
        let mut expect = known.clone();
        expect.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if dir == Dir::Desc {
            expect.reverse();
        }
        assert_eq!(known, expect);
    }
    // A cursor from another query is refused.
    let first = t.lib.tracks_query(&Query { sort: Some(vec![SortSpec { field: SortField::Bpm, dir: Dir::Asc }]), ..query(4) }).unwrap();
    let other = Query { sort: Some(vec![SortSpec { field: SortField::Title, dir: Dir::Asc }]), cursor: first.next.clone(), ..query(4) };
    assert_eq!(t.lib.tracks_query(&other).unwrap_err().code, ErrorCode::InvalidCursor);
    let garbage = Query { cursor: Some("%%%".into()), ..query(4) };
    assert_eq!(t.lib.tracks_query(&garbage).unwrap_err().code, ErrorCode::InvalidCursor);
}

#[test]
fn pages_over_ties_on_a_float_with_no_short_decimal_form_cover_every_row_once() {
    let t = open();
    // 120.50296295838601 does not survive a decimal round trip through serde_json's default parser.
    let bpm = 120.50296295838601;
    for i in 0..6u64 {
        let tr = ensure(&t.lib, &format!("tie{i}.flac"), &format!("Tie {i}"), "Fictional Artist");
        analyse(&t.lib, &tr.uid, 2000 + i, bpm, key(0, false), 0.25 + i as f64 / 7.0);
    }
    for field in [SortField::Bpm, SortField::Energy] {
        let mut q = Query { sort: Some(vec![SortSpec { field, dir: Dir::Asc }]), ..query(2) };
        let mut seen = Vec::new();
        for _ in 0..10 {
            let page = t.lib.tracks_query(&q).unwrap();
            seen.extend(page.tracks.iter().map(|t| t.uid.clone()));
            match page.next {
                Some(next) => q.cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(seen.len(), 6, "{field:?}: {seen:?}");
        let mut distinct = seen.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 6, "{field:?}: every track exactly once");
    }
    // A cursor whose float key was tampered with is refused.
    use base64::Engine;
    let first = t.lib.tracks_query(&Query { sort: Some(vec![SortSpec { field: SortField::Bpm, dir: Dir::Asc }]), ..query(2) }).unwrap();
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(first.next.unwrap()).unwrap();
    let mut cursor: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(cursor["k"][0]["r"], json!(format!("{:016x}", f64::to_bits(bpm))));
    cursor["k"][0]["r"] = json!("not-hex");
    let tampered = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor).unwrap());
    let q = Query { sort: Some(vec![SortSpec { field: SortField::Bpm, dir: Dir::Asc }]), cursor: Some(tampered), ..query(2) };
    assert_eq!(t.lib.tracks_query(&q).unwrap_err().code, ErrorCode::InvalidCursor);
}
