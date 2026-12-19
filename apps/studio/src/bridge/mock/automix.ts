// The browser's stand-in for `crates/automix` and the app shell's set player (docs/automix.md). It plans a full arrangement (tempo map,
// songs, four stem lanes with parts, transitions, scenes, diagnostics), honours `base` locks and `excluded`, is seeded, and, with an engine,
// plays the arrangement: it loads each song on a free deck ahead of time, starts it on the playing deck's beat and shapes stem gains.
import type { DeckId, EngineBridge, EngineCommand, EngineMessage, StemName } from "../engine";
import { STEM_NAMES } from "../engine";
import { AutomixError, type AutomixArrangement, type AutomixBridge, type AutomixDiagnostic, type AutomixOptions, type AutomixStatus, type AutomixTrack } from "../host";
import type { TransitionKind } from "../suggest";

type Origin = "auto" | "user";
interface Song { id: string; track: { plugin_id: string; track_id: string }; track_hash: string; model_id?: string; at_beat: number; start_beat: number; beats: number; counting: 0.5 | 1 | 2; shift_semitones: number; locked: boolean; origin: Origin }
interface Lane { id: string; song: string; stem: StemName }
interface Part { id: string; lane: string; at_beat: number; beats: number; gain: number; rise: number; fall: number; muted: boolean; locked: boolean; origin: Origin }
interface Transition { id: string; kind: TransitionKind; from_song: string; to_song: string; at_beat: number; beats: number; locked: boolean; origin: Origin }
interface Planned {
  schema_version: 1; id: string; revision: number; parent_revision?: number; seed: number; options: AutomixOptions; beats_per_bar: number;
  tempo: { beat: number; bpm: number; ramp_beats?: number }[]; total_beats: number; songs: Song[]; lanes: Lane[]; parts: Part[]; transitions: Transition[];
  scenes: { at_beat: number; title: string; song: string }[]; excluded: { plugin_id: string; track_id: string }[]; diagnostics: AutomixDiagnostic[];
}

/** Mix beats a song holds a deck for each `stay`. */
const STAY: Readonly<Record<AutomixOptions["stay"], number>> = { short: 96, medium: 160, long: 256 };
/** Mix beats each kind of change takes. */
const BLEND: Readonly<Record<TransitionKind, number>> = { cut: 0, swap: 16, drop: 16, tease: 32, fade: 32 };
const KINDS: Readonly<Record<AutomixOptions["bold"], readonly TransitionKind[]>> = {
  subtle: ["fade", "swap", "fade"], club: ["swap", "drop", "fade", "tease"], wild: ["drop", "tease", "cut", "swap"],
};
const GAIN: Readonly<Record<StemName, number>> = { voice: 1, drums: 1, bass: 0.9, rest: 0.8 };
/** Below this many mix beats a gap between locked songs is not worth a song. */
const SHORTEST = 64;

/** mulberry32: a small seeded generator, so the same seed gives the same plan. */
function random(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const sameTrack = (a: { plugin_id: string; track_id: string }, b: { plugin_id: string; track_id: string }) => a.plugin_id === b.plugin_id && a.track_id === b.track_id;
const bars = (beats: number, bpb: number) => Math.floor(beats / bpb) * bpb;
const songEnd = (song: Song) => song.at_beat + song.beats;

/** Track beats per mix beat that put a track nearest its own tempo at `mix` bpm. */
function counting(mix: number, bpm: number): 0.5 | 1 | 2 {
  return ([1, 0.5, 2] as const).reduce((best, one) => (Math.abs(Math.log((mix * one) / bpm)) < Math.abs(Math.log((mix * best) / bpm)) ? one : best), 1 as 0.5 | 1 | 2);
}

/** Orders the free tracks by `vibe`, keeps a lead first, then lets the seed swap a few neighbours (another take sounds different). */
function order(tracks: readonly AutomixTrack[], options: AutomixOptions, rand: () => number): AutomixTrack[] {
  const [first, ...rest] = tracks;
  if (!first) return [];
  const lead = options.lead ? [first] : [];
  const pool = options.lead ? rest : [...tracks];
  let ordered: AutomixTrack[];
  if (options.vibe === "build") ordered = [...pool].sort((a, b) => a.energy - b.energy);
  else if (options.vibe === "wind") ordered = [...pool].sort((a, b) => b.energy - a.energy);
  else if (options.vibe === "party") ordered = [...pool].sort((a, b) => b.energy - a.energy).map((one, at) => ({ one, key: at + rand() * 6 })).sort((a, b) => a.key - b.key).map(({ one }) => one);
  else {
    ordered = [];
    let bpm = lead[0]?.bpm ?? pool[0]?.bpm ?? 124;
    const left = [...pool];
    while (left.length > 0) {
      const at = left.reduce((best, one, index) => (Math.abs(one.bpm - bpm) < Math.abs(left[best]!.bpm - bpm) ? index : best), 0);
      const [next] = left.splice(at, 1);
      ordered.push(next!);
      bpm = next!.bpm;
    }
  }
  for (let at = 0; at + 1 < ordered.length; at += 1) {
    if (rand() < 0.3) [ordered[at], ordered[at + 1]] = [ordered[at + 1]!, ordered[at]!];
  }
  return [...lead, ...ordered];
}

/** Each stem's span inside a song from its incoming and outgoing change: [start, end, rise, fall]. */
function stemSpans(song: Song, incoming: Transition | undefined, outgoing: Transition | undefined): Record<StemName, [number, number, number, number]> {
  const spans = Object.fromEntries(STEM_NAMES.map((stem) => [stem, [song.at_beat, songEnd(song), 0, 0]])) as Record<StemName, [number, number, number, number]>;
  if (incoming) {
    const { at_beat: t0, beats: length, kind } = incoming;
    const t1 = t0 + length;
    for (const stem of STEM_NAMES) {
      const span = spans[stem];
      if (kind === "fade") { span[0] = t0; span[2] = length; }
      else if (kind === "swap") { span[0] = stem === "voice" ? t1 : t0; span[2] = 4; }
      else if (kind === "tease") { span[0] = stem === "voice" ? t0 : t1; span[2] = stem === "voice" ? length / 2 : 2; }
      else if (kind === "drop") { span[0] = stem === "rest" ? t0 : t1; span[2] = stem === "rest" ? length : 0; }
      else span[0] = t1;
    }
  }
  if (outgoing) {
    const { at_beat: t0, beats: length, kind } = outgoing;
    const t1 = t0 + length;
    for (const stem of STEM_NAMES) {
      const span = spans[stem];
      if (kind === "fade") { span[1] = t1; span[3] = length; }
      else if (kind === "swap") { span[1] = stem === "voice" ? t1 : t0 + 4; span[3] = 4; }
      else if (kind === "tease") { span[1] = stem === "voice" ? t0 + 4 : t1; span[3] = stem === "voice" ? 4 : length; }
      else if (kind === "drop") { span[1] = stem === "bass" ? t0 + length / 2 : t1; span[3] = stem === "bass" ? 2 : 4; }
      else span[1] = t1;
    }
  }
  for (const stem of STEM_NAMES) {
    const span = spans[stem];
    span[0] = Math.max(song.at_beat, Math.min(span[0], songEnd(song) - 1));
    span[1] = Math.min(songEnd(song), Math.max(span[1], span[0] + 1));
  }
  return spans;
}

/** Plans like `automix::plan` does in shape: order, place around locked songs, pick changes, then tempo, lanes, parts and scenes. */
export function planArrangement(request: Parameters<AutomixBridge["plan"]>[0]): AutomixArrangement {
  const { options, seed, base: rawBase } = request;
  const base = rawBase as unknown as Planned | undefined;
  const rand = random(seed);
  const excluded = base?.excluded ?? [];
  const diagnostics: AutomixDiagnostic[] = [];
  const offered = request.tracks.filter((track) => !excluded.some((ref) => sameTrack(ref, track.track)));
  // A track without ready stems is placed as a full-mix song: it plays its unsplit track, so its changes are cuts and fades (docs/automix.md).
  for (const track of offered) {
    if (track.stems.state !== "ready") {
      diagnostics.push({ code: "stems_missing", severity: "info", message: `The stems of ${track.title ?? track.track.track_id} are not split, so it plays its full mix and only cuts and fades.`, ref: track.track.track_id });
    }
  }
  const usable = offered.filter((track) => track.beats.length >= SHORTEST);
  if (usable.length === 0) throw new AutomixError("no_usable_track", "No song in the lineup has a beat grid yet.", diagnostics);
  const byTrack = (song: { track: { plugin_id: string; track_id: string } }) => usable.find((one) => sameTrack(one.track, song.track));
  const bpb = usable[0]!.beats_per_bar;

  const locked = (base?.songs ?? []).filter((song) => song.locked && byTrack(song)).sort((a, b) => a.at_beat - b.at_beat);
  for (const song of (base?.songs ?? []).filter((one) => one.locked && !byTrack(one))) {
    diagnostics.push({ code: "lock_conflict", severity: "warning", message: `A locked song is no longer in the lineup; it was left out.`, ref: song.id });
  }
  const free = order(usable.filter((track) => !locked.some((song) => sameTrack(song.track, track.track))), options, rand)
    .slice(0, Math.max(0, (options as AutomixOptions & { size?: number }).size ?? Infinity) - locked.length);

  const ids = new Set(locked.map((song) => song.id));
  let serial = 1;
  const idFor = (track: AutomixTrack) => {
    const kept = base?.songs.find((song) => sameTrack(song.track, track.track) && !ids.has(song.id));
    if (kept) { ids.add(kept.id); return kept.id; }
    while (ids.has(`s${serial}`)) serial += 1;
    ids.add(`s${serial}`);
    return `s${serial}`;
  };

  let mix = locked[0] && locked[0].at_beat === 0 ? byTrack(locked[0])!.bpm : (free[0] ?? usable[0]!).bpm;
  const kinds = KINDS[options.bold];
  const nextKind = () => kinds[Math.floor(rand() * kinds.length)]!;
  const blendOf = (kind: TransitionKind) => (options.bold === "wild" ? BLEND[kind] / 2 : BLEND[kind]);
  const placed: Song[] = [];
  const pending = [...locked];
  let cursor = 0;
  let kind = nextKind();
  for (const track of free) {
    const count = counting(mix, track.bpm);
    const start = Math.min(bars(Math.floor(rand() * 3) * 16, bpb), bars(track.beats.length / 2, bpb));
    const playable = bars((track.beats.length - start) / count, bpb);
    let want = Math.min(playable, bars(STAY[options.stay] + (rand() - 0.5) * 32, bpb));
    while (pending[0] && pending[0].at_beat < cursor + SHORTEST) {
      const song = pending.shift()!;
      placed.push(song);
      cursor = Math.max(cursor, songEnd(song) - blendOf(kind));
    }
    const wall = pending[0];
    if (wall) want = Math.min(want, wall.at_beat + blendOf(kind) - cursor);
    if (want < SHORTEST) {
      diagnostics.push({ code: "no_fit", severity: "warning", message: `${track.title ?? track.track.track_id} did not fit between the locked songs; it was left out.`, ref: track.track.track_id });
      continue;
    }
    const song: Song = {
      id: idFor(track), track: track.track, track_hash: track.track_hash, ...(track.stems.state === "ready" ? { model_id: track.stems.model_id ?? "htdemucs" } : {}), at_beat: cursor, start_beat: start, beats: want,
      counting: count, shift_semitones: 0, locked: false, origin: "auto",
    };
    placed.push(song);
    kind = nextKind();
    cursor = Math.max(cursor, songEnd(song) - blendOf(kind));
    mix = track.bpm / count;
  }
  placed.push(...pending);
  const songs = placed.sort((a, b) => a.at_beat - b.at_beat);
  if (songs.length === 0) throw new AutomixError("no_fit", "Nothing could be placed around the locked songs.", diagnostics);
  // Close the gaps the locks left: stretch an unlocked song before a gap, or pull an unlocked song after it in; never touch a locked one.
  for (let at = 1; at < songs.length; at += 1) {
    const before = songs[at - 1]!;
    const after = songs[at]!;
    const gap = after.at_beat - songEnd(before);
    if (gap <= 0) continue;
    const room = bars((byTrack(before)!.beats.length - before.start_beat) / before.counting, bpb) - before.beats;
    if (!before.locked && room >= gap + 16) before.beats += gap + 16;
    else if (!after.locked && (songs[at + 1]?.at_beat ?? Infinity) > songEnd(before)) {
      after.beats += after.at_beat - songEnd(before) + 16;
      after.at_beat = songEnd(before) - 16;
      after.beats = Math.min(after.beats, bars((byTrack(after)!.beats.length - after.start_beat) / after.counting, bpb));
    }
  }

  const transitions: Transition[] = [];
  for (let at = 1; at < songs.length; at += 1) {
    const from = songs[at - 1]!;
    const to = songs[at]!;
    const kept = base?.transitions.find((one) => one.locked && one.from_song === from.id && one.to_song === to.id);
    if (kept) { transitions.push(kept); continue; }
    if (to.at_beat > songEnd(from)) {
      diagnostics.push({ code: "no_fit", severity: "error", message: `Silence before ${byTrack(to)!.title ?? to.id}: move or unlock a song so the gap can be filled.`, ref: to.id });
      continue;
    }
    const overlap = songEnd(from) - to.at_beat;
    const fullMix = from.model_id === undefined || to.model_id === undefined;
    const chosen: TransitionKind = overlap === 0 ? "cut" : fullMix ? "fade" : overlap <= 16 ? (rand() < 0.5 ? "swap" : "drop") : rand() < 0.6 ? "fade" : "tease";
    transitions.push({ id: `t-${from.id}-${to.id}`, kind: chosen, from_song: from.id, to_song: to.id, at_beat: to.at_beat, beats: overlap, locked: false, origin: "auto" });
  }

  const tempo: Planned["tempo"] = [{ beat: 0, bpm: Math.round(byTrack(songs[0]!)!.bpm * 100) / 100 }];
  for (const transition of transitions) {
    const to = songs.find((song) => song.id === transition.to_song)!;
    const own = byTrack(to)!.bpm / to.counting;
    const last = tempo[tempo.length - 1]!;
    const ratio = own / last.bpm;
    if (Math.abs(Math.log(ratio)) > 0.08) {
      diagnostics.push({ code: "tempo_far", severity: "warning", message: `${byTrack(to)!.title ?? to.id} is ${Math.round(Math.abs(ratio - 1) * 100)}% from the mix tempo; it plays stretched.`, ref: transition.id });
    }
    const target = Math.round(last.bpm * Math.min(1.06, Math.max(0.94, ratio)) * 100) / 100;
    const point = Math.max(transition.at_beat, last.beat + (last.ramp_beats ?? 0) + 1);
    if (Math.abs(target - last.bpm) >= 0.5) tempo.push({ beat: point, bpm: target, ...(transition.beats > 0 ? { ramp_beats: Math.max(4, transition.beats) } : {}) });
  }
  for (let at = 0; at + 1 < tempo.length; at += 1) {
    const point = tempo[at]!;
    const room = tempo[at + 1]!.beat - point.beat - 1;
    if (point.ramp_beats !== undefined && point.ramp_beats > room) point.ramp_beats = Math.max(1, room);
  }

  // A full-mix song has only its `rest` lane: the whole track as one part.
  const stemsOf = (song: Song): readonly StemName[] => (song.model_id === undefined ? ["rest"] : STEM_NAMES);
  const lanes = songs.flatMap((song) => stemsOf(song).map((stem) => ({ id: `${song.id}-${stem}`, song: song.id, stem })));
  const parts: Part[] = [];
  for (const song of songs) {
    const spans = stemSpans(song, transitions.find((one) => one.to_song === song.id), transitions.find((one) => one.from_song === song.id));
    const broken = song.model_id !== undefined && song.beats >= 128 && rand() < (options.vibe === "party" || options.vibe === "build" ? 0.7 : 0.4);
    for (const stem of stemsOf(song)) {
      const lane = `${song.id}-${stem}`;
      const keep = (base?.parts ?? []).filter((part) => part.lane === lane && part.locked);
      if (keep.length > 0) { parts.push(...keep); continue; }
      const [start, end, rise, fall] = spans[stem];
      const gain = Math.round((GAIN[stem] - rand() * 0.1) * 100) / 100;
      const make = (at: number, beats: number, up: number, down: number, index: number): Part => ({
        id: `${lane}-${index}`, lane, at_beat: at, beats, gain, rise: Math.min(up, beats), fall: Math.min(down, beats), muted: false, locked: false, origin: "auto",
      });
      const middle = bars(song.at_beat + song.beats / 2, bpb);
      if (broken && (stem === "drums" || (stem === "bass" && options.vibe === "build")) && middle - start >= 16 && end - (middle + 8) >= 16) {
        parts.push(make(start, middle - start, rise, 1, 1), make(middle + 8, end - middle - 8, stem === "drums" ? 0 : 4, fall, 2));
      } else parts.push(make(start, end - start, rise, fall, 1));
    }
  }

  const scenes = songs.map((song) => {
    const track = byTrack(song)!;
    return { at_beat: song.at_beat, title: [track.artist, track.title].filter(Boolean).join(" \u2013 ").slice(0, 120) || song.track.track_id, song: song.id };
  });
  return {
    schema_version: 1, id: base?.id ?? `set-${seed}`, revision: (base?.revision ?? 0) + 1, ...(base ? { parent_revision: base.revision } : {}), seed, options, beats_per_bar: bpb,
    tempo, total_beats: Math.max(...songs.map(songEnd)), songs, lanes, parts, transitions, scenes, excluded, diagnostics,
  } satisfies Planned as unknown as AutomixArrangement;
}

/** What `apply` refuses: an error diagnostic, or a stretch with no song playing. */
function refusal(arrangement: Planned, tracks: readonly AutomixTrack[]): AutomixError | null {
  const errors = arrangement.diagnostics.filter((one) => one.severity === "error");
  if (errors.length > 0) return new AutomixError("arrangement_error", errors[0]!.message, errors);
  const songs = [...arrangement.songs].sort((a, b) => a.at_beat - b.at_beat);
  let end = 0;
  for (const song of songs) {
    if (song.at_beat > end) {
      const title = tracks.find((one) => sameTrack(one.track, song.track))?.title ?? song.id;
      const gap: AutomixDiagnostic = { code: "no_fit", severity: "error", message: `Silence before ${title}: nothing plays for ${song.at_beat - end} beats.`, ref: song.id };
      return new AutomixError("no_fit", gap.message, [gap]);
    }
    end = Math.max(end, songEnd(song));
  }
  return null;
}

type SongStage = "waiting" | "loading" | "loaded" | "starting" | "playing" | "done";

/** Plays an arrangement on an engine: one deck per song by availability, loads ahead, starts on the playing deck's beat, shapes stem gains. */
class SetPlayer {
  private readonly stage = new Map<string, SongStage>();
  private readonly deckOf = new Map<string, DeckId>();
  private readonly epochs = new Map<DeckId, number>();
  private readonly gains = new Map<string, number>();
  private readonly songs: Song[];
  private readonly unsubscribe: () => void;
  private mix = 0;
  private advancing = false;
  private again = false;
  sent = 0;
  total = 0;
  active = true;

  constructor(private readonly engine: EngineBridge, private readonly arrangement: Planned, private readonly tracks: readonly AutomixTrack[]) {
    this.songs = [...arrangement.songs].sort((a, b) => a.at_beat - b.at_beat);
    const decks = Array.from({ length: arrangement.options.max_decks }, (_, at) => (at + 1) as DeckId);
    const busyUntil = new Map<DeckId, number>();
    for (const song of this.songs) {
      const deck = decks.find((one) => (busyUntil.get(one) ?? -Infinity) <= song.at_beat - 16) ?? null;
      if (deck === null) throw new AutomixError("decks_exceeded", `Not enough decks for ${song.id}.`, [{ code: "decks_exceeded", severity: "error", message: `Not enough decks for ${song.id}.`, ref: song.id }]);
      busyUntil.set(deck, songEnd(song));
      this.deckOf.set(song.id, deck);
      this.stage.set(song.id, "waiting");
    }
    this.total = this.songs.length * 6 + arrangement.parts.length * 2;
    this.unsubscribe = engine.subscribe((message) => this.hear(message));
    this.advance();
  }

  stop(): void {
    this.active = false;
    this.unsubscribe();
  }

  private send(command: EngineCommand): void {
    if (!this.active) return;
    this.sent += 1;
    this.engine.send(command).catch(() => undefined);
  }

  private track(song: Song): AutomixTrack {
    return this.tracks.find((one) => sameTrack(one.track, song.track))!;
  }

  private hear(message: EngineMessage): void {
    if (!this.active || message.kind !== "event") return;
    const event = message.event;
    if (event.event === "deck.ready") {
      const song = this.songs.find((one) => this.deckOf.get(one.id) === event.deck && this.stage.get(one.id) === "loading");
      if (song) this.stage.set(song.id, "loaded");
      this.epochs.set(event.deck, event.epoch);
      this.advance();
    } else if (event.event === "deck.state" && event.playing && event.beat !== null) {
      const lead = this.leading();
      if (lead && this.deckOf.get(lead.id) === event.deck) this.mix = lead.at_beat + (event.beat - lead.start_beat) / lead.counting;
      this.advance();
    }
  }

  /** The song whose deck drives the mix clock: the earliest still playing. */
  private leading(): Song | undefined {
    return this.songs.find((song) => this.stage.get(song.id) === "playing");
  }

  /**
   * Steps every song's stage. An engine may answer a command with events at once (the mock with no latency does), and those call
   * `advance` again: such a nested call only asks for one more pass, so stages never run twice for one change.
   */
  private advance(): void {
    if (this.advancing) {
      this.again = true;
      return;
    }
    this.advancing = true;
    try {
      do {
        this.again = false;
        this.step();
      } while (this.again && this.active);
    } finally {
      this.advancing = false;
    }
  }

  private step(): void {
    const lead = this.leading();
    for (const song of this.songs) {
      const deck = this.deckOf.get(song.id)!;
      const stage = this.stage.get(song.id);
      const deckFree = !this.songs.some((one) => one !== song && this.deckOf.get(one.id) === deck && ["loading", "loaded", "starting", "playing"].includes(this.stage.get(one.id)!));
      if (stage === "waiting" && deckFree && (song === this.songs[0] || song.at_beat - this.mix <= 32)) {
        const track = this.track(song);
        this.stage.set(song.id, "loading");
        this.send({
          cmd: "deck.load", deck, track: song.track,
          ...(song.model_id === undefined ? { mix: { path: song.track.track_id, track_hash: song.track_hash } } : { stems: { track_hash: song.track_hash, model_id: song.model_id } }),
          beat_grid: { beats: track.beats, bpm: track.bpm, downbeat_index: track.downbeat_index, beats_per_bar: track.beats_per_bar }, start: { beat: song.start_beat },
        });
      } else if (stage === "loaded") {
        this.stage.set(song.id, "starting");
        const point = [...this.arrangement.tempo].reverse().find((one) => one.beat <= song.at_beat) ?? this.arrangement.tempo[0]!;
        this.send({ cmd: "deck.tempo", deck, bpm: Math.round(point.bpm * song.counting * 100) / 100 });
        if (song.model_id === undefined) this.send({ cmd: "mixer.deck.gain", deck, gain: 0 });
        else for (const stem of STEM_NAMES) this.send({ cmd: "deck.stem.gain", deck, stem, gain: 0 });
        if (!lead) this.send({ cmd: "deck.play", deck });
        else {
          const leadDeck = this.deckOf.get(lead.id)!;
          this.send({ cmd: "deck.play", deck, at: { deck: leadDeck, beat: lead.start_beat + (song.at_beat - lead.at_beat) * lead.counting } });
        }
      } else if (stage === "starting" && this.mix >= song.at_beat - 0.25) {
        this.stage.set(song.id, "playing");
      } else if (stage === "playing" && this.mix >= songEnd(song)) {
        this.stage.set(song.id, "done");
        this.send({ cmd: "deck.pause", deck });
        this.send({ cmd: "deck.eject", deck });
      }
      if (this.stage.get(song.id) === "playing" || (song === this.songs[0] && this.stage.get(song.id) === "starting")) this.shape(song, deck);
    }
    if (this.songs.every((song) => this.stage.get(song.id) === "done")) this.stop();
  }

  /** Sends each stem's gain (a full-mix song's deck gain, from its rest lane) at the current mix beat when it moved by more than 2 %. */
  private shape(song: Song, deck: DeckId): void {
    for (const stem of song.model_id === undefined ? (["rest"] as const) : STEM_NAMES) {
      const lane = `${song.id}-${stem}`;
      const gain = this.arrangement.parts.filter((part) => part.lane === lane && !part.muted).reduce((most, part) => {
        const into = this.mix - part.at_beat;
        const left = part.at_beat + part.beats - this.mix;
        if (into < 0 || left < 0) return most;
        const up = part.rise > 0 ? Math.min(1, into / part.rise) : 1;
        const down = part.fall > 0 ? Math.min(1, left / part.fall) : 1;
        return Math.max(most, part.gain * Math.min(up, down));
      }, 0);
      const key = `${deck}-${stem}`;
      if (Math.abs((this.gains.get(key) ?? -1) - gain) > 0.02) {
        this.gains.set(key, gain);
        const rounded = Math.round(gain * 1000) / 1000;
        this.send(song.model_id === undefined ? { cmd: "mixer.deck.gain", deck, gain: rounded } : { cmd: "deck.stem.gain", deck, stem, gain: rounded });
      }
    }
  }
}

/** Plans with `planArrangement`; plays through `engine` when there is one (the browser preview), else only reports it as running. */
export class MockAutomix implements AutomixBridge {
  private player: SetPlayer | null = null;
  private idle = { active: false, total: 0, sent: 0 };

  constructor(private readonly engine: EngineBridge | null = null, private readonly latencyMs = 0) {}

  private later<T>(work: () => T): Promise<T> {
    return new Promise((resolve, reject) => setTimeout(() => {
      try { resolve(work()); } catch (error) { reject(error); }
    }, this.latencyMs));
  }

  plan(request: Parameters<AutomixBridge["plan"]>[0]): Promise<AutomixArrangement> {
    return this.later(() => planArrangement(request));
  }

  apply(arrangement: AutomixArrangement, tracks: readonly AutomixTrack[]): Promise<{ commands: number; warnings: readonly AutomixDiagnostic[] }> {
    return this.later(() => {
      const planned = arrangement as unknown as Planned;
      const refused = refusal(planned, tracks);
      if (refused) throw refused;
      this.player?.stop();
      this.player = null;
      const warnings = planned.diagnostics.filter((one) => one.severity === "warning");
      if (!this.engine) {
        this.idle = { active: true, total: planned.songs.length * 6, sent: 0 };
        return { commands: this.idle.total, warnings };
      }
      this.player = new SetPlayer(this.engine, planned, tracks);
      return { commands: this.player.total, warnings };
    });
  }

  stop(): Promise<void> {
    return this.later(() => {
      this.player?.stop();
      this.idle = { ...this.idle, active: false };
    });
  }

  status(): Promise<AutomixStatus> {
    return this.later(() => {
      const player = this.player;
      if (!player) return { active: this.idle.active, total: this.idle.total, sent: this.idle.sent, waiting: 0, pending: 0 };
      return { active: player.active, total: player.total, sent: player.sent, waiting: Math.max(0, player.total - player.sent), pending: 0 };
    });
  }
}
