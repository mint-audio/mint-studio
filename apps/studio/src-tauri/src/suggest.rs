//! What plays well next, transition previews on the cue output, and sets played on the live engine (`docs/automix.md`,
//! Suggestions and Transition preview; `docs/control.md` `library.suggest`, `set.preview`, `set.play`, `set.stop`).
//! Facts come from the library and the analysis cache; deck state from the shell's live mirror; the compiled commands go
//! out through the automix sender.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mint_studio_automix::{
    compile, plan, suggest, validate, Arrangement, Bold, Clock, Command, CompileOptions, Current, DeckSlot, Direction, Error as AutomixFailure, Facts, Options, Playback,
    Preview, Request, Route, SchemaVersion, ScheduledCommand, Severity, Stay, SuggestOptions, SuggestRequest, Suggestions, TempoPoint, Track, TransitionKind, Vibe,
};
use mint_studio_library::{Library, LookupTrack, Track as LibraryTrack};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::State;

use crate::analysis_service::AnalysisService;
use crate::automix::{Automix, Run};
use crate::facts;
use crate::library_service::LibraryService;
use crate::live::Live;
use crate::AppState;

/// Most candidates one suggestion reads (`automix-suggest-request`).
const MAX_CANDIDATES: usize = 20_000;
const STEMS: [&str; 4] = ["voice", "drums", "bass", "rest"];
/// The engine `tag` of what `set.play` and `set.preview` schedule, which `set.stop` withdraws (`docs/control.md`).
const SET_TAG: &str = "control.set";
/// `lead_bars` and `tail_bars` of a preview (`docs/automix.md`, Preview).
const PREVIEW_BARS: std::ops::RangeInclusive<u8> = 1..=16;

/// A rejection: automix's error kind or diagnostic code (`preview`, `decks_exceeded`, …), or the library's code.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SuggestFailure {
    pub code: String,
    pub message: String,
}

impl SuggestFailure {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        SuggestFailure { code: code.to_owned(), message: message.into() }
    }
}

impl From<AutomixFailure> for SuggestFailure {
    fn from(error: AutomixFailure) -> Self {
        let code = match &error {
            AutomixFailure::Request(_) => "request".to_owned(),
            AutomixFailure::Base(_) => "base".to_owned(),
            AutomixFailure::NoUsableTrack => "no_usable_track".to_owned(),
            AutomixFailure::LockedStemsNotReady(_) => "locked_stems_not_ready".to_owned(),
            AutomixFailure::Preview(_) => "preview".to_owned(),
            AutomixFailure::Options(_) => "options".to_owned(),
            AutomixFailure::Unplayable(diagnostics) => diagnostics.iter().find(|d| d.severity == Severity::Error).map_or("unplayable".to_owned(), |d| code_name(&d.code)),
        };
        SuggestFailure { code, message: error.to_string() }
    }
}

impl From<mint_studio_library::LibraryError> for SuggestFailure {
    fn from(error: mint_studio_library::LibraryError) -> Self {
        SuggestFailure { code: serde_json::to_value(error.code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "io_failed".into()), message: error.message }
    }
}

fn code_name(code: &impl Serialize) -> String {
    serde_json::to_value(code).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// `library.suggest` params.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestInput {
    pub track: Option<String>,
    pub deck: Option<u8>,
    #[serde(rename = "crate")]
    pub crate_uid: Option<String>,
    pub limit: Option<u16>,
    pub direction: Option<Direction>,
    pub bold: Option<Bold>,
    pub max_shift_semitones: Option<u8>,
    pub require_stems: Option<bool>,
}

/// `set.preview` params.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewInput {
    pub from: String,
    pub to: String,
    pub kind: Option<String>,
    pub lead_bars: Option<u8>,
    pub tail_bars: Option<u8>,
}

/// The run the automix sender plays now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Playing {
    Preview,
    Set,
}

pub struct Suggester {
    library: Arc<LibraryService>,
    analysis: Arc<AnalysisService>,
    cache_dir: PathBuf,
    live: Live,
    automix: Automix,
    sample_rate: Arc<Mutex<u32>>,
    playing: Mutex<Option<Playing>>,
}

/// The automix track of a library track, or why it cannot be used.
fn automix_track(library: &Library, analysis: &AnalysisService, cache_dir: &std::path::Path, track: &LibraryTrack) -> Result<Track, SuggestFailure> {
    let hash = track.content_hash.as_deref().ok_or_else(|| SuggestFailure::new("not_analysed", format!("{} has not been analysed", track.meta.title)))?;
    let result = analysis.result(hash, true, Some(library)).map_err(|e| SuggestFailure::new(e.code, e.message))?;
    let result = result.ok_or_else(|| SuggestFailure::new("not_analysed", format!("{} has not been analysed", track.meta.title)))?;
    facts::track_of(track, &result, cache_dir).ok_or_else(|| SuggestFailure::new("request", format!("{} has no beat grid or no available location", track.meta.title)))
}

impl Suggester {
    pub fn new(library: Arc<LibraryService>, analysis: Arc<AnalysisService>, cache_dir: PathBuf, live: Live, automix: Automix, sample_rate: Arc<Mutex<u32>>) -> Self {
        Suggester { library, analysis, cache_dir, live, automix, sample_rate, playing: Mutex::new(None) }
    }

    fn library(&self) -> Result<&Library, SuggestFailure> {
        Ok(self.library.library()?)
    }

    fn track(&self, uid: &str) -> Result<LibraryTrack, SuggestFailure> {
        let library = self.library()?;
        let found = crate::tracks::by_uid(library, std::slice::from_ref(&uid.to_owned())).map_err(|e| SuggestFailure::new("io_failed", e))?;
        found.into_iter().next().ok_or_else(|| SuggestFailure::new("not_found", format!("no track {uid}")))
    }

    pub fn automix_track(&self, uid: &str) -> Result<Track, SuggestFailure> {
        automix_track(self.library()?, &self.analysis, &self.cache_dir, &self.track(uid)?)
    }

    /// Automix tracks of library tracks; those automix cannot place are left out.
    pub fn automix_tracks(&self, tracks: &[LibraryTrack]) -> Result<Vec<(LibraryTrack, Track)>, SuggestFailure> {
        Ok(facts::tracks_of(tracks, &self.analysis, self.library()?, &self.cache_dir))
    }

    /// The automix tracks an arrangement's songs name, looked up by track hash.
    pub fn arrangement_tracks(&self, arrangement: &Arrangement) -> Result<Vec<Track>, SuggestFailure> {
        let library = self.library()?;
        let mut out: Vec<Track> = Vec::new();
        for song in &arrangement.songs {
            if out.iter().any(|t| t.track_hash == song.track_hash) {
                continue;
            }
            let held = library.tracks_lookup(&LookupTrack::Hash { content_hash: song.track_hash.clone() })?;
            let mut track = automix_track(library, &self.analysis, &self.cache_dir, &held)?;
            track.track = song.track.clone();
            out.push(track);
        }
        Ok(out)
    }

    /// The decoded file of each full-mix song (no `model_id`) by track hash, for `CompileOptions.mix_files` (docs/automix.md,
    /// Full-mix songs).
    pub fn mix_files(&self, arrangement: &Arrangement) -> Result<BTreeMap<String, String>, SuggestFailure> {
        let library = self.library()?;
        let mut out = BTreeMap::new();
        for song in arrangement.songs.iter().filter(|s| s.model_id.is_none()) {
            if out.contains_key(&song.track_hash) {
                continue;
            }
            let held = library.tracks_lookup(&LookupTrack::Hash { content_hash: song.track_hash.clone() })?;
            let file = self.library.audio_file(&held).map_err(|message| SuggestFailure::new("source_unavailable", message))?;
            out.insert(song.track_hash.clone(), file.to_string_lossy().into_owned());
        }
        Ok(out)
    }

    /// The library track loaded on a deck now.
    fn deck_track(&self, deck: u8) -> Result<LibraryTrack, SuggestFailure> {
        let hash = self.live.state().deck(deck).track_hash().map(str::to_owned).ok_or_else(|| SuggestFailure::new("deck_empty", format!("deck {deck} has no track")))?;
        Ok(self.library()?.tracks_lookup(&LookupTrack::Hash { content_hash: hash })?)
    }

    /// `library.suggest`: ranks the crate's (or the library's) tracks to follow the outgoing one: `track`, else `deck`'s,
    /// else the master clock deck's.
    pub fn suggest(&self, input: &SuggestInput) -> Result<Suggestions, SuggestFailure> {
        let live = self.live.state();
        let deck = input.deck.or_else(|| input.track.is_none().then(|| live.master_deck()).flatten());
        let outgoing = match (&input.track, deck) {
            (Some(uid), _) => self.track(uid)?,
            (None, Some(deck)) => self.deck_track(deck)?,
            (None, None) => return Err(SuggestFailure::new("request", "name a track or a deck: no deck is the master")),
        };
        let from = automix_track(self.library()?, &self.analysis, &self.cache_dir, &outgoing)?;
        let on_deck = deck.filter(|d| live.deck(*d).track_hash() == outgoing.content_hash.as_deref()).map(|d| live.deck(d).state);
        let current = Current {
            facts: Facts::of(&from),
            shift_semitones: on_deck.as_ref().and_then(|s| s["pitch_semitones"].as_f64()).map_or(0, |p| p.round().clamp(-12.0, 12.0) as i8),
            beat: on_deck.as_ref().and_then(|s| s["beat"].as_f64()),
        };
        let listed = crate::tracks::all(self.library()?, input.crate_uid.as_deref()).map_err(|e| SuggestFailure::new("io_failed", e))?;
        let candidates: Vec<Facts> = self.automix_tracks(&listed[..listed.len().min(MAX_CANDIDATES)])?.iter().map(|(_, t)| Facts::of(t)).collect();
        if candidates.is_empty() {
            return Err(SuggestFailure::new("request", "no analysed track with a beat grid to suggest"));
        }
        let request = SuggestRequest {
            schema_version: SchemaVersion,
            current: vec![current],
            candidates,
            options: SuggestOptions {
                limit: input.limit.unwrap_or(20).clamp(1, 200),
                direction: input.direction.unwrap_or(Direction::Any),
                bold: input.bold.unwrap_or(Bold::Club),
                max_shift_semitones: input.max_shift_semitones.unwrap_or(2).min(2),
                require_stems: input.require_stems.unwrap_or(false),
                master_bpm: live.clock.as_ref().and_then(|c| c["bpm"].as_f64()),
            },
        };
        Ok(suggest(&request)?)
    }

    fn sample_rate(&self) -> u32 {
        self.live.state().sample_rate.unwrap_or_else(|| *self.sample_rate.lock().unwrap_or_else(|p| p.into_inner()))
    }

    fn options(&self, mode: Playback) -> CompileOptions {
        let mut options = CompileOptions::new(self.sample_rate(), mode);
        if let Some(lead) = self.live.state().load_lead_ms {
            options.load_lead_ms = lead;
        }
        options
    }

    /// The decks a preview may take (rule 7): empty, or loaded, paused and not the master clock's.
    fn preview_decks(&self) -> Vec<DeckSlot> {
        let live = self.live.state();
        let master = live.master_deck();
        (1..=4u8)
            .filter(|d| {
                let deck = live.deck(*d);
                !deck.is_loaded() || (!deck.is_playing() && master != Some(*d) && deck.state["master"] != true)
            })
            .map(|deck| {
                let mut stem_gain = [1.0; 4];
                for (gain, stem) in stem_gain.iter_mut().zip(STEMS) {
                    *gain = live.control_f64(&format!("deck.{deck}.stem.{stem}.gain"), 1.0).clamp(0.0, 1.5);
                }
                DeckSlot { deck, fader: live.control_f64(&format!("deck.{deck}.fader"), 1.0).clamp(0.0, 1.0), pfl: live.control_bool(&format!("deck.{deck}.pfl")), stem_gain }
            })
            .collect()
    }

    /// `set.preview`: plans the change from `from` into `to` and plays it on the cue output only, holding the master clock
    /// where it is; answers the preview arrangement. Bar counts outside 1–16 are refused before anything stops.
    pub fn preview(&self, input: &PreviewInput) -> Result<Arrangement, SuggestFailure> {
        let bars = [("lead_bars", input.lead_bars), ("tail_bars", input.tail_bars)];
        if let Some((name, Some(n))) = bars.into_iter().find(|(_, n)| n.is_some_and(|n| !PREVIEW_BARS.contains(&n))) {
            return Err(SuggestFailure::new("request", format!("{name} is {n}; a preview takes 1–16 bars")));
        }
        if *self.playing.lock().unwrap_or_else(|p| p.into_inner()) == Some(Playing::Set) && self.automix.is_active() {
            return Err(SuggestFailure::new("busy", "a set is playing; stop it before previewing a transition"));
        }
        self.stop_preview();
        let (from, to) = (self.automix_track(&input.from)?, self.automix_track(&input.to)?);
        let kind = input.kind.as_deref().map(|k| serde_json::from_value::<TransitionKind>(json!(k)).map_err(|_| SuggestFailure::new("request", format!("{k} is not a transition kind")))).transpose()?;
        let decks = self.preview_decks();
        if decks.len() < 2 {
            return Err(SuggestFailure::new("decks_exceeded", "a preview needs two decks that are empty or paused and not the master"));
        }
        let live = self.live.state();
        let request = Request {
            schema_version: SchemaVersion,
            seed: 1,
            options: Options { vibe: Vibe::Smooth, bold: Bold::Club, stay: Stay::Medium, size: None, lead: false, max_decks: decks.len().min(4) as u8, load_lead_ms: live.load_lead_ms },
            tracks: vec![from.clone(), to.clone()],
            base: None,
            preview: Some(Preview {
                from: from.track.clone(),
                to: to.track.clone(),
                kind,
                from_beat: None,
                to_beat: None,
                shift_semitones: None,
                master_bpm: live.clock.as_ref().and_then(|c| c["bpm"].as_f64()),
                lead_bars: input.lead_bars.unwrap_or(4),
                tail_bars: input.tail_bars.unwrap_or(1),
            }),
        };
        let arrangement = plan(&request)?;
        let mut options = self.options(Playback::Live);
        options.mix_files = self.mix_files(&arrangement)?;
        options.decks = Some(decks);
        options.route = Route::CueOnly;
        let tracks = [from, to];
        if let Some(error) = validate(&arrangement, &tracks, &options).into_iter().find(|d| d.severity == Severity::Error) {
            return Err(SuggestFailure { code: code_name(&error.code), message: error.message });
        }
        let commands = compile(&arrangement, &tracks, &options)?;
        // The clock is held for the preview and given back when it ends or is stopped (rule 7).
        let clock = live.clock.clone().unwrap_or(Value::Null);
        let hold = match live.master_deck() {
            Some(deck) => json!({"cmd": "clock.source", "source": "deck", "deck": deck}),
            None => json!({"cmd": "clock.source", "source": "internal"}),
        };
        let give_back = match (clock["source"].as_str(), clock["pinned"].as_bool(), clock["master_deck"].as_u64()) {
            (Some("deck"), Some(true), Some(deck)) => json!({"cmd": "clock.source", "source": "deck", "deck": deck}),
            (Some("deck"), _, _) => json!({"cmd": "clock.source", "source": "deck"}),
            _ => json!({"cmd": "clock.source", "source": "internal"}),
        };
        self.live.request(hold).map_err(|e| SuggestFailure { code: e.code, message: e.message })?;
        let mut on_stop: Vec<Value> = allocated(&commands).into_iter().flat_map(|deck| [json!({"cmd": "deck.pause", "deck": deck}), json!({"cmd": "deck.eject", "deck": deck})]).collect();
        on_stop.extend(restores(&commands));
        on_stop.push(give_back.clone());
        self.automix.play(Run { commands, on_finish: vec![give_back], on_stop, tag: Some(SET_TAG.into()) });
        *self.playing.lock().unwrap_or_else(|p| p.into_inner()) = Some(Playing::Preview);
        Ok(arrangement)
    }

    /// Stops a running preview early: withdraws its scheduled commands, then restores the decks' faders, cue routing and
    /// stem gains and gives the clock back. Nothing happens when no preview plays.
    pub fn stop_preview(&self) {
        let mut playing = self.playing.lock().unwrap_or_else(|p| p.into_inner());
        if *playing == Some(Playing::Preview) {
            if self.automix.is_active() {
                self.automix.stop();
            }
            *playing = None;
        }
    }

    /// `set.play`: compiles a saved set for the live engine (from song `from_song`) and plays it to master.
    pub fn play_set(&self, uid: &str, from_song: usize) -> Result<Value, SuggestFailure> {
        let set = self.library()?.sets_get(&mint_studio_library::UidArg { uid: uid.to_owned() })?;
        let arrangement: Arrangement = serde_json::from_value(set.arrangement).map_err(|e| SuggestFailure::new("request", format!("the set's arrangement does not read: {e}")))?;
        if arrangement.preview {
            return Err(SuggestFailure::new("base", "a preview arrangement is not a set"));
        }
        let arrangement = from_song_on(arrangement, from_song)?;
        let tracks = self.arrangement_tracks(&arrangement)?;
        let options = CompileOptions { mix_files: self.mix_files(&arrangement)?, ..self.options(Playback::Live) };
        if let Some(error) = validate(&arrangement, &tracks, &options).into_iter().find(|d| d.severity == Severity::Error) {
            return Err(SuggestFailure { code: code_name(&error.code), message: error.message });
        }
        let commands = compile(&arrangement, &tracks, &options)?;
        self.stop_preview();
        if self.automix.is_active() {
            self.automix.stop();
        }
        let total = self.automix.play(Run { commands, tag: Some(SET_TAG.into()), ..Run::default() });
        *self.playing.lock().unwrap_or_else(|p| p.into_inner()) = Some(Playing::Set);
        Ok(json!({"commands": total, "songs": arrangement.songs.len()}))
    }

    /// `set.put`'s check: the arrangement's songs are in the library and it would play (`automix::validate`).
    pub fn check(&self, arrangement: &Arrangement) -> Result<(), SuggestFailure> {
        let tracks = self.arrangement_tracks(arrangement)?;
        match validate(arrangement, &tracks, &self.options(Playback::Live)).into_iter().find(|d| d.severity == Severity::Error) {
            Some(error) => Err(SuggestFailure { code: code_name(&error.code), message: error.message }),
            None => Ok(()),
        }
    }

    /// `set.stop`: withdraws what a set or preview scheduled (a preview also restores its decks and the clock).
    pub fn stop_all(&self) {
        self.automix.stop();
        *self.playing.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// `set.plan` and `crate.build`'s chain read the library through this.
    pub fn plan_tracks(&self, tracks: Vec<Track>, options: Options, seed: u64) -> Result<Arrangement, SuggestFailure> {
        Ok(plan(&Request { schema_version: SchemaVersion, seed, options, tracks, base: None, preview: None })?)
    }

    /// A greedy chain from `seed`: repeatedly the top suggestion not yet in the chain (`crate.build` `chain`).
    pub fn chain(&self, seed: &str, length: usize, from_crate: Option<&str>, direction: Option<Direction>, bold: Option<Bold>, require_stems: bool) -> Result<Vec<String>, SuggestFailure> {
        let listed = crate::tracks::all(self.library()?, from_crate).map_err(|e| SuggestFailure::new("io_failed", e))?;
        let pool = self.automix_tracks(&listed[..listed.len().min(MAX_CANDIDATES)])?;
        let first = self.track(seed)?;
        let mut chain: Vec<(String, Track)> = vec![(first.uid.clone(), automix_track(self.library()?, &self.analysis, &self.cache_dir, &first)?)];
        while chain.len() < length {
            let current: Vec<Current> = chain.iter().rev().take(4).rev().map(|(_, t)| Current { facts: Facts::of(t), shift_semitones: 0, beat: None }).collect();
            let candidates: Vec<Facts> = pool.iter().filter(|(l, _)| chain.iter().all(|(uid, _)| *uid != l.uid)).map(|(_, t)| Facts::of(t)).collect();
            if candidates.is_empty() {
                break;
            }
            let options = SuggestOptions { limit: 1, direction: direction.unwrap_or(Direction::Any), bold: bold.unwrap_or(Bold::Club), max_shift_semitones: 2, require_stems, master_bpm: None };
            let ranked = suggest(&SuggestRequest { schema_version: SchemaVersion, current, candidates, options })?;
            let Some(best) = ranked.suggestions.first() else { break };
            let Some((library_track, track)) = pool.iter().find(|(_, t)| t.track_hash == best.track_hash) else { break };
            chain.push((library_track.uid.clone(), track.clone()));
        }
        Ok(chain.into_iter().map(|(uid, _)| uid).collect())
    }
}

/// Decks a compiled run loads.
fn allocated(commands: &[ScheduledCommand]) -> Vec<u8> {
    let mut decks: Vec<u8> = commands.iter().filter_map(|c| if let Command::Load { deck, .. } = c.command { Some(deck) } else { None }).collect();
    decks.sort_unstable();
    decks.dedup();
    decks
}

/// The cue-only run's own restore commands (each deck's fader, pfl and stem gains after its last eject), to send at once
/// when the run is stopped early.
fn restores(commands: &[ScheduledCommand]) -> Vec<Value> {
    let mut out = Vec::new();
    for deck in allocated(commands) {
        let last_eject = commands.iter().rposition(|c| matches!(c.command, Command::Eject { deck: d } if d == deck)).unwrap_or(0);
        for c in &commands[last_eject..] {
            let restore = match c.command {
                Command::Fader { deck: d, .. } | Command::CueRoute { deck: d, .. } | Command::StemGain { deck: d, .. } => d == deck,
                _ => false,
            };
            if restore {
                out.push(serde_json::to_value(&c.command).expect("a command serializes"));
            }
        }
    }
    out
}

/// The arrangement from song `index` on: earlier songs and what belongs to them are dropped and every beat moves so that
/// song starts the mix at beat 0, at the tempo that played there.
pub fn from_song_on(mut a: Arrangement, index: usize) -> Result<Arrangement, SuggestFailure> {
    if index == 0 {
        return Ok(a);
    }
    if index >= a.songs.len() {
        return Err(SuggestFailure::new("request", format!("the set has {} songs; there is no song {index}", a.songs.len())));
    }
    let mut order: Vec<usize> = (0..a.songs.len()).collect();
    order.sort_by(|x, y| a.songs[*x].at_beat.total_cmp(&a.songs[*y].at_beat));
    let start = a.songs[order[index]].at_beat;
    let kept: Vec<String> = order[index..].iter().map(|i| a.songs[*i].id.clone()).collect();
    let bpm = Clock::new(&a.tempo, 48_000).bpm_at(start);
    a.songs.retain(|s| kept.contains(&s.id));
    a.songs.iter_mut().for_each(|s| s.at_beat -= start);
    a.lanes.retain(|l| kept.contains(&l.song));
    let lanes: Vec<String> = a.lanes.iter().map(|l| l.id.clone()).collect();
    a.parts.retain(|p| lanes.contains(&p.lane) && p.at_beat + p.beats > start);
    for part in &mut a.parts {
        let cut = (start - part.at_beat).max(0.0);
        part.at_beat = (part.at_beat - start).max(0.0);
        part.beats -= cut;
        part.rise = (part.rise - cut).max(0.0);
    }
    a.transitions.retain(|t| kept.contains(&t.from_song) && kept.contains(&t.to_song));
    a.transitions.iter_mut().for_each(|t| t.at_beat -= start);
    a.scenes.retain(|s| kept.contains(&s.song) && s.at_beat >= start);
    a.scenes.iter_mut().for_each(|s| s.at_beat -= start);
    let mut tempo = vec![TempoPoint { beat: 0.0, bpm, ramp_beats: None }];
    tempo.extend(a.tempo.iter().filter(|p| p.beat > start).map(|p| TempoPoint { beat: p.beat - start, ..p.clone() }));
    a.tempo = tempo;
    a.total_beats -= start;
    a.diagnostics.clear();
    Ok(a)
}

/// Keys of the automix-arrangement options the shell defaults to.
pub fn default_options(max_decks: u8) -> Options {
    Options { vibe: Vibe::Smooth, bold: Bold::Club, stay: Stay::Medium, size: None, lead: false, max_decks, load_lead_ms: None }
}

async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T, SuggestFailure> + Send + 'static) -> Result<T, SuggestFailure> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| SuggestFailure::new("internal", format!("the suggestion stopped: {e}")))?
}

#[tauri::command]
pub async fn suggest_run(state: State<'_, AppState>, input: SuggestInput) -> Result<Suggestions, SuggestFailure> {
    let suggester = state.suggester.clone();
    off_thread(move || suggester.suggest(&input)).await
}

#[tauri::command]
pub async fn suggest_preview(state: State<'_, AppState>, input: PreviewInput) -> Result<Arrangement, SuggestFailure> {
    let suggester = state.suggester.clone();
    off_thread(move || suggester.preview(&input)).await
}

#[tauri::command]
pub fn suggest_stop_preview(state: State<'_, AppState>) {
    state.suggester.stop_preview();
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_studio_automix::{Counting, Lane, Origin, Song, Stem, TrackRef};

    fn song(id: &str, at: f64) -> Song {
        Song {
            id: id.into(),
            track: TrackRef { plugin_id: "p".into(), track_id: id.into() },
            track_hash: "a".repeat(64),
            model_id: Some("htdemucs".into()),
            at_beat: at,
            start_beat: 16.0,
            beats: 128.0,
            counting: Counting::One,
            shift_semitones: 0,
            locked: false,
            origin: Origin::Auto,
        }
    }

    #[test]
    fn a_set_played_from_a_later_song_starts_there() {
        let a = Arrangement {
            schema_version: SchemaVersion,
            id: "set".into(),
            revision: 1,
            parent_revision: None,
            seed: 1,
            options: default_options(2),
            beats_per_bar: 4,
            tempo: vec![TempoPoint { beat: 0.0, bpm: 120.0, ramp_beats: None }, TempoPoint { beat: 100.0, bpm: 124.0, ramp_beats: None }],
            total_beats: 240.0,
            songs: vec![song("a", 0.0), song("b", 112.0)],
            lanes: vec![Lane { id: "la".into(), song: "a".into(), stem: Stem::Drums }, Lane { id: "lb".into(), song: "b".into(), stem: Stem::Drums }],
            parts: vec![],
            transitions: vec![],
            scenes: vec![],
            excluded: vec![],
            diagnostics: vec![],
            preview: false,
        };
        let later = from_song_on(a.clone(), 1).unwrap();
        assert_eq!(later.songs.len(), 1);
        assert_eq!(later.songs[0].at_beat, 0.0);
        assert_eq!(later.lanes.len(), 1);
        assert_eq!(later.total_beats, 128.0);
        assert_eq!(later.tempo[0].beat, 0.0);
        assert!((later.tempo[0].bpm - 124.0).abs() < 1e-9, "{}", later.tempo[0].bpm);
        assert_eq!(from_song_on(a.clone(), 2).unwrap_err().code, "request");
        assert_eq!(from_song_on(a.clone(), 0).unwrap(), a);
    }

    #[test]
    fn automix_failures_keep_their_kind() {
        assert_eq!(SuggestFailure::from(AutomixFailure::Preview("x".into())).code, "preview");
        assert_eq!(SuggestFailure::from(AutomixFailure::NoUsableTrack).code, "no_usable_track");
    }
}
