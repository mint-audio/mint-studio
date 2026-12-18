import { describe, expect, it } from "vitest";
import type { Section } from "../analysis";
import { MockAnalysis } from "./analysis";
import { MockLibrary } from "./library";
import { agree, bestShift, MockSuggest, rank, relation, type Facts, type RankOptions } from "./suggest";

const OPTIONS: RankOptions = { limit: 10, direction: "any", bold: "club", maxShift: 1, requireStems: false };
/** Twelve 16-bar sections: the whole of a six-minute track at 124 BPM. */
const sections = (sung: boolean): Section[] => Array.from({ length: 12 }, (_, at) => ({ start_beat: at * 64, beats: 64, kind: "chorus", energy: 0.8, has_voice: sung }));
let serial = 0;
const facts = (change: Partial<Facts> = {}): Facts => {
  serial += 1;
  const id = String(serial).padStart(4, "0");
  return {
    uid: `01JH0000000000000000${id}AA`, track: { plugin_id: "org.mint.source.local-files", track_id: `t${id}` }, hash: id.repeat(16), title: `Track ${id}`, artist: `Artist ${id}`,
    bpm: 124, key: { tonic: 9, mode: "minor" }, energy: 0.6, durationSeconds: 360, sections: sections(false), stems: true, ...change,
  };
};

describe("key arithmetic", () => {
  it("agrees fully on the same or relative key and not at all three fifths apart", () => {
    expect(agree({ tonic: 0, mode: "major" }, 0, { tonic: 9, mode: "minor" }, 0)).toBe(1);
    expect(agree({ tonic: 0, mode: "major" }, 0, { tonic: 7, mode: "major" }, 0)).toBeCloseTo(2 / 3);
    expect(agree({ tonic: 0, mode: "major" }, 0, { tonic: 9, mode: "major" }, 0)).toBe(0);
  });

  it("finds the smallest shift that fits, ties to the downward one", () => {
    expect(bestShift({ tonic: 9, mode: "minor" }, 0, { tonic: 10, mode: "minor" }, 2)).toEqual({ shift: -1, value: 1 - 0.06 });
    expect(bestShift({ tonic: 9, mode: "minor" }, 0, { tonic: 9, mode: "minor" }, 2).shift).toBe(0);
  });

  it("names Camelot relations with the short move", () => {
    expect(relation({ tonic: 9, mode: "minor" }, { tonic: 9, mode: "minor" })).toMatchObject({ relation: "same", from: "8A", to: "8A", move: 0 });
    expect(relation({ tonic: 9, mode: "minor" }, { tonic: 0, mode: "major" })).toMatchObject({ relation: "relative", to: "8B" });
    expect(relation({ tonic: 9, mode: "minor" }, { tonic: 4, mode: "minor" })).toMatchObject({ relation: "adjacent", to: "9A", move: 1 });
    expect(relation({ tonic: 9, mode: "minor" }, { tonic: 11, mode: "minor" })).toMatchObject({ relation: "energy_boost", to: "10A", move: 2 });
    expect(relation({ tonic: 9, mode: "minor" }, { tonic: 7, mode: "major" })).toMatchObject({ relation: "diagonal", to: "9B", move: 1 });
    expect(relation({ tonic: 9, mode: "minor" }, { tonic: 3, mode: "minor" })).toMatchObject({ relation: "far" });
  });
});

describe("ranking", () => {
  it("puts a same-key, same-tempo track above a clashing one and a far tempo last, cut", () => {
    const outgoing = facts();
    const twin = facts({ title: "Twin" });
    const clash = facts({ title: "Clash", key: { tonic: 3, mode: "major" } });
    const far = facts({ title: "Far", bpm: 174, key: null });
    const result = rank([outgoing], [far, clash, twin], OPTIONS);
    expect(result.suggestions.map((one) => one.track.track_id)).toEqual([twin.track.track_id, clash.track.track_id, far.track.track_id]);
    expect(result.suggestions[0]).toMatchObject({ rank: 1, score: 1, key: { relation: "same" }, tempo: { change_percent: 0 } });
    expect(result.suggestions[0]!.transition.reason).toBe("Drop over 4 bars: in on the drop; same key, same tempo, energy level.");
    const cut = result.suggestions[2]!;
    expect(cut.transition).toMatchObject({ kind: "cut", bars: 0 });
    expect(cut.transition.reason).toMatch(/^Cut on the downbeat: too far apart in tempo; key unknown, /);
    expect(result.suggestions.every((one) => one.transition.reason.length <= 120)).toBe(true);
  });

  it("counts a half-tempo track at half time and pitches within the allowed shift", () => {
    const outgoing = facts({ bpm: 128 });
    const half = facts({ bpm: 64, key: { tonic: 10, mode: "minor" } });
    const [one] = rank([outgoing], [half], OPTIONS).suggestions;
    expect(one).toMatchObject({ counting: 0.5, shift_semitones: -1, tempo: { own_bpm: 64, change_percent: 0 } });
    expect(one!.transition.reason).toContain("pitched \u22121");
    expect(one!.transition.reason).toContain("counted half-time");
    const [fixed] = rank([outgoing], [half], { ...OPTIONS, maxShift: 0 }).suggestions;
    expect(fixed!.shift_semitones).toBe(0);
    expect(fixed!.key).toMatchObject({ relation: "energy_boost", from_camelot: "8A", to_camelot: "3A", move: -5 });
    expect(fixed!.transition.reason).toContain("energy boost +7");
  });

  it("follows the energy direction: up prefers a lift, down a drop", () => {
    const outgoing = facts({ energy: 0.5 });
    const lift = facts({ energy: 0.65 });
    const calm = facts({ energy: 0.35 });
    expect(rank([outgoing], [calm, lift], { ...OPTIONS, direction: "up" }).suggestions[0]!.track).toEqual(lift.track);
    expect(rank([outgoing], [lift, calm], { ...OPTIONS, direction: "down" }).suggestions[0]!.track).toEqual(calm.track);
  });

  it("keeps two singers apart and suggests a swap under a sung outro", () => {
    const outgoing = facts({ sections: sections(true) });
    const sung = facts({ sections: sections(true) });
    const band = facts();
    const result = rank([outgoing], [sung, band], OPTIONS);
    expect(result.suggestions[0]!.track).toEqual(band.track);
    expect(result.suggestions.find((one) => one.track === sung.track)!.parts.vocal).toBeGreaterThan(0);
  });

  it("skips the outgoing track, duplicates and, when asked, tracks without stems, in input order", () => {
    const outgoing = facts();
    const copy = facts();
    const duplicate = { ...facts(), hash: copy.hash };
    const unsplit = facts({ stems: false });
    const result = rank([outgoing], [outgoing, copy, duplicate, unsplit], { ...OPTIONS, requireStems: true });
    expect(result.skipped).toEqual([
      { track: outgoing.track, code: "current" }, { track: duplicate.track, code: "duplicate" }, { track: unsplit.track, code: "stems_missing" },
    ]);
    expect(result.suggestions.map((one) => one.track)).toEqual([copy.track]);
    expect(rank([outgoing], [copy, unsplit], OPTIONS)).toEqual(rank([outgoing], [copy, unsplit], OPTIONS));
  });

  it("ranks the demo library for an outgoing track, best first, with readable reasons", async () => {
    const library = new MockLibrary({ latencyMs: 0, demo: true });
    const analysis = new MockAnalysis({ latencyMs: 0, library, demo: true });
    const suggest = new MockSuggest(library, analysis);
    const outgoing = (await library.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "has_stems", op: "is", value: true }, { field: "genre", op: "is", value: "House" }] } })).tracks[0]!;
    const result = await suggest.suggest({ track: outgoing.uid, limit: 10 });
    expect(result.suggestions).toHaveLength(10);
    expect(result.master_bpm).toBe(outgoing.meta.bpm);
    const scores = result.suggestions.map((one) => one.score);
    expect(scores).toEqual([...scores].sort((a, b) => b - a));
    expect(scores[0]).toBeGreaterThan(0.85);
    for (const one of result.suggestions) expect(one.transition.reason).toMatch(/^(Swap|Tease|Drop|Fade) over \d bars: .+; .+, .+, energy (level|up|down)\.$/);
    expect(result.skipped).toContainEqual({ track: result.from, code: "current" });
    const unanalysed = (await library.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: false }] } })).tracks[0]!;
    await expect(suggest.suggest({ track: unanalysed.uid })).rejects.toMatchObject({ code: "not_analyzed" });
    const preview = await suggest.preview({ from: outgoing.uid, to: (await library.tracksLookup({ content_hash: result.suggestions[0]!.track_hash })).uid });
    expect(preview).toMatchObject({ preview: true, songs: [{ id: "s1" }, { id: "s2" }], transitions: [{ from_song: "s1", to_song: "s2" }] });
  });
});
