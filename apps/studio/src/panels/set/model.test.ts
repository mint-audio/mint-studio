import { describe, expect, it } from "vitest";
import {
  barsAway, changeProblem, deleteSong, diagnosticsByItem, envelope, moveSong, nextTransition, packRows, playheadOf, readArrangement, reshapeChange, setTransitionKind, songNumbers, stayText, tempoAt, toggleSongLock, toggleTransitionLock, trimSong,
  upNext, withRefusal, type Arrangement, type Song,
} from "./model";
import type { AutomixArrangement } from "../../bridge/host";

const HASH = (n: number) => String(n).repeat(64).slice(0, 64);
const song = (n: number, at: number, beats: number): Song => ({
  id: `s${n}`, track: { plugin_id: "org.mint.source.local-files", track_id: `t${n}` }, track_hash: HASH(n), model_id: "htdemucs", at_beat: at, start_beat: 32, beats,
  counting: 1, shift_semitones: 0, locked: false, origin: "auto",
});

/** Three songs, 128 beats each, overlapping by 32 with a swap and a fade. */
function arrangement(): Arrangement {
  const songs = [song(1, 0, 128), song(2, 96, 128), song(3, 192, 128)];
  return {
    schema_version: 1, id: "test-set", revision: 1, seed: 7, options: { vibe: "build", bold: "club", stay: "medium", lead: true, max_decks: 2 }, beats_per_bar: 4,
    tempo: [{ beat: 0, bpm: 124 }, { beat: 96, bpm: 126, ramp_beats: 32 }], total_beats: 320, songs,
    lanes: songs.flatMap((one) => (["voice", "drums", "bass", "rest"] as const).map((stem) => ({ id: `${one.id}-${stem}`, song: one.id, stem }))),
    parts: songs.map((one) => ({ id: `${one.id}-drums-1`, lane: `${one.id}-drums`, at_beat: one.at_beat, beats: one.beats, gain: 1, rise: 16, fall: 16, muted: false, locked: false, origin: "auto" as const })),
    transitions: [
      { id: "t-s1-s2", kind: "swap", from_song: "s1", to_song: "s2", at_beat: 96, beats: 32, locked: false, origin: "auto" },
      { id: "t-s2-s3", kind: "fade", from_song: "s2", to_song: "s3", at_beat: 192, beats: 32, locked: false, origin: "auto" },
    ],
    scenes: songs.map((one) => ({ at_beat: one.at_beat, title: `Song ${one.id}`, song: one.id })), excluded: [],
    diagnostics: [{ code: "tempo_far", severity: "warning", message: "Far.", ref: "t-s2-s3" }],
  };
}

describe("set edits", () => {
  it("moves a song by whole bars, its parts, scene and incoming change with it, as a locked user revision", () => {
    const before = arrangement();
    const after = moveSong(before, "s2", 9, 2);
    expect(after.revision).toBe(2);
    expect(after.parent_revision).toBe(1);
    const moved = after.songs.find((one) => one.id === "s2")!;
    expect(moved).toMatchObject({ at_beat: 104, locked: true, origin: "user" });
    expect(after.parts.find((one) => one.id === "s2-drums-1")!.at_beat).toBe(104);
    expect(after.scenes.find((one) => one.song === "s2")!.at_beat).toBe(104);
    expect(after.transitions.find((one) => one.id === "t-s1-s2")!.at_beat).toBe(104);
    expect(before.songs[1]!.at_beat).toBe(96);
    expect(moveSong(before, "s2", 1, 2)).toBe(before);
    expect(moveSong(before, "s1", -40, 2)).toBe(before);
  });

  it("trims the end within the track and the start together with the track beat", () => {
    const before = arrangement();
    const shorter = trimSong(before, "s3", "end", -64, 2);
    expect(shorter.songs[2]!.beats).toBe(64);
    expect(shorter.parts.find((one) => one.id === "s3-drums-1")!.beats).toBe(64);
    expect(shorter.total_beats).toBe(256);
    expect(trimSong(before, "s3", "end", -1000, 2).songs[2]!.beats).toBe(4);
    expect(trimSong(before, "s3", "end", 400, 2, 200).songs[2]!.beats).toBe(168);
    const later = trimSong(before, "s2", "start", 16, 2).songs[1]!;
    expect(later).toMatchObject({ at_beat: 112, start_beat: 48, beats: 112, locked: true });
    expect(trimSong(before, "s2", "start", -100, 2).songs[1]!.start_beat).toBe(0);
  });

  it("deletes a song with its lanes, parts, changes and notes, and excludes its track", () => {
    const after = deleteSong(arrangement(), "s3", 2);
    expect(after.songs.map((one) => one.id)).toEqual(["s1", "s2"]);
    expect(after.lanes.some((one) => one.song === "s3")).toBe(false);
    expect(after.transitions.map((one) => one.id)).toEqual(["t-s1-s2"]);
    expect(after.diagnostics).toEqual([]);
    expect(after.excluded).toEqual([{ plugin_id: "org.mint.source.local-files", track_id: "t3" }]);
    expect(after.total_beats).toBe(224);
  });

  it("locking a change pins both songs; unlocking a song frees the changes it pinned", () => {
    const locked = toggleTransitionLock(arrangement(), "t-s1-s2", 2);
    expect(locked.transitions[0]!.locked).toBe(true);
    expect(locked.songs.filter((one) => one.locked).map((one) => one.id)).toEqual(["s1", "s2"]);
    const freed = toggleSongLock(locked, "s2", 3);
    expect(freed.songs[1]!.locked).toBe(false);
    expect(freed.transitions[0]!.locked).toBe(false);
    const kind = setTransitionKind(arrangement(), "t-s2-s3", "drop", 2);
    expect(kind.transitions[1]).toMatchObject({ kind: "drop", locked: true, origin: "user" });
  });
});

describe("set reading", () => {
  it("refuses an answer without the arrangement's lists", () => {
    expect(() => readArrangement({ id: "x", revision: 1, songs: [], transitions: [], total_beats: 4, diagnostics: [] } as AutomixArrangement)).toThrow(/without tempo/);
    expect(readArrangement(arrangement() as AutomixArrangement).id).toBe("test-set");
  });

  it("draws a part's gain as rise, hold and fall corners, shortened when they overlap", () => {
    const part = arrangement().parts[0]!;
    expect(envelope(part)).toEqual([[0, 0], [16, 1], [112, 1], [128, 0]]);
    expect(envelope({ ...part, beats: 16 })).toEqual([[0, 0], [8, 1], [8, 1], [16, 0]]);
  });

  it("follows the tempo map through a ramp", () => {
    const { tempo } = arrangement();
    expect(tempoAt(tempo, 50)).toBe(124);
    expect(tempoAt(tempo, 112)).toBe(125);
    expect(tempoAt(tempo, 200)).toBe(126);
  });

  it("places the playhead from a playing deck's track beat and counts down to the next change", () => {
    const set = arrangement();
    expect(playheadOf(set, [{ trackHash: HASH(2), playing: true, beat: 32 + 40 }])).toBe(136);
    expect(playheadOf(set, [{ trackHash: HASH(2), playing: false, beat: 72 }])).toBeNull();
    expect(playheadOf(set, [{ trackHash: HASH(9), playing: true, beat: 72 }])).toBeNull();
    const next = nextTransition(set, 136)!;
    expect(next.transition.id).toBe("t-s2-s3");
    expect(barsAway(next.beats, 4)).toBe(14);
    expect(barsAway(0.5, 4)).toBe(1);
    expect(upNext(set, 50, 3).map((one) => [one.song.id, one.transition?.kind, one.beats])).toEqual([["s2", "swap", 46], ["s3", "fade", 142]]);
  });

  it("packs songs into rows that never overlap", () => {
    expect(packRows(arrangement()).map((row) => row.map((one) => one.id))).toEqual([["s1", "s3"], ["s2"]]);
  });

  it("ties notes to the song or change they are about: by id, by a part's song, or by track", () => {
    const set = {
      ...arrangement(),
      diagnostics: [
        { code: "tempo_far", severity: "warning" as const, message: "Far.", ref: "t-s2-s3" },
        { code: "part_outside_song", severity: "error" as const, message: "Outside.", ref: "s3-drums-1" },
        { code: "grid_unreliable", severity: "info" as const, message: "Unsure grid.", track: { plugin_id: "org.mint.source.local-files", track_id: "t3" } },
        { code: "stems_missing", severity: "warning" as const, message: "Left out.", ref: "t9" },
      ],
    };
    const items = diagnosticsByItem(set);
    expect(items.get("t-s2-s3")!.map((one) => one.code)).toEqual(["tempo_far"]);
    expect(items.get("s3")!.map((one) => one.severity)).toEqual(["error", "info"]);
    expect([...items.keys()].sort()).toEqual(["s3", "t-s2-s3"]);
  });

  it("drops errors on a hand edit (compile checks again) and puts a refusal's errors back on the revision", () => {
    const refused = { code: "no_fit", severity: "error" as const, message: "Silence before s3.", ref: "s3" };
    const set = { ...arrangement(), diagnostics: [...arrangement().diagnostics, refused] };
    const moved = moveSong(set, "s3", 8, 2);
    expect(moved.diagnostics.map((one) => one.code)).toEqual(["tempo_far"]);
    const marked = withRefusal(moved, [refused, { code: "tempo_far", severity: "warning", message: "Again." }]);
    expect(marked.diagnostics.map((one) => one.code)).toEqual(["no_fit", "tempo_far"]);
    expect(marked.revision).toBe(2);
    expect(withRefusal(moved, [])).toBe(moved);
  });
  it("lengthens a change from where it starts, stretching the parts and tempo ramp inside it, as locked user items", () => {
    const after = reshapeChange(arrangement(), "t-s1-s2", 96, 160, 2);
    expect(after.transitions[0]).toMatchObject({ at_beat: 96, beats: 64, locked: true, origin: "user" });
    expect(after.songs[0]).toMatchObject({ at_beat: 0, beats: 160, locked: true, origin: "user" });
    expect(after.songs[1]).toMatchObject({ at_beat: 96, start_beat: 32, beats: 128, locked: true });
    expect(after.parts.find((one) => one.id === "s1-drums-1")).toMatchObject({ at_beat: 0, beats: 160, fall: 32, locked: true, origin: "user" });
    expect(after.parts.find((one) => one.id === "s2-drums-1")).toMatchObject({ at_beat: 96, beats: 128, rise: 32 });
    expect(after.parts.find((one) => one.id === "s3-drums-1")!.origin).toBe("auto");
    expect(after.tempo[1]).toEqual({ beat: 96, bpm: 126, ramp_beats: 64 });
  });

  it("moves a change by a bar without moving either song's music", () => {
    const after = reshapeChange(arrangement(), "t-s1-s2", 92, 124, 2);
    expect(after.transitions[0]).toMatchObject({ at_beat: 92, beats: 32 });
    expect(after.songs[0]!.beats).toBe(124);
    expect(after.songs[1]).toMatchObject({ at_beat: 92, start_beat: 28, beats: 132 });
    expect(after.parts.find((one) => one.id === "s2-drums-1")).toMatchObject({ at_beat: 92, beats: 132 });
    expect(after.scenes.find((one) => one.song === "s2")!.at_beat).toBe(92);
    expect(after.tempo[1]!.beat).toBe(92);
  });

  it("says why a change cannot be reshaped, and leaves the set as it is", () => {
    const before = arrangement();
    expect(changeProblem(before, "t-s1-s2", 96, 98)).toBe("A change lasts at least a bar");
    expect(changeProblem(before, "t-s2-s3", 120, 152)).toBe("The incoming song starts after that");
    const deep = { ...before, songs: before.songs.map((one) => (one.id === "s3" ? { ...one, start_beat: 200 } : one)) };
    expect(changeProblem(deep, "t-s2-s3", 120, 152)).toBe("It would run into the change before it");
    expect(changeProblem(before, "t-s1-s2", 96, 224)).toBe("The incoming song needs a bar after the change");
    expect(changeProblem(before, "t-s1-s2", 96, 160, 150)).toBe("The outgoing song ends before that");
    expect(changeProblem(before, "t-s1-s2", 96, 160)).toBeNull();
    expect(reshapeChange(before, "t-s1-s2", 96, 160, 2, 150)).toBe(before);
  });

  it("a cut given a length becomes a fade over it", () => {
    const base = arrangement();
    const cut: Arrangement = {
      ...base,
      songs: base.songs.map((one) => (one.id === "s1" ? { ...one, beats: 96 } : one)),
      parts: base.parts.map((one) => (one.id === "s1-drums-1" ? { ...one, beats: 96, fall: 0 } : one.id === "s2-drums-1" ? { ...one, rise: 0 } : one)),
      transitions: base.transitions.map((one) => (one.id === "t-s1-s2" ? { ...one, kind: "cut", beats: 0 } : one)),
    };
    const after = reshapeChange(cut, "t-s1-s2", 96, 128, 2);
    expect(after.transitions[0]).toMatchObject({ kind: "fade", beats: 32 });
    expect(after.parts.find((one) => one.id === "s1-drums-1")).toMatchObject({ beats: 128, fall: 32 });
    expect(after.parts.find((one) => one.id === "s2-drums-1")).toMatchObject({ at_beat: 96, rise: 32 });
  });

  it("numbers songs in the order they start, and says what each Time per song choice means in bars and seconds", () => {
    const later = song(1, 256, 128);
    const first = song(2, 0, 128);
    const arrangement = { songs: [later, first] } as unknown as Arrangement;
    expect([...songNumbers(arrangement)]).toEqual([["s2", 1], ["s1", 2]]);
    expect(stayText("short", 120)).toBe("About 8 bars of each song between changes (about 16 s at 120 BPM)");
    expect(stayText("medium", 120)).toBe("Up to 24 bars of each song between changes (up to 48 s at 120 BPM)");
    expect(stayText("long", 120)).toBe("Up to 88 bars of each song between changes (up to 2:56 at 120 BPM)");
    expect(stayText("medium", null)).toBe("Up to 24 bars of each song between changes");
  });
});
