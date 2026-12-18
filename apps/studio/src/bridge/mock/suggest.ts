// What plays well next (docs/automix.md, Suggestions) computed in the browser with automix's own arithmetic (tune.rs, order.rs), so
// the mock ranks the demo library the way the Rust host will.
import type { AnalysisBridge, Section } from "../analysis";
import type { TrackRef } from "../engine";
import type { AutomixArrangement } from "../host";
import { camelot, primaryLocation, type LibraryBridge, type LibraryTrack, type MusicalKey, type Uid } from "../library";
import { SuggestError, type Boldness, type Direction, type KeyRelation, type PreviewRequest, type Suggestion, type SuggestBridge, type SuggestRequest, type Suggestions, type TransitionKind } from "../suggest";
import { STEM_MODEL, hashHex, sungShare } from "./catalog";

/** What automix knows of a track (`facts`). */
export interface Facts {
  readonly uid: Uid;
  readonly track: TrackRef;
  readonly hash: string;
  readonly title: string;
  readonly artist: string;
  readonly bpm: number;
  readonly key: MusicalKey | null;
  readonly energy: number;
  readonly durationSeconds: number;
  readonly sections: readonly Section[];
  readonly stems: boolean;
}

export interface RankOptions {
  readonly limit: number;
  readonly direction: Direction;
  readonly bold: Boldness;
  readonly maxShift: 0 | 1 | 2;
  readonly requireStems: boolean;
  readonly masterBpm?: number;
}

const BPB = 4;
const round3 = (value: number) => Math.sign(value) * Math.round(Math.abs(value) * 1000) / 1000;
const clamp01 = (value: number) => Math.min(1, Math.max(0, value));

/** `tune::counts`: how many mix beats one track beat takes (1, 2 or 0.5), whichever is nearest the track's own tempo. */
function counts(mix: number, own: number): number {
  const far = (times: number) => Math.abs(Math.log(mix / own / times));
  let best = 1;
  for (const times of [2, 0.5]) if (far(times) < far(best)) best = times;
  return best;
}

/** The key's place on the circle of fifths, a minor key counted as its relative major (`tune::fifths`). */
const fifths = (key: MusicalKey, shift: number) => ((((key.mode === "major" ? key.tonic : key.tonic + 3) + shift) % 12) + 12) % 12 * 7 % 12;

/** `tune::agree`: 1 for the same or relative key, 0 three or more fifths apart. */
export function agree(a: MusicalKey, shiftA: number, b: MusicalKey, shiftB: number): number {
  const d = Math.abs(fifths(a, shiftA) - fifths(b, shiftB));
  return 1 - Math.min(Math.min(d, 12 - d), 3) / 3;
}

/** `tune::best_shift`: the shift of `b` in −max…max agreeing best, less 0.06 a semitone; ties to the smaller, then the downward one. */
export function bestShift(a: MusicalKey, shiftA: number, b: MusicalKey, max: number): { shift: number; value: number } {
  let best = { shift: 0, value: agree(a, shiftA, b, 0) };
  for (let n = 1; n <= max; n += 1) {
    for (const by of [-n, n]) {
      const value = agree(a, shiftA, b, by) - 0.06 * n;
      if (value > best.value) best = { shift: by, value };
    }
  }
  return best;
}

const keyGap = (a: MusicalKey | null, b: MusicalKey | null) => (a && b ? clamp01((1 - bestShift(a, 0, b, 2).value - 0.15) / 0.6) : 0.5);
const shifted = (key: MusicalKey, by: number): MusicalKey => ({ tonic: (((key.tonic + by) % 12) + 12) % 12, mode: key.mode });

/** The Camelot relation from `from` to `to` and the move the short way round (−5…+6). */
export function relation(from: MusicalKey, to: MusicalKey): { relation: Exclude<KeyRelation, "unknown">; move: number; from: string; to: string } {
  const a = camelot(from);
  const b = camelot(to);
  const raw = (Number.parseInt(b, 10) - Number.parseInt(a, 10) + 12) % 12;
  const move = raw > 6 ? raw - 12 : raw;
  const sameLetter = a.slice(-1) === b.slice(-1);
  const kind: Exclude<KeyRelation, "unknown"> =
    move === 0 ? (sameLetter ? "same" : "relative")
    : Math.abs(move) === 1 ? (sameLetter ? "adjacent" : "diagonal")
    : sameLetter && (move === 2 || move === -5) ? "energy_boost"
    : "far";
  return { relation: kind, move, from: a, to: b };
}

/** `order::force`: how hard a track hits at a tempo, from its energy and speed. */
const force = (energy: number, bpm: number) => 0.5 * energy + 0.5 * clamp01(Math.log(bpm / 80) / 0.7);

/** `order::gap(O, c).all()`: one number for how far apart two tracks are. */
function gapAll(o: Facts, c: Facts): number {
  const times = counts(o.bpm, c.bpm);
  const by = Math.abs(Math.log(o.bpm / c.bpm / times));
  const speed = Math.min(1, Math.max(0, by - 0.02) / 0.16 + (times === 1 ? 0 : 0.2));
  const key = keyGap(o.key, c.key);
  const forceGap = Math.min(1, Math.abs(force(o.energy, o.bpm) - force(c.energy, c.bpm)) / 0.35);
  return Math.max(speed * 0.5 + key * 0.4 + forceGap * 0.1, speed * 0.8, key * 0.6);
}

const beatsOf = (facts: Facts) => Math.floor((facts.durationSeconds * facts.bpm) / 60);

function energyGap(direction: Direction, delta: number, o: Facts, c: Facts, master: number): number {
  switch (direction) {
    case "any": return Math.min(1, Math.abs(force(c.energy, master) - force(o.energy, master)) / 0.35);
    case "keep": return Math.min(1, Math.abs(delta) / 0.25);
    case "up": return delta < 0.05 ? Math.min(1, (0.05 - delta) / 0.25) : delta > 0.3 ? Math.min(1, (delta - 0.3) / 0.3) : 0;
    case "down": return -delta < 0.05 ? Math.min(1, (0.05 + delta) / 0.25) : -delta > 0.3 ? Math.min(1, (-delta - 0.3) / 0.3) : 0;
  }
}

/** Cuts a line to at most 120 characters on a word boundary. */
const fit120 = (text: string) => {
  if (text.length <= 120) return text;
  const cut = text.slice(0, 120);
  return cut.slice(0, cut.lastIndexOf(" ")).replace(/[;,]$/, "");
};

const signed = (value: number) => (value > 0 ? `+${value}` : value < 0 ? `\u2212${-value}` : "0");

function reasonOf(kind: TransitionKind, bars: number, why: string, key: Suggestion["key"], shift: number, change: number, counting: number, delta: number): string {
  const keyText =
    key.relation === "unknown" ? "key unknown"
    : key.relation === "same" ? "same key"
    : key.relation === "relative" ? "relative key"
    : key.relation === "adjacent" ? `one step ${key.move > 0 ? "up" : "down"} the wheel`
    : key.relation === "diagonal" ? "one step across the wheel"
    : key.relation === "energy_boost" ? `energy boost ${key.move === 2 ? "+2" : "+7"}`
    : "keys clash";
  const pitched = shift !== 0 ? ` pitched ${signed(shift)}` : "";
  const tempo = (Math.abs(change) < 0.05 ? "same tempo" : `${Math.abs(change).toFixed(1)}% ${change > 0 ? "faster" : "slower"}`)
    + (counting === 0.5 ? ", counted half-time" : counting === 2 ? ", counted double-time" : "");
  const energy = Math.abs(delta) < 0.05 ? "energy level" : delta > 0 ? "energy up" : "energy down";
  const head = kind === "cut" ? `Cut on the downbeat: ${why}` : `${kind[0]!.toUpperCase()}${kind.slice(1)} over ${bars} bars: ${why}`;
  return fit120(`${head}; ${keyText}${pitched}, ${tempo}, ${energy}.`);
}

/** Scores one candidate against the outgoing track (docs/automix.md, Parts, Key relation, Transition kind). */
export function score(o: Facts, c: Facts, options: RankOptions, current: readonly Facts[]): { suggestion: Omit<Suggestion, "rank">; raw: number } {
  const master = options.masterBpm ?? o.bpm;
  const counting = (1 / counts(master, c.bpm)) as 0.5 | 1 | 2;
  const r = (master * counting) / c.bpm;
  const tempo = Math.min(1, Math.max(0, Math.abs(Math.log(r)) - 0.02) / 0.16 + (counting !== 1 ? 0.2 : 0));
  const best = o.key && c.key ? bestShift(o.key, 0, c.key, options.maxShift) : null;
  const shift = best?.shift ?? 0;
  const related = o.key && c.key ? relation(o.key, shifted(c.key, shift)) : null;
  let key = best ? clamp01((1 - best.value - 0.15) / 0.6) : 0.5;
  if (options.direction === "up" && related?.relation === "energy_boost") key = Math.min(key, 0.2);
  const delta = c.energy - o.energy;
  const energy = energyGap(options.direction, delta, o, c, master);
  const lo = beatsOf(o);
  const so = sungShare(o.sections, Math.max(0, lo - 16 * BPB), lo);
  const si = sungShare(c.sections, 0, 16 * BPB);
  const fit = best ? best.value : 0.3;
  const vocal = Math.min(1, so / 0.5) * Math.min(1, si / 0.5) * (0.5 + 0.5 * (1 - fit));
  const artist = current.some((one) => one.artist && one.artist === c.artist) ? 1 : 0;
  const raw = 1 - Math.min(1, Math.max(0.35 * tempo + 0.3 * key + 0.2 * energy + 0.15 * vocal + 0.1 * artist, 0.8 * tempo, 0.6 * key));

  const far = gapAll(o, c);
  const sungO = sungShare(o.sections, 0, beatsOf(o));
  const sungC = sungShare(c.sections, 0, beatsOf(c));
  const stems = o.stems && c.stems;
  const keysKnown = !!(o.key && c.key);
  const strained = Math.abs(Math.log(r)) > 0.13;
  const bolder = options.bold === "wild" ? 0.1 : 0;
  const kinds: [TransitionKind, number][] = [];
  if (stems) kinds.push(["drop", 0.35 - 0.5 * far + bolder]);
  kinds.push(["fade", 1.1 * far + (options.bold === "subtle" ? 0.2 : 0)]);
  if (stems && keysKnown && sungO > 0.35 && fit > 0.35 && far < 0.6) kinds.push(["swap", fit - 0.5 * far]);
  if (stems && keysKnown && sungC > 0.35 && fit > 0.15 && options.bold !== "subtle" && !strained) kinds.push(["tease", fit + 0.25 - 0.5 * far + bolder]);
  let kind: TransitionKind = kinds.reduce((top, next) => (next[1] > top[1] ? next : top))[0];
  if (tempo === 1) kind = "cut";
  const bars = (kind === "cut" ? 0 : kind === "swap" || kind === "drop" ? 4 : 8) as 0 | 4 | 8;
  const why = { swap: "its band under your singer", tease: "its singer over your band", drop: "in on the drop", fade: stems ? "a long blend" : "stems not split", cut: "too far apart in tempo" }[kind];
  const keyPart: Suggestion["key"] = related ? { relation: related.relation, from_camelot: related.from, to_camelot: related.to, move: related.move } : { relation: "unknown" };
  const change = Math.round((r - 1) * 1000) / 10;
  return {
    raw,
    suggestion: {
      track: c.track, track_hash: c.hash, score: round3(raw),
      parts: { tempo: round3(tempo), key: round3(key), energy: round3(energy), vocal: round3(vocal), artist },
      counting, shift_semitones: shift, tempo: { own_bpm: c.bpm, change_percent: change }, key: keyPart, energy: { delta: round3(delta) },
      vocal: { outgoing_sung: round3(so), incoming_sung: round3(si) },
      transition: { kind, bars, reason: reasonOf(kind, bars, why, keyPart, shift, change, counting, delta) },
    },
  };
}

/** Ranks candidates to follow the last of `current` (`automix::suggest`): skipped ones listed in input order, the rest best first. */
export function rank(current: readonly Facts[], candidates: readonly Facts[], options: RankOptions): Suggestions {
  const o = current[current.length - 1];
  if (!o) throw new SuggestError("no_outgoing", "Load a track to get suggestions.");
  const skipped: { track: TrackRef; code: "current" | "duplicate" | "stems_missing" }[] = [];
  const seen = new Set<string>();
  const scored: { suggestion: Omit<Suggestion, "rank">; raw: number; at: number }[] = [];
  candidates.forEach((c, at) => {
    if (current.some((one) => one.uid === c.uid || one.hash === c.hash)) skipped.push({ track: c.track, code: "current" });
    else if (seen.has(c.hash)) skipped.push({ track: c.track, code: "duplicate" });
    else if (options.requireStems && !c.stems) skipped.push({ track: c.track, code: "stems_missing" });
    else scored.push({ ...score(o, c, options, current), at });
    seen.add(c.hash);
  });
  scored.sort((a, b) => b.raw - a.raw || a.at - b.at);
  return {
    schema_version: 1, from: o.track, master_bpm: options.masterBpm ?? o.bpm,
    suggestions: scored.slice(0, options.limit).map((one, at) => ({ rank: at + 1, ...one.suggestion })), skipped,
  };
}

const hashOf = (track: LibraryTrack) => {
  const location = primaryLocation(track);
  return track.content_hash ?? hashHex(`${location.plugin_id}/${location.track_id}`);
};

/**
 * Suggestions from the library and analysis bridges: the outgoing track and every analysed candidate (a crate's, or the whole
 * library's) become automix facts and are ranked with `rank`. A preview needs both tracks analysed with stems and answers the
 * two-song preview arrangement.
 */
export class MockSuggest implements SuggestBridge {
  constructor(private readonly library: LibraryBridge, private readonly analysis: AnalysisBridge) {}

  private async facts(track: LibraryTrack): Promise<Facts | null> {
    if (track.meta.bpm === null || !track.analysis) return null;
    const hash = hashOf(track);
    const result = await this.analysis.result(hash);
    const { plugin_id, track_id } = primaryLocation(track);
    return {
      uid: track.uid, track: { plugin_id, track_id }, hash, title: track.meta.title, artist: track.meta.artist, bpm: track.meta.bpm, key: track.meta.key,
      energy: track.analysis.energy ?? 0.5, durationSeconds: (track.meta.duration_ms ?? 0) / 1000, sections: result?.sections ?? [], stems: track.flags.has_stems,
    };
  }

  private async candidates(crate: Uid | undefined): Promise<LibraryTrack[]> {
    const out: LibraryTrack[] = [];
    let cursor: string | undefined;
    do {
      const page = await this.library.tracksQuery({
        limit: 500, ...(crate ? { scope: { crate } } : {}), ...(cursor ? { cursor } : {}),
        filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: true }, { field: "bpm", op: "is_not_empty" }, { field: "missing", op: "is", value: false }] },
      });
      out.push(...page.tracks);
      cursor = page.next ?? undefined;
    } while (cursor && out.length < 20_000);
    return out;
  }

  private async outgoing(uid: Uid | undefined): Promise<{ track: LibraryTrack; facts: Facts }> {
    if (!uid) throw new SuggestError("no_outgoing", "Load a track to get suggestions.");
    const track = (await this.library.tracksGet([uid])).tracks[0];
    if (!track) throw new SuggestError("not_found", "The outgoing track is not in the library.");
    const facts = await this.facts(track);
    if (!facts) throw new SuggestError("not_analyzed", "Outgoing track has no analysis.");
    return { track, facts };
  }

  async suggest(request: SuggestRequest): Promise<Suggestions> {
    const { facts: o } = await this.outgoing(request.track);
    const pool = (await Promise.all((await this.candidates(request.crate)).map((track) => this.facts(track)))).filter((one): one is Facts => !!one);
    return rank([o], pool, {
      limit: request.limit ?? 10, direction: request.direction ?? "any", bold: request.bold ?? "club", maxShift: request.max_shift_semitones ?? 0, requireStems: request.require_stems ?? false,
    });
  }

  async preview(request: PreviewRequest): Promise<AutomixArrangement> {
    const [{ facts: from }, { facts: to }] = await Promise.all([this.outgoing(request.from), this.outgoing(request.to)]);
    if (!from.stems || !to.stems) throw new SuggestError("preview", `A preview needs stems for both tracks: split "${(from.stems ? to : from).title}" first.`);
    const chosen = score(from, to, { limit: 1, direction: "any", bold: "club", maxShift: 1, requireStems: true }, [from]).suggestion;
    const kind = request.kind ?? chosen.transition.kind;
    const blend = kind === "cut" ? 4 : kind === "swap" || kind === "drop" ? 16 : 32;
    const lead = (request.lead_bars ?? 8) * BPB;
    const tail = (request.tail_bars ?? 8) * BPB;
    const outLength = Math.floor(beatsOf(from) / BPB) * BPB;
    const stems = ["voice", "drums", "bass", "rest"] as const;
    const songs = [
      { id: "s1", track: from.track, track_hash: from.hash, model_id: STEM_MODEL, at_beat: 0, start_beat: Math.max(0, outLength - lead - blend), beats: lead + blend, counting: 1, shift_semitones: 0, locked: false, origin: "auto" as const },
      { id: "s2", track: to.track, track_hash: to.hash, model_id: STEM_MODEL, at_beat: lead, start_beat: 0, beats: blend + tail, counting: chosen.counting, shift_semitones: chosen.shift_semitones, locked: false, origin: "auto" as const },
    ];
    const lanes = songs.flatMap((song) => stems.map((stem) => ({ id: `${song.id}-${stem}`, song: song.id, stem })));
    return {
      schema_version: 1, id: "preview", revision: 1, seed: 0, preview: true, options: { vibe: "smooth", bold: "club", stay: "short", lead: true, max_decks: 2 }, beats_per_bar: BPB,
      tempo: [{ beat: 0, bpm: from.bpm }], total_beats: lead + blend + tail, songs, lanes,
      parts: lanes.map((lane, at) => {
        const song = songs[at < 4 ? 0 : 1]!;
        return { id: `p${at + 1}`, lane: lane.id, at_beat: song.at_beat, beats: song.beats, gain: 1, rise: at < 4 ? 0 : blend, fall: at < 4 ? blend : 0, muted: false, locked: false, origin: "auto" as const };
      }),
      transitions: [{ id: "t1", kind, from_song: "s1", to_song: "s2", at_beat: lead, beats: blend, locked: false, origin: "auto" }],
      scenes: [{ at_beat: 0, title: from.title, song: "s1" }, { at_beat: lead, title: to.title, song: "s2" }], excluded: [], diagnostics: [],
    };
  }

  async stopPreview(): Promise<void> {
    return undefined;
  }
}
