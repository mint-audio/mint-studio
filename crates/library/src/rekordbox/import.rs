//! rekordbox XML import (docs/library.md, rekordbox XML). Three streaming passes over the file:
//! the first checks that it is a well-formed `DJ_PLAYLISTS` document (so a broken file imports
//! nothing), the second applies `COLLECTION` 500 tracks per transaction, the third `PLAYLISTS`.

use super::location::{self, Platform};
use super::xml::{Attrs, Ev, XmlReader};
use super::{key, GridsMode, LostWhat, OnConflict, PathMap, ReportBuilder, ReportDirection, RekordboxImport, WarningCode};
use crate::cues::load_cues;
use crate::error::{invalid, LibraryError, Result};
use crate::grids::{load_grid, override_beats};
use crate::host::Host;
use crate::jobs::{self, JobCtl};
use crate::tracks::{location_owner, EnsureTrack, OverridesUpdate, SourceTrack, TrackUpdate, FILE_PLUGIN};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{check_uid, clip_chars, local_midnight_ms};
use crate::{ErrorCode, Library};
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const BATCH: usize = 500;

/// One `TRACK` of `COLLECTION` with its `TEMPO` and `POSITION_MARK` children.
struct XmlTrack {
    attrs: Attrs,
    tempos: Vec<Attrs>,
    marks: Vec<Attrs>,
}

/// How a track's XML values meet the library's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The track was created by this import: the XML is all there is.
    Created,
    Merge,
    PreferXml,
    KeepLibrary,
}

impl Mode {
    fn takes_xml(self) -> bool {
        matches!(self, Mode::Created | Mode::PreferXml)
    }
}

struct Ctx {
    opts: RekordboxImport,
    platform: Platform,
    offset_ms: f64,
    path_map: Vec<PathMap>,
    host: Option<Arc<dyn Host>>,
    report: ReportBuilder,
    /// `TrackID` → track uid.
    by_id: HashMap<String, String>,
    /// Decoded path (compared per platform) → track uid.
    by_path: HashMap<String, String>,
}

/// Checks the input, takes the job and starts it.
pub(crate) fn start(lib: &Library, input: &RekordboxImport) -> Result<jobs::JobArg> {
    let path = super::absolute(&input.path, "path")?;
    if input.offset_ms.is_some_and(|o| !o.is_finite() || o.abs() > 60_000.0) {
        return invalid("offset_ms must be within ±60000");
    }
    if let Some(folder) = &input.into_folder {
        check_uid(folder, "into_folder")?;
        let kind: Option<String> = lib.read(|tx| Ok(tx.conn().query_row("SELECT kind FROM crate_nodes WHERE uid = ?1", [folder], |r| r.get(0)).optional()?))?;
        match kind.as_deref() {
            Some("folder") => {}
            Some(_) => return Err(LibraryError::new(ErrorCode::NotAFolder, format!("{folder} is not a folder"))),
            None => return Err(LibraryError::new(ErrorCode::NotFound, format!("no folder {folder}"))),
        }
    }
    let ctl = jobs::begin(lib, JobKind::RekordboxImport, "library", None)?;
    let input = input.clone();
    jobs::spawn(lib, ctl, move |lib, ctl| run(lib, ctl, input, &path).map(Some))
}

fn run(lib: &Library, ctl: &JobCtl, opts: RekordboxImport, path: &Path) -> Result<String> {
    let mut ctx = Ctx {
        platform: Platform::current(),
        offset_ms: opts.offset_ms.unwrap_or(0.0),
        path_map: opts.path_map.clone().unwrap_or_default(),
        host: lib.host(),
        report: ReportBuilder::new(ReportDirection::Import, path.to_string_lossy().into_owned()),
        by_id: HashMap::new(),
        by_path: HashMap::new(),
        opts,
    };
    let (product, total) = validate(path)?;
    ctx.report.product = product;
    jobs::progress(lib, ctl, |p| p.total = Some(total));
    import_collection(lib, ctl, &mut ctx, path)?;
    import_playlists(lib, ctl, &mut ctx, path)?;
    let report = ctx.report.finish();
    super::write_report(&lib.paths().dir.join("reports"), "rekordbox-import", &report)
}

/// The parent of the element just read: for a non-empty start tag the stack holds it too.
fn parent(r: &XmlReader, empty: bool) -> Option<&str> {
    let n = r.stack.len();
    let i = if empty { n.checked_sub(1)? } else { n.checked_sub(2)? };
    r.at(i)
}

/// Pass 1: the whole file is a well-formed `DJ_PLAYLISTS` document. Returns `PRODUCT` and the
/// number of collection tracks.
fn validate(path: &Path) -> Result<(Option<String>, u64)> {
    let mut r = XmlReader::open(path)?;
    let mut product = None;
    let mut tracks = 0;
    loop {
        match r.next()? {
            Ev::Start { name, attrs, empty } => {
                let parent = parent(&r, empty);
                if name == "PRODUCT" && parent == Some("DJ_PLAYLISTS") {
                    let name = attrs.text("Name").unwrap_or("");
                    let version = attrs.text("Version").unwrap_or("");
                    let p = format!("{name} {version}").trim().to_owned();
                    product = (!p.is_empty()).then_some(p);
                } else if name == "TRACK" && parent == Some("COLLECTION") {
                    tracks += 1;
                }
            }
            Ev::End => {}
            Ev::Eof => return Ok((product, tracks)),
        }
    }
}

/// Reads the children of a non-empty `TRACK`.
fn read_track(r: &mut XmlReader, attrs: Attrs) -> Result<XmlTrack> {
    let mut t = XmlTrack { attrs, tempos: Vec::new(), marks: Vec::new() };
    let depth = r.stack.len();
    loop {
        match r.next()? {
            Ev::Start { name, attrs, empty } => {
                match name.as_str() {
                    "TEMPO" => t.tempos.push(attrs),
                    "POSITION_MARK" => t.marks.push(attrs),
                    _ => {}
                }
                if !empty {
                    r.skip()?;
                }
            }
            Ev::End if r.stack.len() < depth => return Ok(t),
            Ev::End => {}
            Ev::Eof => return invalid("unexpected end of file inside TRACK"),
        }
    }
}

/// Pass 2.
fn import_collection(lib: &Library, ctl: &JobCtl, ctx: &mut Ctx, path: &Path) -> Result<()> {
    let mut r = XmlReader::open(path)?;
    let mut batch: Vec<XmlTrack> = Vec::with_capacity(BATCH);
    loop {
        let ev = r.next()?;
        match ev {
            Ev::Start { name, attrs, empty } if name == "TRACK" && parent(&r, empty) == Some("COLLECTION") => {
                let t = if empty { XmlTrack { attrs, tempos: Vec::new(), marks: Vec::new() } } else { read_track(&mut r, attrs)? };
                batch.push(t);
                if batch.len() == BATCH {
                    apply_batch(lib, ctl, ctx, std::mem::take(&mut batch))?;
                }
            }
            Ev::Eof => break,
            _ => {}
        }
    }
    apply_batch(lib, ctl, ctx, batch)
}

fn apply_batch(lib: &Library, ctl: &JobCtl, ctx: &mut Ctx, batch: Vec<XmlTrack>) -> Result<()> {
    if ctl.cancelled() {
        return Err(LibraryError::new(ErrorCode::Cancelled, "cancelled"));
    }
    if batch.is_empty() {
        return Ok(());
    }
    let n = batch.len() as u64;
    // A transaction may run twice (after recovery from corruption): work on a copy of the maps
    // and the report, and keep them only when it commits.
    let (report, by_id, by_path) = lib.transaction(|tx| {
        let mut local = Ctx {
            opts: ctx.opts.clone(),
            platform: ctx.platform,
            offset_ms: ctx.offset_ms,
            path_map: ctx.path_map.clone(),
            host: ctx.host.clone(),
            report: ReportBuilder::new(ReportDirection::Import, String::new()),
            by_id: HashMap::new(),
            by_path: HashMap::new(),
        };
        // Lookups see the earlier batches' tracks.
        for t in &batch {
            apply_track(tx, ctx, &mut local, t)?;
        }
        Ok((local.report, local.by_id, local.by_path))
    })?;
    ctx.report.absorb(report);
    ctx.by_id.extend(by_id);
    ctx.by_path.extend(by_path);
    jobs::progress(lib, ctl, |p| p.done += n);
    Ok(())
}

impl ReportBuilder {
    fn absorb(&mut self, other: ReportBuilder) {
        let c = &mut self.counts;
        let o = other.counts;
        c.tracks += o.tracks;
        c.tracks_created += o.tracks_created;
        c.tracks_matched += o.tracks_matched;
        c.tracks_file_missing += o.tracks_file_missing;
        c.folders += o.folders;
        c.playlists += o.playlists;
        c.playlist_entries += o.playlist_entries;
        c.hot_cues += o.hot_cues;
        c.memory_cues += o.memory_cues;
        c.loops += o.loops;
        c.memory_cues_deduplicated += o.memory_cues_deduplicated;
        c.grids += o.grids;
        for (what, count) in other.lost {
            self.lose(what, count);
        }
        self.warnings.extend(other.warnings);
    }
}

/// The library track with a stored location at `path`, comparing per platform.
fn find_location(tx: &Tx, path: &str, platform: Platform) -> Result<Option<String>> {
    let sql = if platform.case_insensitive() {
        "SELECT track FROM track_locations WHERE path = ?1 COLLATE NOCASE OR (plugin_id = ?2 AND track_id = ?1 COLLATE NOCASE) LIMIT 1"
    } else {
        "SELECT track FROM track_locations WHERE path = ?1 OR (plugin_id = ?2 AND track_id = ?1) LIMIT 1"
    };
    for v in location::variants(path, platform) {
        let found: Option<String> = tx.conn().prepare_cached(sql)?.query_row(params![v, FILE_PLUGIN], |r| r.get(0)).optional()?;
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

/// `ctx` holds what earlier batches built; `local` collects this batch's results.
fn apply_track(tx: &Tx, ctx: &Ctx, local: &mut Ctx, t: &XmlTrack) -> Result<()> {
    local.report.counts.tracks += 1;
    let xml_id = t.attrs.text("TrackID").map(str::to_owned);
    let xml_id = xml_id.as_deref();
    let Some(decoded) = t.attrs.get("Location").and_then(|l| location::decode(l.trim(), local.platform)) else {
        let loc = t.attrs.get("Location").unwrap_or("");
        local.report.warn(WarningCode::LocationUnparsable, format!("Location {loc:?} cannot be read; the track was skipped"), xml_id, None);
        return Ok(());
    };
    let path = location::map_path(&decoded, &local.path_map, local.platform);
    if path.chars().count() > 2048 {
        local.report.warn(WarningCode::LocationUnparsable, "The path is longer than 2048 characters; the track was skipped", xml_id, None);
        return Ok(());
    }
    let key = location::path_key(&path, local.platform);
    if let Some(uid) = ctx.by_path.get(&key).or_else(|| local.by_path.get(&key)).cloned() {
        local.report.warn(WarningCode::DuplicateLocation, format!("{path} is listed twice; its cues join the first TRACK"), xml_id, Some(&uid));
        if let Some(id) = xml_id {
            local.by_id.insert(id.to_owned(), uid.clone());
        }
        let mode = conflict_mode(local.opts.on_conflict);
        return tx.transaction(|tx| apply_marks(tx, local, &uid, &t.marks, mode, xml_id));
    }
    let on_disk = location::variants(&path, local.platform)
        .into_iter()
        .find_map(|p| std::fs::metadata(&p).ok().filter(|m| m.is_file()).map(|m| (p, m.len())));
    let mut created = false;
    let uid = match find_location(tx, &path, local.platform)? {
        Some(uid) => uid,
        None => {
            let located = match (&on_disk, &local.host) {
                (Some((p, _)), Some(host)) => host.locate(p),
                _ => None,
            };
            match located {
                Some(l) => match location_owner(tx, &l.plugin_id, &l.track.id)? {
                    Some(uid) => uid,
                    None => {
                        created = true;
                        tx.tracks_ensure(&EnsureTrack { plugin_id: l.plugin_id, track: l.track, file: l.file })?.uid
                    }
                },
                None => {
                    created = true;
                    let file_path = on_disk.as_ref().map_or_else(|| path.clone(), |d| d.0.clone());
                    let source = SourceTrack { id: file_path.clone(), ..SourceTrack::default() };
                    let file = on_disk.as_ref().map(|(p, size)| FileFacts { path: p.clone(), size_bytes: *size });
                    let uid = tx.tracks_ensure(&EnsureTrack { plugin_id: FILE_PLUGIN.into(), track: source, file })?.uid;
                    if on_disk.is_none() {
                        tx.conn().execute("UPDATE track_locations SET status = 'missing' WHERE track = ?1", [&uid])?;
                        tx.refresh_track(&uid)?;
                    }
                    uid
                }
            }
        }
    };
    if on_disk.is_none() {
        local.report.counts.tracks_file_missing += 1;
        local.report.warn(WarningCode::FileMissing, format!("File not found: {path}"), xml_id, Some(&uid));
    }
    let mode = if created {
        local.report.counts.tracks_created += 1;
        Mode::Created
    } else {
        local.report.counts.tracks_matched += 1;
        conflict_mode(local.opts.on_conflict)
    };
    if let Some(id) = xml_id {
        local.by_id.insert(id.to_owned(), uid.clone());
    }
    local.by_path.insert(key, uid.clone());
    tx.transaction(|tx| {
        apply_fields(tx, local, &uid, &t.attrs, mode, xml_id)?;
        apply_grid(tx, local, &uid, &t.tempos, mode, xml_id)?;
        apply_marks(tx, local, &uid, &t.marks, mode, xml_id)
    })
}

fn conflict_mode(c: OnConflict) -> Mode {
    match c {
        OnConflict::Merge => Mode::Merge,
        OnConflict::PreferXml => Mode::PreferXml,
        OnConflict::KeepLibrary => Mode::KeepLibrary,
    }
}

/// `0xRRGGBB` to a palette colour: exact, else the nearest by RGB distance (`Err` with the
/// nearest when it is not exact). `Ok(None)` for an empty value.
fn parse_colour(text: &str) -> std::result::Result<Option<Colour>, Option<Colour>> {
    let s = text.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).or_else(|| s.strip_prefix('#')).unwrap_or(s);
    let Ok(rgb) = u32::from_str_radix(hex, 16) else { return Err(None) };
    if hex.len() > 6 {
        return Err(None);
    }
    if let Some(c) = Colour::ALL.iter().find(|c| c.rgb() == rgb) {
        return Ok(Some(*c));
    }
    let channels = |v: u32| [(v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff].map(|c| c as i64);
    let want = channels(rgb);
    let nearest = Colour::ALL.iter().min_by_key(|c| channels(c.rgb()).iter().zip(want).map(|(a, b)| (a - b) * (a - b)).sum::<i64>()).copied();
    Err(nearest)
}

struct SourceRow {
    title: String,
    artist: String,
    album: Option<String>,
    genre: Option<String>,
    year: Option<i32>,
    label: Option<String>,
    bpm_hint: Option<f64>,
    extra: Option<String>,
    analysis_key: Option<Key>,
}

fn apply_fields(tx: &Tx, ctx: &mut Ctx, uid: &str, a: &Attrs, mode: Mode, xml_id: Option<&str>) -> Result<()> {
    let track = crate::tracks::load_track(tx, uid)?;
    let src = tx.conn().query_row("SELECT title, artist, album, genre, year, label, bpm_hint, extra, key_tonic, key_mode FROM tracks WHERE uid = ?1", [uid], |r| {
        let tonic: Option<u8> = r.get(8)?;
        let mode: Option<String> = r.get(9)?;
        Ok(SourceRow {
            title: r.get(0)?,
            artist: r.get(1)?,
            album: r.get(2)?,
            genre: r.get(3)?,
            year: r.get(4)?,
            label: r.get(5)?,
            bpm_hint: r.get(6)?,
            extra: r.get(7)?,
            analysis_key: tonic.zip(mode).map(|(tonic, m)| Key { tonic, mode: crate::util::mode_parse(&m) }),
        })
    })?;
    let overridden = |f: OverrideField| track.overrides.contains(&f);
    let mut ov = OverridesUpdate::default();
    let mut any_override = false;
    // Text fields.
    let text = |name: &str, max: usize| a.text(name).map(|s| clip_chars(s, max));
    let decide = |xml: Option<String>, source: Option<&str>, effective: Option<&str>, field: OverrideField| -> Option<Option<String>> {
        let xml = xml?;
        if mode.takes_xml() {
            if Some(xml.as_str()) == source {
                overridden(field).then_some(None)
            } else if Some(xml.as_str()) == effective {
                None
            } else {
                Some(Some(xml))
            }
        } else if mode == Mode::Merge && effective.is_none_or(str::is_empty) {
            Some(Some(xml))
        } else {
            None
        }
    };
    let m = &track.meta;
    ov.title = decide(text("Name", 512), Some(&src.title), Some(&m.title), OverrideField::Title);
    // The placeholder an export writes for an empty artist is no artist.
    ov.artist = decide(text("Artist", 512).filter(|artist| artist != crate::UNKNOWN_ARTIST), Some(&src.artist), Some(&m.artist), OverrideField::Artist);
    ov.album = decide(text("Album", 512), src.album.as_deref(), m.album.as_deref(), OverrideField::Album);
    ov.genre = decide(text("Genre", 128), src.genre.as_deref(), m.genre.as_deref(), OverrideField::Genre);
    ov.label = decide(text("Label", 256), src.label.as_deref(), m.label.as_deref(), OverrideField::Label);
    let xml_year = a.int("Year").and_then(|y| i32::try_from(y).ok()).filter(|y| (1000..=4009).contains(y));
    ov.year = match xml_year {
        None => None,
        Some(y) if mode.takes_xml() => {
            if Some(y) == src.year {
                overridden(OverrideField::Year).then_some(None)
            } else if Some(y) == m.year {
                None
            } else {
                Some(Some(y))
            }
        }
        Some(y) if mode == Mode::Merge && m.year.is_none() => Some(Some(y)),
        Some(_) => None,
    };
    if let Some(tonality) = a.get("Tonality") {
        match key::parse(tonality) {
            Err(()) => ctx.report.warn(WarningCode::KeyUnparsable, format!("Tonality {tonality:?} is not a key"), xml_id, Some(uid)),
            Ok(None) => {}
            Ok(Some(k)) => {
                ov.key = if mode.takes_xml() {
                    if Some(k) == src.analysis_key {
                        overridden(OverrideField::Key).then_some(None)
                    } else if Some(k) == m.key {
                        None
                    } else {
                        Some(Some(k))
                    }
                } else if mode == Mode::Merge && m.key.is_none() {
                    Some(Some(k))
                } else {
                    None
                };
            }
        }
    }
    any_override |= ov.title.is_some() || ov.artist.is_some() || ov.album.is_some() || ov.genre.is_some() || ov.label.is_some() || ov.year.is_some() || ov.key.is_some();

    let mut update = TrackUpdate { uid: uid.to_owned(), ..TrackUpdate::default() };
    if let Some(c) = a.text("Comments") {
        let c = clip_chars(c, 1024);
        if mode.takes_xml() || (mode == Mode::Merge && track.user.comment.is_empty()) {
            update.comment = Some(c).filter(|c| *c != track.user.comment);
        }
    }
    if let Some(v) = a.text("Rating") {
        match v.parse::<i64>() {
            Ok(v) if v >= 0 => {
                if v % 51 != 0 || v > 255 {
                    ctx.report.warn(WarningCode::RatingNonstandard, format!("Rating {v} is not a rekordbox star value"), xml_id, Some(uid));
                }
                let stars = ((v as f64 / 51.0).round() as i64).clamp(0, 5) as u8;
                if mode.takes_xml() || (mode == Mode::Merge && track.user.rating == 0) {
                    update.rating = Some(stars).filter(|s| *s != track.user.rating);
                }
            }
            _ => ctx.report.warn(WarningCode::RatingNonstandard, format!("Rating {v:?} is not a number"), xml_id, Some(uid)),
        }
    }
    if let Some(v) = a.get("Colour") {
        let colour = match parse_colour(v) {
            Ok(c) => Some(c),
            Err(Some(nearest)) => {
                ctx.report.warn(WarningCode::ColourNonstandard, format!("Colour {} is shown as the nearest palette colour, {}", v.trim(), nearest.name()), xml_id, Some(uid));
                Some(Some(nearest))
            }
            Err(None) => {
                ctx.report.warn(WarningCode::ColourNonstandard, format!("Colour {v:?} cannot be read"), xml_id, Some(uid));
                None
            }
        };
        if let Some(c) = colour {
            if (mode.takes_xml() || (mode == Mode::Merge && track.user.colour.is_none() && c.is_some())) && c != track.user.colour {
                update.colour = Some(c);
            }
        }
    }
    if any_override {
        update.overrides = Some(ov);
    }
    if update.comment.is_some() || update.rating.is_some() || update.colour.is_some() || update.overrides.is_some() {
        tx.tracks_update(&update)?;
    }

    // Source-side values the library keeps beside the user's.
    let mut touched = false;
    if let Some(bpm) = a.number("AverageBpm").filter(|b| *b > 0.0) {
        if src.bpm_hint.is_none() || mode == Mode::PreferXml {
            touched |= tx.conn().execute("UPDATE tracks SET bpm_hint = ?2 WHERE uid = ?1 AND bpm_hint IS NOT ?2", params![uid, bpm])? > 0;
        }
    }
    if let Some(plays) = a.int("PlayCount").filter(|p| *p >= 0) {
        touched |= tx.conn().execute("UPDATE tracks SET imported_play_count = ?2 WHERE uid = ?1 AND imported_play_count <> ?2", params![uid, plays])? > 0;
    }
    let mut extra: Extra = src.extra.as_deref().and_then(|e| serde_json::from_str(e).ok()).unwrap_or_default();
    let before = extra.clone();
    let fill = |slot: &mut Option<String>, name: &str, max: usize| {
        if let Some(v) = a.text(name) {
            if mode.takes_xml() || (mode == Mode::Merge && slot.is_none()) {
                *slot = Some(clip_chars(v, max));
            }
        }
    };
    fill(&mut extra.composer, "Composer", 256);
    fill(&mut extra.remixer, "Remixer", 256);
    fill(&mut extra.grouping, "Grouping", 256);
    fill(&mut extra.mix, "Mix", 256);
    for (slot, name) in [(&mut extra.track_number, "TrackNumber"), (&mut extra.disc_number, "DiscNumber")] {
        if let Some(n) = a.int(name).and_then(|n| u32::try_from(n).ok()).filter(|n| (1..=9999).contains(n)) {
            if mode.takes_xml() || (mode == Mode::Merge && slot.is_none()) {
                *slot = Some(n);
            }
        }
    }
    if extra != before {
        let json = (!extra.is_empty()).then(|| serde_json::to_string(&extra)).transpose()?;
        tx.conn().execute("UPDATE tracks SET extra = ?2 WHERE uid = ?1", params![uid, json])?;
        touched = true;
    }
    if mode == Mode::Created {
        if let Some(added) = a.text("DateAdded").and_then(|d| local_midnight_ms(d).ok()) {
            touched |= tx.conn().execute("UPDATE tracks SET added_at = ?2 WHERE uid = ?1", params![uid, added])? > 0;
        }
    }
    if touched {
        tx.touch_track(uid)?;
    }
    Ok(())
}

fn apply_grid(tx: &Tx, ctx: &mut Ctx, uid: &str, tempos: &[Attrs], mode: Mode, xml_id: Option<&str>) -> Result<()> {
    if tempos.is_empty() || ctx.opts.grids == GridsMode::KeepAnalysis {
        return Ok(());
    }
    if let Some(existing) = load_grid(tx, uid)? {
        if existing.locked {
            ctx.report.warn(WarningCode::GridLocked, "The track's grid is locked; its TEMPO was not imported", xml_id, Some(uid));
            return Ok(());
        }
        if matches!(mode, Mode::Merge | Mode::KeepLibrary) && existing.origin == GridOrigin::User {
            return Ok(());
        }
    }
    let numerator = |a: &Attrs| a.text("Metro").and_then(|m| m.split('/').next()).and_then(|n| n.trim().parse::<i64>().ok());
    let usable: Vec<&Attrs> = tempos.iter().filter(|t| t.number("Inizio").is_some() && t.number("Bpm").is_some_and(|b| (20.0..=400.0).contains(&b))).collect();
    let Some(first) = usable.first() else { return Ok(()) };
    let first_num = numerator(first).unwrap_or(4);
    let bpb: u8 = match u8::try_from(first_num).ok().filter(|n| (2..=12).contains(n)) {
        Some(n) => n,
        None => {
            let metro = first.text("Metro").unwrap_or("");
            ctx.report.warn(WarningCode::MeterUnsupported, format!("Metro {metro} stored as 4 beats per bar"), xml_id, Some(uid));
            4
        }
    };
    let other_meters = usable.iter().skip(1).filter(|t| numerator(t).is_some_and(|n| n != first_num)).count();
    ctx.report.lose(LostWhat::Non44Meter, other_meters as u64);
    let mut markers: Vec<GridMarker> = usable
        .iter()
        .map(|t| {
            let battito = t.int("Battito").unwrap_or(1).max(1);
            let beat_in_bar = ((battito - 1).rem_euclid(i64::from(bpb)) + 1) as u8;
            GridMarker { position_ms: t.number("Inizio").unwrap_or(0.0) * 1000.0 + ctx.offset_ms, bpm: t.number("Bpm").unwrap_or(120.0), beat_in_bar }
        })
        .collect();
    if markers.windows(2).any(|w| w[1].position_ms < w[0].position_ms) {
        markers.sort_by(|a, b| a.position_ms.total_cmp(&b.position_ms));
        ctx.report.warn(WarningCode::TempoUnordered, "TEMPO markers were out of order and have been sorted", xml_id, Some(uid));
    }
    markers.retain(|m| m.position_ms >= -60_000.0);
    markers.dedup_by(|later, earlier| later.position_ms <= earlier.position_ms);
    markers.truncate(4096);
    if markers.is_empty() {
        return Ok(());
    }
    tx.grid_put(&GridInput {
        track: uid.to_owned(),
        beats_per_bar: bpb,
        markers: Some(markers),
        locked: false,
        origin: GridOrigin::Rekordbox,
        beats: None,
        bpm: None,
        downbeat_index: None,
    })?;
    ctx.report.counts.grids += 1;
    Ok(())
}

/// A mark as the de-duplication rule compares it: `Type`, start and end in ms.
#[derive(Debug, Clone, Copy)]
struct MarkKey {
    kind: i64,
    start: f64,
    end: Option<f64>,
}

impl MarkKey {
    fn of_cue(c: &Cue) -> MarkKey {
        let end = c.loop_.map(|l| c.position_ms + l.length_ms);
        let kind = match c.kind {
            CueKind::Cue => 3,
            CueKind::Hot => 0,
            CueKind::Loop => 4,
            CueKind::Memory if end.is_some() => 4,
            CueKind::Memory => 0,
        };
        MarkKey { kind, start: c.position_ms, end }
    }

    /// A memory mark repeats `other`: same type, start within 1 ms and the same end. A memory
    /// cue at the load mark is the load mark's companion (CDJs load to the first memory cue, so
    /// export writes one beside every load mark).
    fn repeats(&self, other: &MarkKey) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
        if !near(self.start, other.start) {
            return false;
        }
        let same_end = match (self.end, other.end) {
            (None, None) => true,
            (Some(a), Some(b)) => near(a, b),
            _ => false,
        };
        (self.kind == other.kind && same_end) || (self.kind == 0 && other.kind == 3 && self.end.is_none())
    }
}

struct Mark {
    kind: i64,
    num: i64,
    start_ms: f64,
    end_ms: Option<f64>,
    name: String,
    colour: Option<String>,
}

fn parse_mark(a: &Attrs, offset_ms: f64) -> Option<Mark> {
    let kind = a.int("Type")?;
    let start = a.number("Start")?;
    let start_ms = start * 1000.0 + offset_ms;
    let end_ms = a.number("End").map(|e| e * 1000.0 + offset_ms).filter(|e| *e > start_ms);
    let channel = |n: &str| a.int(n).and_then(|v| u8::try_from(v).ok());
    let colour = match (channel("Red"), channel("Green"), channel("Blue")) {
        (Some(r), Some(g), Some(b)) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => None,
    };
    // A loop without a usable End is a cue at its start.
    let kind = if kind == 4 && end_ms.is_none() { 0 } else { kind };
    Some(Mark { kind, num: a.int("Num").unwrap_or(-1), start_ms, end_ms, name: clip_chars(a.get("Name").unwrap_or(""), 64), colour })
}

fn new_cue(kind: CueKind, index: Option<u8>, m: &Mark, loop_: Option<CueLoop>) -> Cue {
    Cue { uid: crate::util::new_uid(), kind, index, name: m.name.clone(), colour: m.colour.clone(), position_ms: m.start_ms, position_beats: None, loop_, active_loop: false }
}

/// Puts an indexed cue (hot cue or saved loop) from the XML into `out`, by its conflict rules.
/// Returns whether the XML's cue is what the library now holds.
fn put_indexed(out: &mut Vec<Cue>, cue: Cue, mode: Mode, report: &mut ReportBuilder, xml_id: Option<&str>, uid: &str) -> bool {
    match out.iter_mut().find(|c| c.kind == cue.kind && c.index == cue.index) {
        None => {
            out.push(cue);
            true
        }
        Some(existing) => {
            let same = (existing.position_ms - cue.position_ms).abs() <= 1.0;
            if same || mode.takes_xml() {
                if mode.takes_xml() {
                    existing.position_ms = cue.position_ms;
                    existing.loop_ = cue.loop_;
                    existing.name = cue.name;
                    existing.colour = cue.colour;
                } else {
                    if existing.name.is_empty() {
                        existing.name = cue.name;
                    }
                    if existing.colour.is_none() {
                        existing.colour = cue.colour;
                    }
                }
                true
            } else {
                let what = if cue.kind == CueKind::Hot { "Hot cue" } else { "Saved loop" };
                report.warn(WarningCode::HotCueIndexConflict, format!("{what} {} kept the library's cue", cue.index.unwrap_or(0)), xml_id, Some(uid));
                false
            }
        }
    }
}

fn apply_marks(tx: &Tx, ctx: &mut Ctx, uid: &str, marks: &[Attrs], mode: Mode, xml_id: Option<&str>) -> Result<()> {
    if marks.is_empty() {
        return Ok(());
    }
    let current = load_cues(tx, uid)?;
    let duration: Option<f64> = tx.conn().query_row("SELECT duration_ms FROM tracks WHERE uid = ?1", [uid], |r| r.get::<_, Option<i64>>(0))?.map(|d| d as f64);
    let beats = override_beats(tx, uid)?;
    let library_marks: Vec<MarkKey> = current.iter().map(MarkKey::of_cue).collect();
    let mut out = current.clone();
    let mut taken: Vec<MarkKey> = Vec::new();
    let parsed: Vec<Mark> = marks.iter().filter_map(|a| parse_mark(a, ctx.offset_ms)).collect();
    let in_range = |m: &Mark| m.start_ms >= 0.0 && duration.is_none_or(|d| m.start_ms <= d && m.end_ms.is_none_or(|e| e <= d));
    let loop_beats = |m: &Mark| -> Option<f64> {
        let (b, end) = (beats.as_ref()?, m.end_ms?);
        Some(b.beat_at_ms(end) - b.beat_at_ms(m.start_ms))
    };
    let is_hot = |m: &Mark| matches!(m.kind, 0 | 4) && (0..=7).contains(&m.num);
    let mut load_taken = false;
    let out_of_range = |m: &Mark, report: &mut ReportBuilder| {
        report.warn(WarningCode::CueOutOfRange, format!("A mark at {:.3} s lies outside the track and was dropped", m.start_ms / 1000.0), xml_id, Some(uid));
    };
    // Load mark and hot cues first.
    for m in parsed.iter().filter(|m| m.kind == 3 || is_hot(m)) {
        if m.kind == 3 {
            if load_taken {
                ctx.report.lose(LostWhat::LoadMarks, 1);
                continue;
            }
            load_taken = true;
            if !in_range(m) {
                out_of_range(m, &mut ctx.report);
                continue;
            }
            taken.push(MarkKey { kind: 3, start: m.start_ms, end: None });
            match out.iter_mut().find(|c| c.kind == CueKind::Cue) {
                None => out.push(new_cue(CueKind::Cue, None, m, None)),
                Some(c) if (c.position_ms - m.start_ms).abs() <= 1.0 || mode.takes_xml() => {
                    c.position_ms = m.start_ms;
                    if mode.takes_xml() {
                        c.name = m.name.clone();
                    }
                }
                Some(_) => ctx.report.warn(WarningCode::CuePointConflict, "Load mark kept the library's cue point", xml_id, Some(uid)),
            }
            continue;
        }
        if !in_range(m) {
            out_of_range(m, &mut ctx.report);
            continue;
        }
        let index = (m.num + 1) as u8;
        taken.push(MarkKey { kind: m.kind, start: m.start_ms, end: m.end_ms });
        if m.kind == 0 {
            if put_indexed(&mut out, new_cue(CueKind::Hot, Some(index), m, None), mode, &mut ctx.report, xml_id, uid) {
                ctx.report.counts.hot_cues += 1;
            }
            continue;
        }
        let length_ms = m.end_ms.unwrap_or(m.start_ms) - m.start_ms;
        let lb = loop_beats(m);
        match lb.filter(|b| (0.0625..=64.0).contains(b)) {
            Some(b) => {
                let cue = new_cue(CueKind::Loop, Some(index), m, Some(CueLoop { length_ms, length_beats: Some(b) }));
                if put_indexed(&mut out, cue, mode, &mut ctx.report, xml_id, uid) {
                    ctx.report.counts.loops += 1;
                }
            }
            // Without a grid (or longer than 64 beats) a saved loop cannot be stored: it is kept
            // as a memory loop at the same place.
            None => {
                let length_beats = lb.filter(|b| (0.0625..=512.0).contains(b));
                if !out.iter().any(|c| MarkKey::of_cue(c).repeats(&MarkKey { kind: 4, start: m.start_ms, end: m.end_ms })) {
                    out.push(new_cue(CueKind::Memory, None, m, Some(CueLoop { length_ms, length_beats })));
                }
                ctx.report.counts.loops += 1;
            }
        }
    }
    // Then memory cues and loops, in file order.
    for m in parsed.iter().filter(|m| matches!(m.kind, 0 | 4) && !is_hot(m)) {
        let key = MarkKey { kind: m.kind, start: m.start_ms, end: m.end_ms };
        if taken.iter().chain(&library_marks).any(|t| key.repeats(t)) {
            ctx.report.counts.memory_cues_deduplicated += 1;
            continue;
        }
        if !in_range(m) {
            out_of_range(m, &mut ctx.report);
            continue;
        }
        if out.len() >= 256 {
            break;
        }
        taken.push(key);
        let loop_ = m.end_ms.map(|e| CueLoop { length_ms: e - m.start_ms, length_beats: loop_beats(m).filter(|b| (0.0625..=512.0).contains(b)) });
        if loop_.is_some() {
            ctx.report.counts.loops += 1;
        } else {
            ctx.report.counts.memory_cues += 1;
        }
        out.push(new_cue(CueKind::Memory, None, m, loop_));
    }
    ctx.report.lose(LostWhat::FadeMarks, parsed.iter().filter(|m| matches!(m.kind, 1 | 2)).count() as u64);
    out.truncate(256);
    if out != current {
        tx.cues_put(&Cues { track: uid.to_owned(), cues: out })?;
    }
    Ok(())
}

/// A playlist being read: its entries as they resolve.
struct OpenPlaylist {
    name: String,
    parent: Option<String>,
    key_type: i64,
    entries: Vec<String>,
    seen: HashSet<String>,
    unknown: u64,
}

enum Open {
    /// `ROOT`, or a node skipped because its parent was.
    Root,
    Folder(String),
    Playlist(OpenPlaylist),
    Other,
}

struct Tree {
    /// The folder the `ROOT`'s children go under, created on the first one.
    top: Option<String>,
    /// Names this import used under each folder (lower case): a second XML sibling with the
    /// same name is renamed instead of merged.
    used: HashMap<Option<String>, HashSet<String>>,
}

/// Picks the node for `name` under `parent`: an existing one of the same kind when merging into
/// `into_folder` (folders merge, crates are replaced), else a new one, renamed ` (2)`, ` (3)` on
/// a clash. Returns its uid.
fn place_node(tx: &Tx, ctx: &mut Ctx, tree: &mut Tree, parent: Option<&str>, name: &str, kind: NodeKind, merge: bool) -> Result<String> {
    let name = {
        let n = clip_chars(name.trim(), 120);
        if n.is_empty() {
            "Untitled".to_owned()
        } else {
            n
        }
    };
    let siblings: Vec<(String, String, String)> = tx
        .conn()
        .prepare_cached("SELECT uid, name, kind FROM crate_nodes WHERE parent IS ?1")?
        .query_map([parent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let used = tree.used.entry(parent.map(str::to_owned)).or_default();
    let lower = name.to_lowercase();
    if merge && !used.contains(&lower) {
        if let Some((uid, _, _)) = siblings.iter().find(|(_, n, k)| n.to_lowercase() == lower && k == kind.as_str()) {
            used.insert(lower);
            return Ok(uid.clone());
        }
    }
    let free = |candidate: &str| {
        let l = candidate.to_lowercase();
        !used.contains(&l) && !siblings.iter().any(|(_, n, _)| n.to_lowercase() == l)
    };
    let mut chosen = name.clone();
    let mut n = 2;
    while !free(&chosen) {
        chosen = format!("{name} ({n})");
        n += 1;
    }
    if chosen != name {
        ctx.report.warn(WarningCode::DuplicateNameRenamed, format!("\"{name}\" was renamed \"{chosen}\""), None, None);
    }
    used.insert(chosen.to_lowercase());
    let node = tx.crates_create(&crate::crates::CrateCreate { parent: parent.map(str::to_owned), kind, name: chosen, position: None, smart: None })?;
    Ok(node.uid)
}

fn top_folder(lib: &Library, ctx: &mut Ctx, tree: &mut Tree) -> Result<String> {
    if let Some(top) = &tree.top {
        return Ok(top.clone());
    }
    let top = match ctx.opts.into_folder.clone() {
        Some(f) => f,
        None => {
            let name = format!("rekordbox {}", chrono::Local::now().format("%Y-%m-%d %H:%M"));
            lib.transaction(|tx| place_node(tx, ctx, tree, None, &name, NodeKind::Folder, false))?
        }
    };
    ctx.report.into_folder = Some(top.clone());
    tree.top = Some(top.clone());
    Ok(top)
}

/// Pass 3.
fn import_playlists(lib: &Library, ctl: &JobCtl, ctx: &mut Ctx, path: &Path) -> Result<()> {
    let mut r = XmlReader::open(path)?;
    let merge = ctx.opts.into_folder.is_some();
    let mut tree = Tree { top: None, used: HashMap::new() };
    let mut open: Vec<Open> = Vec::new();
    loop {
        let ev = r.next()?;
        match ev {
            Ev::Start { name, attrs, empty } if name == "NODE" && (parent(&r, empty) == Some("PLAYLISTS") || (parent(&r, empty) == Some("NODE") && !open.is_empty())) => {
                if ctl.cancelled() {
                    return Err(LibraryError::new(ErrorCode::Cancelled, "cancelled"));
                }
                let node = if parent(&r, empty) == Some("PLAYLISTS") {
                    Open::Root
                } else {
                    let parent_uid = match open.last() {
                        Some(Open::Root) => Some(top_folder(lib, ctx, &mut tree)?),
                        Some(Open::Folder(uid)) => Some(uid.clone()),
                        _ => None,
                    };
                    match (parent_uid, attrs.int("Type")) {
                        (Some(p), Some(0)) => {
                            let label = attrs.get("Name").unwrap_or("").to_owned();
                            let uid = lib.transaction(|tx| place_node(tx, ctx, &mut tree, Some(&p), &label, NodeKind::Folder, merge))?;
                            ctx.report.counts.folders += 1;
                            Open::Folder(uid)
                        }
                        (Some(p), Some(1)) => Open::Playlist(OpenPlaylist {
                            name: attrs.get("Name").unwrap_or("").to_owned(),
                            parent: Some(p),
                            key_type: attrs.int("KeyType").unwrap_or(0),
                            entries: Vec::new(),
                            seen: HashSet::new(),
                            unknown: 0,
                        }),
                        _ => Open::Other,
                    }
                };
                if empty {
                    close_node(lib, ctx, &mut tree, node, merge)?;
                } else {
                    open.push(node);
                }
            }
            Ev::Start { name, attrs, empty } if name == "TRACK" && parent(&r, empty) == Some("NODE") => {
                if let Some(Open::Playlist(p)) = open.last_mut() {
                    let key = attrs.get("Key").unwrap_or("").trim();
                    let uid = if p.key_type == 1 {
                        location::decode(key, ctx.platform)
                            .map(|d| location::path_key(&location::map_path(&d, &ctx.path_map, ctx.platform), ctx.platform))
                            .and_then(|k| ctx.by_path.get(&k))
                    } else {
                        ctx.by_id.get(key)
                    };
                    match uid {
                        Some(uid) => {
                            if p.seen.insert(uid.clone()) {
                                p.entries.push(uid.clone());
                            }
                        }
                        None => p.unknown += 1,
                    }
                }
                if !empty {
                    r.skip()?;
                }
            }
            Ev::End if !open.is_empty() && open_depth_closed(&r, &open) => {
                if let Some(node) = open.pop() {
                    close_node(lib, ctx, &mut tree, node, merge)?;
                }
            }
            Ev::Eof => break,
            _ => {}
        }
    }
    jobs::progress(lib, ctl, |_| {});
    Ok(())
}

/// After an `End`: true when it closed the innermost open `NODE`. Open nodes always sit directly
/// below `DJ_PLAYLISTS/PLAYLISTS`, one per stack level from depth 2.
fn open_depth_closed(r: &XmlReader, open: &[Open]) -> bool {
    r.stack.len() < 2 + open.len()
}

fn close_node(lib: &Library, ctx: &mut Ctx, tree: &mut Tree, node: Open, merge: bool) -> Result<()> {
    let Open::Playlist(p) = node else { return Ok(()) };
    if p.unknown > 0 {
        ctx.report.warn(WarningCode::PlaylistEntryUnknown, format!("Playlist \"{}\": {} entries name no imported track", p.name, p.unknown), None, None);
        ctx.report.lose(LostWhat::UnresolvedPlaylistEntries, p.unknown);
    }
    let entries = p.entries;
    lib.transaction(|tx| {
        let uid = place_node(tx, ctx, tree, p.parent.as_deref(), &p.name, NodeKind::Crate, merge)?;
        crate::crates::set_entries(tx, &uid, &entries)?;
        tx.area(Area::Crates);
        Ok(())
    })?;
    ctx.report.counts.playlists += 1;
    ctx.report.counts.playlist_entries += entries.len() as u64;
    Ok(())
}
