import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ENGINE_FEATURES, EngineCommandError, type BeatGrid, type ClipRef, type DeckId, type EngineCommand, type EngineEvent, type EngineEventName, type EngineEventOf } from "./engine";
import { MockEngine } from "./mockEngine";

const RATE = 48000;
/** Frames per beat at 120 bpm. */
const BEAT = 24000;
const TRACK = { plugin_id: "org.mint.source.local-files", track_id: "generated-1" };
const STEMS = { track_hash: "a".repeat(64), model_id: "htdemucs" };
/** A fictional 120 bpm track: a beat every 0.5 s from 0 s, 400 beats, a downbeat every 4. */
const GRID: BeatGrid = { beats: Array.from({ length: 400 }, (_, at) => at * 0.5), bpm: 120, downbeat_index: 0, beats_per_bar: 4 };
const CLIP: ClipRef = { path: "clips/generated-loop.wav", bpm: 120, beats: 4 };

const schemas = (() => {
  const ajv = new Ajv2020({ strict: false, allErrors: true });
  addFormats(ajv);
  const folder = resolve(__dirname, "../../../../schemas");
  for (const file of readdirSync(folder).filter((name) => name.endsWith(".schema.json"))) ajv.addSchema(JSON.parse(readFileSync(resolve(folder, file), "utf8")));
  return ajv.getSchema("https://mint-studio.dev/schemas/engine-event.schema.json")!;
})();

let engine: MockEngine;
let events: EngineEvent[];

beforeEach(() => {
  vi.useFakeTimers({ now: 0 });
  engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
  events = [];
  engine.subscribe((message) => {
    if (message.kind === "event") events.push(message.event);
  });
  vi.advanceTimersByTime(0);
});

afterEach(() => {
  engine.dispose();
  vi.useRealTimers();
});

const send = (command: EngineCommand) => engine.send(command);
const advance = (ms: number) => vi.advanceTimersByTime(ms);
const all = <Name extends EngineEventName>(name: Name, where: (event: EngineEventOf<Name>) => boolean = () => true) =>
  events.filter((event): event is EngineEventOf<Name> => event.event === name).filter(where);
const last = <Name extends EngineEventName>(name: Name, where?: (event: EngineEventOf<Name>) => boolean) => all(name, where).at(-1);
const deckState = (deck: DeckId) => last("deck.state", (event) => event.deck === deck)!;
const pad = (row: number, column: number) => last("clip.state", (event) => event.row === row && event.column === column)!;
const refusal = async (command: EngineCommand) => {
  const error = await send(command).then(() => null, (failure: unknown) => failure);
  expect(error).toBeInstanceOf(EngineCommandError);
  return (error as EngineCommandError).code;
};

async function load(deck: DeckId, extra: Partial<Extract<EngineCommand, { cmd: "deck.load" }>> = {}) {
  await send({ cmd: "deck.load", deck, track: TRACK, stems: STEMS, beat_grid: GRID, ...extra });
  advance(1);
}

async function internalClock() {
  await send({ cmd: "clock.source", source: "internal" });
}


describe("MockEngine: track length", () => {
  it("lasts as long as the track's file when it knows it, otherwise to one beat past the grid", async () => {
    await load(1);
    expect(last("deck.loaded", (event) => event.deck === 1)!.duration_frames).toBe(Math.ceil((GRID.beats.at(-1)! + 0.5) * RATE));
    const known = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0, trackSeconds: (hash) => (hash === STEMS.track_hash ? 187.25 : null) });
    const seen: EngineEvent[] = [];
    known.subscribe((message) => { if (message.kind === "event") seen.push(message.event); });
    advance(0);
    await known.send({ cmd: "deck.load", deck: 2, track: TRACK, stems: STEMS, beat_grid: GRID });
    advance(1);
    const loaded = seen.find((event): event is EngineEventOf<"deck.loaded"> => event.event === "deck.loaded");
    expect(loaded!.duration_frames).toBe(Math.ceil(187.25 * RATE));
    known.dispose();
  });
});
describe("mock engine 1.2: handshake and output", () => {
  it("says hello as protocol 1.2 with every feature, four decks and an 8 × 8 grid", async () => {
    await send({ cmd: "hello", protocol: { major: 1, minor: 2 } });
    expect(last("hello")).toMatchObject({ protocol: { major: 1, minor: 2 }, features: ENGINE_FEATURES.filter((feature) => feature !== "calibrate"), decks: 4, grid: { rows: 8, columns: 8 } });
    expect(await refusal({ cmd: "hello", protocol: { major: 2, minor: 0 } })).toBe("version_mismatch");
  });

  it("runs without a device and keeps the clock going", async () => {
    await send({ cmd: "output.configure", mode: "none" });
    expect(last("output.state")).toMatchObject({ mode: "none", host: null, master: null, cue: null });
    await load(1);
    await send({ cmd: "deck.play", deck: 1 });
    advance(1000);
    expect(deckState(1).position_frame).toBeGreaterThan(RATE * 0.95);
    await send({ cmd: "output.configure", master: { device_id: "mock-out" } });
    expect(last("output.state")).toMatchObject({ mode: "shared", host: "wasapi" });
  });

  it("answers commands it does not implement with unsupported_command", async () => {
    expect(await refusal({ cmd: "deck.scratch", deck: 1, on: true })).toBe("unsupported_command");
    expect(await refusal({ cmd: "export.cancel", export_id: "x" })).toBe("unsupported_command");
    expect(last("error")).toMatchObject({ code: "unsupported_command" });
  });
});

describe("mock engine 1.2: master clock", () => {
  it("runs free at its tempo and taps a new one with a beat on the tap", async () => {
    await internalClock();
    advance(1000);
    expect(last("clock.state")!.beat).toBeCloseTo(2, 1);
    for (let tap = 0; tap < 4; tap += 1) {
      await send({ cmd: "clock.tap" });
      if (tap < 3) advance(400);
    }
    const clock = last("clock.state")!;
    expect(clock.bpm).toBe(150);
    expect(clock.beat % 1).toBeCloseTo(0, 6);
  });

  it("nudges the phase without a jump and refuses tempo changes while it follows a deck", async () => {
    expect(await refusal({ cmd: "clock.set_tempo", bpm: 128 })).toBe("invalid_value");
    expect(await refusal({ cmd: "clock.tap" })).toBe("invalid_value");
    await internalClock();
    await send({ cmd: "clock.set_tempo", bpm: 120 });
    const start = last("clock.state")!;
    await send({ cmd: "clock.nudge", beats: 0.5 });
    advance(20_000);
    const after = last("clock.state")!;
    expect(after.beat - start.beat).toBeCloseTo(40.5, 1);
    expect(after.epoch).toBe(start.epoch);
  });

  it("follows the master deck's tempo and phase, picks the deck playing longest and runs free when it stops", async () => {
    await load(1);
    await load(2);
    await send({ cmd: "deck.tempo", deck: 1, ratio: 1.05 });
    await send({ cmd: "deck.play", deck: 1 });
    advance(100);
    await send({ cmd: "deck.play", deck: 2 });
    advance(500);
    const clock = last("clock.state")!;
    expect(clock).toMatchObject({ master_deck: 1, pinned: false, source: "deck" });
    expect(clock.bpm).toBeCloseTo(126, 6);
    expect(clock.bar_beat).toBeCloseTo(deckState(1).beat! % 4, 1);
    expect(deckState(1).master).toBe(true);
    await send({ cmd: "deck.pause", deck: 1 });
    advance(50);
    expect(last("clock.state")!.master_deck).toBe(2);
    await send({ cmd: "deck.pause", deck: 2 });
    advance(50);
    expect(last("clock.state")!.master_deck).toBeNull();
    const free = last("clock.state")!.beat;
    advance(1000);
    expect(last("clock.state")!.beat - free).toBeCloseTo(2, 1);
  });

  it("pins a deck as master and refuses to pin a gridless one", async () => {
    await load(1);
    await send({ cmd: "deck.load", deck: 2, track: TRACK, stems: STEMS });
    advance(1);
    await send({ cmd: "clock.source", source: "deck", deck: 1 });
    expect(last("clock.state")).toMatchObject({ master_deck: 1, pinned: true });
    expect(await refusal({ cmd: "clock.source", source: "deck", deck: 2 })).toBe("invalid_value");
  });

  it("syncs a deck to the master clock's tempo", async () => {
    await internalClock();
    await send({ cmd: "clock.set_tempo", bpm: 132 });
    await load(1);
    await send({ cmd: "deck.sync", deck: 1, mode: "phase", to: "master" });
    expect(deckState(1)).toMatchObject({ sync: "phase", sync_locked: true });
    expect(deckState(1).bpm).toBeCloseTo(132, 6);
  });
});

describe("mock engine 1.2: pad grid", () => {
  beforeEach(async () => {
    await internalClock();
    await send({ cmd: "clock.set_tempo", bpm: 120 });
  });

  async function loadClip(row: 1 | 2 | 3, column: 1 | 2 | 3, mode: "loop" | "retrigger" | "oneshot" | "gate" = "loop", clip: ClipRef = CLIP) {
    await send({ cmd: "clip.load", row, column, clip, mode });
    advance(1);
  }

  it("queues a launch and starts it exactly on the bar line", async () => {
    await loadClip(1, 1);
    expect(pad(1, 1)).toMatchObject({ state: "loaded", seq: expect.any(Number) });
    advance(700);
    await send({ cmd: "clip.launch", row: 1, column: 1 });
    expect(pad(1, 1)).toMatchObject({ state: "queued", at_beat: 4 });
    advance(1200);
    expect(pad(1, 1).state).toBe("queued");
    advance(200);
    const playing = pad(1, 1);
    expect(playing).toMatchObject({ state: "playing", at_beat: null, position_beats: 0 });
    expect(playing.frame).toBe(4 * BEAT);
    advance(2000);
    const pass = all("clip.state", (event) => event.row === 1 && event.state === "playing");
    expect(pass.map((event) => event.frame)).toEqual([4 * BEAT, 8 * BEAT]);
  });

  it("keeps one pad per row: the queued pad replaces the playing one on the boundary", async () => {
    await loadClip(1, 1);
    await loadClip(1, 2);
    await send({ cmd: "clip.launch", row: 1, column: 1, quantize: "off" });
    advance(1);
    await send({ cmd: "clip.launch", row: 1, column: 2, quantize: "bar" });
    expect(pad(1, 1).state).toBe("playing");
    expect(pad(1, 2)).toMatchObject({ state: "queued", at_beat: 4 });
    advance(2100);
    expect(pad(1, 1)).toMatchObject({ state: "loaded", frame: 4 * BEAT });
    expect(pad(1, 2)).toMatchObject({ state: "playing", frame: 4 * BEAT });
  });

  it("plays oneshot once, restarts retrigger at the next boundary, and stops a gate on release", async () => {
    await loadClip(1, 1, "oneshot");
    await loadClip(2, 1, "retrigger");
    await loadClip(3, 1, "gate");
    await send({ cmd: "clip.launch", row: 1, column: 1, quantize: "off" });
    await send({ cmd: "clip.launch", row: 2, column: 1, quantize: "off" });
    await send({ cmd: "clip.launch", row: 3, column: 1, quantize: "off" });
    const started = pad(1, 1).frame;
    advance(1000);
    await send({ cmd: "clip.launch", row: 2, column: 1, quantize: "beat" });
    expect(pad(2, 1)).toMatchObject({ state: "playing", at_beat: 3 });
    await send({ cmd: "clip.launch", row: 3, column: 1, action: "release" });
    expect(pad(3, 1).state).toBe("loaded");
    advance(1100);
    expect(pad(1, 1)).toMatchObject({ state: "loaded", frame: started + 4 * BEAT });
    expect(all("clip.state", (event) => event.row === 2 && event.position_beats === 0).map((event) => event.frame)).toContain(3 * BEAT);
  });

  it("launches a column on one boundary and stops rows on the next", async () => {
    await loadClip(1, 3);
    await loadClip(2, 3);
    await send({ cmd: "column.launch", column: 3, quantize: "2bars" });
    expect([pad(1, 3).at_beat, pad(2, 3).at_beat]).toEqual([8, 8]);
    advance(4000);
    expect([pad(1, 3).state, pad(2, 3).state]).toEqual(["playing", "playing"]);
    await send({ cmd: "clip.stop", row: 1 });
    expect(pad(1, 3)).toMatchObject({ state: "stopping", at_beat: 12 });
    advance(2000);
    expect(pad(1, 3)).toMatchObject({ state: "loaded", frame: 12 * BEAT });
    await send({ cmd: "clip.stop", all: true, quantize: "off" });
    expect(pad(2, 3).state).toBe("loaded");
  });

  it("refuses empty, busy and over-budget pads with the pad in the error", async () => {
    expect(await refusal({ cmd: "clip.launch", row: 4, column: 4 })).toBe("pad_empty");
    expect(last("error")).toMatchObject({ row: 4, column: 4 });
    await loadClip(1, 1);
    await send({ cmd: "clip.launch", row: 1, column: 1, quantize: "off" });
    expect(await refusal({ cmd: "clip.load", row: 1, column: 1, clip: CLIP })).toBe("pad_busy");
    expect(await refusal({ cmd: "clip.load", row: 2, column: 2, clip: { ...CLIP, beats: 256, bpm: 60 } })).toBe("invalid_value");
    const long = { ...CLIP, beats: 240 };
    for (const column of [2, 3, 4, 5] as const) await send({ cmd: "clip.load", row: 2, column, clip: long });
    advance(1);
    expect(await refusal({ cmd: "clip.load", row: 2, column: 6, clip: long })).toBe("pad_memory");
  });

  it("reports a clip that cannot be read as io_error on its pad", async () => {
    engine.failNextClipLoad();
    await send({ cmd: "clip.load", row: 5, column: 5, clip: CLIP });
    advance(1);
    expect(last("error")).toMatchObject({ code: "io_error", row: 5, column: 5 });
  });

  it("mixes rows: gain, mute, filter and cue as controls, and row meters that follow them", async () => {
    await send({ cmd: "state.subscribe", id: "rows", paths: ["row.*.*", "grid.quantize"], rate_hz: 30 });
    await loadClip(1, 1);
    await send({ cmd: "clip.launch", row: 1, column: 1, quantize: "off" });
    advance(200);
    expect(last("meter")!.rows![0]!.peak[0]).toBeGreaterThan(0);
    await send({ cmd: "row.mute", row: 1, on: true });
    await send({ cmd: "row.gain", row: 1, gain: 0.5 });
    await send({ cmd: "row.filter", row: 1, value: -0.5 });
    await send({ cmd: "row.cue", row: 1, on: true });
    await send({ cmd: "grid.quantize", value: "beat" });
    advance(100);
    expect(last("meter")!.rows![0]!.peak[0]).toBe(0);
    const changed = all("control.changed", (event) => event.subscription === "rows" && !event.snapshot).flatMap((event) => event.changes);
    expect(changed).toEqual(expect.arrayContaining([
      { path: "row.1.mute", value: true }, { path: "row.1.gain", value: 0.5 }, { path: "row.1.filter", value: -0.5 }, { path: "row.1.cue", value: true },
      { path: "grid.quantize", value: "beat" },
    ]));
  });
});

describe("mock engine 1.2: clip capture", () => {
  it("captures the last whole bars before the playhead and loads them into the pad", async () => {
    await load(1);
    await send({ cmd: "deck.play", deck: 1 });
    advance(5300);
    await send({ cmd: "clip.capture", deck: 1, bars: 2, row: 2, column: 4, path: "captures/a.wav", stems: ["drums", "bass"] });
    advance(1);
    expect(last("clip.captured")).toMatchObject({
      deck: 1, row: 2, column: 4, stems: ["drums", "bass"], clip: { path: "captures/a.wav", bpm: 120, beats: 8 }, source_regions: [{ source_beat: 0, beats: 8 }],
      frames: 8 * BEAT,
    });
    expect(pad(2, 4)).toMatchObject({ state: "loaded", beats: 8, mode: "loop" });
  });

  it("captures one pass of an active loop, and refuses too few bars or a gridless deck", async () => {
    await load(1);
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 10 } });
    expect(await refusal({ cmd: "clip.capture", deck: 1, bars: 4, row: 1, column: 1, path: "c.wav" })).toBe("invalid_value");
    await send({ cmd: "deck.loop.set", deck: 1, beats: 2, start: { beat: 10 } });
    await send({ cmd: "clip.capture", deck: 1, bars: 16, row: 1, column: 1, path: "c.wav", launch: true });
    advance(1);
    expect(last("clip.captured")).toMatchObject({ source_regions: [{ source_beat: 10, beats: 2 }], clip: { beats: 2 } });
    expect(pad(1, 1).state).toBe("queued");
    await send({ cmd: "deck.load", deck: 2, track: TRACK, stems: STEMS });
    advance(1);
    expect(await refusal({ cmd: "clip.capture", deck: 2, bars: 1, row: 1, column: 2, path: "d.wav" })).toBe("invalid_value");
  });
});

describe("mock engine 1.2: deck performance", () => {
  it("beat-jumps on the first beat past the render-ahead horizon, keeping the phase", async () => {
    await load(1);
    await send({ cmd: "deck.play", deck: 1 });
    advance(1010);
    const before = deckState(1);
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 4 }, relative: true, quantize: true });
    advance(1000);
    const jump = all("deck.state", (event) => event.deck === 1 && event.epoch > before.epoch)[0]!;
    expect(jump.frame - before.frame).toBeGreaterThanOrEqual(4096 + 256);
    const startedAt = all("deck.state", (event) => event.deck === 1 && event.playing)[0]!.frame;
    expect((jump.frame - startedAt) % BEAT).toBe(0);
    expect(jump.beat).toBeCloseTo((jump.frame - startedAt) / BEAT + 4, 6);
  });

  it("adds a beat jump sent while an earlier one waits for its beat, and lets an absolute seek replace it", async () => {
    await load(1);
    await send({ cmd: "deck.play", deck: 1 });
    advance(1010);
    const before = deckState(1);
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 32 }, relative: true, quantize: true });
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 32 }, relative: true, quantize: true });
    advance(1000);
    const jump = all("deck.state", (event) => event.deck === 1 && event.epoch > before.epoch)[0]!;
    const startedAt = all("deck.state", (event) => event.deck === 1 && event.playing)[0]!.frame;
    expect(jump.beat).toBeCloseTo((jump.frame - startedAt) / BEAT + 64, 6);
    const now = deckState(1);
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 8 }, relative: true, quantize: true });
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 100 }, quantize: true });
    advance(1000);
    expect(all("deck.state", (event) => event.deck === 1 && event.epoch > now.epoch)[0]!.beat).toBeCloseTo(100, 6);
  });

  it("pauses a deck that plays to its end, so a quantized seek there lands at once", async () => {
    await send({ cmd: "deck.load", deck: 1, track: TRACK, stems: STEMS, beat_grid: { ...GRID, beats: GRID.beats.slice(0, 8) } });
    advance(1);
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 7 } });
    await send({ cmd: "deck.play", deck: 1 });
    advance(3000);
    expect(deckState(1).playing).toBe(false);
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 2 }, quantize: true });
    expect(deckState(1).beat).toBeCloseTo(2, 6);
  });

  it("keeps a deck's sync across a load, taking the leader's tempo, and turns it off for a track that cannot follow", async () => {
    await load(1);
    await send({ cmd: "deck.tempo", deck: 1, ratio: 1.05 });
    await load(2);
    await send({ cmd: "deck.sync", deck: 2, mode: "tempo", to: 1 });
    await load(2, { beat_grid: { ...GRID, bpm: 125, beats: GRID.beats.map((beat) => beat * 0.96) } });
    expect(deckState(2)).toMatchObject({ sync: "tempo" });
    expect(deckState(2).bpm).toBeCloseTo(126, 6);
    await load(2, { beat_grid: { ...GRID, bpm: 50, beats: GRID.beats.map((beat) => beat * 2.4) } });
    expect(deckState(2)).toMatchObject({ sync: "off" });
    await load(2);
    await send({ cmd: "deck.sync", deck: 2, mode: "tempo", to: 1 });
    await send({ cmd: "deck.load", deck: 2, track: TRACK, stems: STEMS });
    advance(1);
    expect(deckState(2)).toMatchObject({ sync: "off" });
  });

  it("attaches stems under a playing mix-only deck in place: same epoch, playhead and transport, the model named, no deck.ready", async () => {
    await send({ cmd: "deck.load", deck: 1, track: TRACK, mix: { path: "/music/generated.flac", track_hash: STEMS.track_hash }, beat_grid: GRID });
    advance(1);
    await send({ cmd: "deck.play", deck: 1 });
    advance(500);
    const before = deckState(1);
    const readies = all("deck.ready").length;
    await send({ cmd: "deck.load", deck: 1, track: TRACK, stems: STEMS, beat_grid: GRID });
    advance(1);
    expect(last("deck.loaded")).toMatchObject({ model_id: STEMS.model_id, epoch: before.epoch });
    expect(all("deck.ready")).toHaveLength(readies);
    const after = deckState(1);
    expect(after).toMatchObject({ playing: true, epoch: before.epoch });
    expect(after.frame).toBeGreaterThanOrEqual(before.frame);
    expect(await send({ cmd: "deck.stem.kill", deck: 1, stem: "drums", on: true })).toBeDefined();
  });

  it("snaps a quantized seek at once while paused", async () => {
    await load(1);
    await send({ cmd: "deck.quantize", deck: 1, on: true });
    await send({ cmd: "deck.seek", deck: 1, to: { ms: 2600 } });
    expect(deckState(1)).toMatchObject({ beat: 5, quantize: true });
  });

  it("starts a loop set before the first beat at beat 0, so it keeps its length", async () => {
    for (const quantize of [false, true]) {
      const late = { ...GRID, beats: GRID.beats.map((at) => at + 0.1) };
      await load(1, { beat_grid: late });
      await send({ cmd: "deck.quantize", deck: 1, on: quantize });
      await send({ cmd: "deck.loop.set", deck: 1, beats: 8 });
      expect(deckState(1).loop).toMatchObject({ active: true, start_beat: 0 });
      expect(deckState(1).loop!.end_beat).toBeCloseTo(8, 6);
    }
  });

  it("returns to the shadow position after a loop with slip on", async () => {
    await load(1);
    await send({ cmd: "deck.slip", deck: 1, on: true });
    await send({ cmd: "deck.play", deck: 1 });
    advance(1000);
    await send({ cmd: "deck.loop.set", deck: 1, beats: 1 });
    advance(2000);
    expect(deckState(1).slip?.shadow_beat).toBeCloseTo(6, 1);
    expect(deckState(1).beat!).toBeLessThan(3.01);
    await send({ cmd: "deck.loop.active", deck: 1, on: false });
    expect(deckState(1).beat).toBeCloseTo(6, 1);
    expect(deckState(1).slip).toEqual({ on: true, shadow_beat: null });
  });

  it("plays backwards in reverse, and censor returns to where the track would be", async () => {
    await load(1);
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 16 } });
    await send({ cmd: "deck.play", deck: 1 });
    await send({ cmd: "deck.reverse", deck: 1, on: true });
    advance(1000);
    expect(deckState(1)).toMatchObject({ reverse: true });
    expect(deckState(1).beat).toBeCloseTo(14, 1);
    await send({ cmd: "deck.reverse", deck: 1, on: false });
    await send({ cmd: "deck.censor", deck: 1, on: true });
    advance(1000);
    expect(deckState(1).beat).toBeCloseTo(12, 1);
    await send({ cmd: "deck.censor", deck: 1, on: false });
    expect(deckState(1).beat).toBeCloseTo(16, 1);
  });

  it("sets trim on load and by command", async () => {
    await load(1, { gain_db: -3.5 });
    expect(last("deck.loaded")).toMatchObject({ gain_db: -3.5 });
    await send({ cmd: "deck.trim", deck: 1, gain_db: 2 });
    expect(deckState(1).trim_db).toBe(2);
    expect(await refusal({ cmd: "deck.trim", deck: 1, gain_db: 30 })).toBe("invalid_value");
  });

  it("loads cues and saved loops, reports every change and recalls a saved loop", async () => {
    await load(1, { cue_point: { beat: 4 }, hot_cues: [{ index: 2, position: { ms: 3000 } }], saved_loops: [{ index: 1, start: { beat: 8 }, beats: 4 }] });
    const loaded = events.findIndex((event) => event.event === "deck.loaded");
    const cues = events.findIndex((event) => event.event === "deck.cues.changed");
    expect(cues).toBeGreaterThan(loaded);
    expect(last("deck.cues.changed")).toMatchObject({
      cue_point: { beat: 4, ms: 2000 }, hot_cues: [{ index: 2, beat: 6, ms: 3000 }], saved_loops: [{ index: 1, start_beat: 8, start_ms: 4000, beats: 4 }],
    });
    await send({ cmd: "deck.loop.saved.set", deck: 1, index: 3, loop: { start: { beat: 32 }, beats: 2 } });
    expect(last("deck.cues.changed")!.saved_loops.map((loop) => loop.index)).toEqual([1, 3]);
    await send({ cmd: "deck.loop.recall", deck: 1, index: 3 });
    expect(deckState(1)).toMatchObject({ beat: 32, loop: { active: true, start_beat: 32, end_beat: 34 } });
    expect(await refusal({ cmd: "deck.loop.recall", deck: 1, index: 5 })).toBe("invalid_value");
    expect(await refusal({ cmd: "deck.load", deck: 2, track: TRACK, stems: STEMS, beat_grid: GRID, hot_cues: [{ index: 1, position: { ms: 0 } }, { index: 1, position: { ms: 5 } }] })).toBe("invalid_value");
  });

  it("bends with the jog while playing and searches while paused", async () => {
    await load(1);
    await send({ cmd: "deck.jog", deck: 1, delta: 100 });
    expect(deckState(1).position_frame).toBe(RATE);
    await send({ cmd: "deck.play", deck: 1 });
    advance(1000);
    const plain = deckState(1).position_frame;
    await send({ cmd: "deck.jog", deck: 1, delta: 20, mode: "bend" });
    advance(1000);
    expect(deckState(1).position_frame - plain).toBeGreaterThan(RATE);
    expect(deckState(1).epoch).toBe(all("deck.state").at(-2)!.epoch);
  });
});

describe("mock engine 1.2: beat grids, gridless and mix decks", () => {
  it("edits the grid and reports the whole grid, renumbering where indices move", async () => {
    await load(1);
    await send({ cmd: "deck.beatgrid.shift", deck: 1, ms: 20 });
    expect(last("deck.beatgrid.changed")).toMatchObject({ reason: "shift", beat_grid: { bpm: 120, downbeat_index: 0 } });
    expect(last("deck.beatgrid.changed")!.renumbered).toBeUndefined();
    expect(last("deck.beatgrid.changed")!.beat_grid!.beats[1]).toBeCloseTo(0.52, 9);
    expect(await refusal({ cmd: "deck.beatgrid.shift", deck: 1, ms: -500 })).toBe("invalid_value");
    await send({ cmd: "deck.beatgrid.scale", deck: 1, factor: 2 });
    expect(last("deck.beatgrid.changed")).toMatchObject({ reason: "scale", renumbered: true, beat_grid: { bpm: 240 } });
    await send({ cmd: "deck.seek", deck: 1, to: { ms: 10_000 } });
    await send({ cmd: "deck.beatgrid.set_bpm", deck: 1, bpm: 125 });
    expect(last("deck.beatgrid.changed")).toMatchObject({ reason: "set_bpm", beat_grid: { bpm: 125 } });
    expect(deckState(1).bpm).toBeCloseTo(125, 6);
    expect(last("deck.cues.changed")).toBeDefined();
    await send({ cmd: "deck.beatgrid.reset", deck: 1 });
    expect(last("deck.beatgrid.changed")).toMatchObject({ reason: "reset", beat_grid: { bpm: 120, beats: GRID.beats } });
  });

  it("loads a gridless deck: null beats, beat refusals, and a grid from set_bpm that reset takes away", async () => {
    await send({ cmd: "deck.load", deck: 1, track: TRACK, stems: STEMS, hot_cues: [{ index: 1, position: { ms: 1500 } }] });
    advance(1);
    expect(last("deck.loaded")).toMatchObject({ bpm: null, beats_per_bar: null });
    expect(deckState(1)).toMatchObject({ beat: null, bar: null, step: null, bpm: null, loop: null, edit: null });
    expect(last("deck.cues.changed")!.hot_cues).toEqual([{ index: 1, beat: null, ms: 1500 }]);
    expect(await refusal({ cmd: "deck.loop.set", deck: 1, beats: 4 })).toBe("invalid_value");
    expect(await refusal({ cmd: "deck.seek", deck: 1, to: { beat: 4 } })).toBe("invalid_value");
    expect(await refusal({ cmd: "deck.beatgrid.reset", deck: 1 })).toBe("invalid_value");
    expect(await refusal({ cmd: "deck.sync", deck: 1, mode: "tempo" })).toBe("invalid_value");
    await send({ cmd: "deck.beatgrid.set_bpm", deck: 1, bpm: 100 });
    expect(last("deck.beatgrid.changed")).toMatchObject({ reason: "set_bpm", renumbered: true, beat_grid: { bpm: 100, beats_per_bar: 4 } });
    expect(deckState(1).bpm).toBe(100);
    await send({ cmd: "deck.beatgrid.reset", deck: 1 });
    expect(last("deck.beatgrid.changed")).toMatchObject({ reason: "reset", beat_grid: null });
  });

  it("loads the mix when stems are not split: no model, no stem commands, the meter under rest", async () => {
    await send({ cmd: "deck.load", deck: 1, track: TRACK, mix: { path: "/music/generated.flac", track_hash: STEMS.track_hash }, beat_grid: GRID });
    advance(1);
    expect(last("deck.loaded")).toMatchObject({ model_id: null, bpm: 120 });
    expect(await refusal({ cmd: "deck.stem.kill", deck: 1, stem: "drums", on: true })).toBe("stems_not_ready");
    await send({ cmd: "deck.play", deck: 1 });
    advance(200);
    const meter = last("meter")!.decks.find((one) => one.deck === 1)!;
    expect(meter.stems.drums[0]).toBe(0);
    expect(meter.stems.rest[0]).toBeGreaterThan(0);
  });

  it("plays an edit list: the position follows the regions and deck.state reports the timeline", async () => {
    await load(1);
    await send({ cmd: "deck.edit.set", deck: 1, regions: [{ source_beat: 8, beats: 4 }, { source_beat: 0, beats: 4 }] });
    expect(deckState(1)).toMatchObject({ beat: 0, edit: { region: 1, timeline_beat: 4, timeline_beats: 8 } });
    await send({ cmd: "deck.seek", deck: 1, to: { beat: 0 }, timeline: true });
    expect(deckState(1)).toMatchObject({ beat: 8, edit: { region: 0, timeline_beat: 0 } });
    await send({ cmd: "deck.play", deck: 1 });
    advance(2500);
    expect(deckState(1).beat).toBeCloseTo(1, 1);
    expect(deckState(1).edit).toMatchObject({ region: 1 });
    expect(deckState(1).edit!.timeline_beat).toBeCloseTo(5, 1);
    advance(2000);
    expect(deckState(1)).toMatchObject({ playing: false, beat: 4 });
    expect(await refusal({ cmd: "deck.edit.set", deck: 1, regions: [{ source_beat: 2, beats: 4 }] })).toBe("invalid_value");
    expect(await refusal({ cmd: "deck.beatgrid.set_bpm", deck: 1, bpm: 121 })).toBe("invalid_value");
  });
});

describe("mock engine 1.2: effects", () => {
  it("lists all eight units with parameter metadata", async () => {
    await send({ cmd: "fx.catalog.query" });
    const units = last("fx.catalog")!.units;
    expect(units.map((unit) => unit.id)).toEqual(["echo", "delay", "reverb", "flanger", "phaser", "bitcrush", "gate", "filter-sweep"]);
    expect(units.filter((unit) => unit.release).map((unit) => unit.id)).toEqual(["echo", "delay", "reverb"]);
    expect(units[0]!.params[0]).toMatchObject({ name: "Time", unit: "beats", scale: "steps", steps: [0.125, 0.25, 0.5, 0.75, 1, 2], beat_synced: true });
  });

  it("changes the deck and master meters when a slot is on", async () => {
    await load(1);
    await send({ cmd: "deck.play", deck: 1 });
    const peaks = () => all("meter").slice(-30).map((meter) => meter.decks[0]!.peak[0]);
    advance(1000);
    const dry = peaks();
    await send({ cmd: "deck.fx.unit", deck: 1, slot: 1, unit: "gate" });
    await send({ cmd: "deck.fx.on", deck: 1, slot: 1, on: true });
    await send({ cmd: "deck.fx.mix", deck: 1, slot: 1, mix: 1 });
    await send({ cmd: "deck.fx.param", deck: 1, slot: 1, param: 1, value: 0.9 });
    advance(1000);
    expect(peaks().filter((peak) => peak === 0).length).toBeGreaterThan(dry.filter((peak) => peak === 0).length);
    expect(await refusal({ cmd: "deck.fx.unit", deck: 1, slot: 2, unit: "wah" })).toBe("invalid_value");
    await send({ cmd: "fx.master.unit", slot: 1, unit: "reverb" });
    await send({ cmd: "fx.master.on", slot: 1, on: true });
    await send({ cmd: "fx.master.mix", slot: 1, mix: 1 });
    await send({ cmd: "state.subscribe", id: "fx", paths: ["fx.master.1.*", "deck.1.fx.1.on"], rate_hz: 30 });
    expect(last("control.changed")).toMatchObject({ subscription: "fx", snapshot: true });
    expect(last("control.changed")!.changes).toEqual(expect.arrayContaining([{ path: "fx.master.1.on", value: true }, { path: "fx.master.1.mix", value: 1 }]));
  });

  it("echoes out: the deck pauses on its next beat and the tail fades on the meter", async () => {
    await load(1);
    await send({ cmd: "deck.fx.unit", deck: 1, slot: 2, unit: "echo" });
    expect(await refusal({ cmd: "deck.fx.release", deck: 1, slot: 2 })).toBe("invalid_value");
    await send({ cmd: "deck.fx.on", deck: 1, slot: 2, on: true });
    await send({ cmd: "deck.play", deck: 1 });
    advance(1210);
    await send({ cmd: "deck.fx.release", deck: 1, slot: 2 });
    const asked = deckState(1).frame;
    advance(400);
    const paused = all("deck.state", (event) => event.deck === 1 && !event.playing && event.frame > asked)[0]!;
    const startedAt = all("deck.state", (event) => event.deck === 1 && event.playing)[0]!.frame;
    expect(paused.frame - startedAt).toBe(3 * BEAT);
    const tail = () => last("meter")!.decks.find((one) => one.deck === 1)?.peak[0] ?? 0;
    const early = tail();
    advance(1000);
    expect(early).toBeGreaterThan(0);
    expect(tail()).toBeLessThan(early);
  });
});

describe("mock engine 1.2: scheduling and controls", () => {
  it("fires a command scheduled on the clock on its beat and withdraws a tagged one, whose send rejects as cancelled", async () => {
    await internalClock();
    await load(1);
    const play = send({ cmd: "deck.play", deck: 1, at: { clock: { beat: 8 } } });
    const tagged = send({ cmd: "deck.trim", deck: 1, gain_db: -6, at: { frame: 12 * BEAT }, tag: "drop" });
    advance(5000);
    expect(await play).toBe(8 * BEAT);
    await send({ cmd: "schedule.cancel", match: { tag: "drop" } });
    expect(last("schedule.cancelled")).toMatchObject({ tag: "drop" });
    await expect(tagged).rejects.toMatchObject({ code: "cancelled" });
    advance(2000);
    expect(deckState(1).trim_db).toBe(0);
    expect(await refusal({ cmd: "deck.seek", deck: 1, to: { beat: 0 }, at: { frame: 0 } })).toBe("unsupported_command");
    expect(await refusal({ cmd: "deck.trim", deck: 1, gain_db: 0, tag: "x" })).toBe("invalid_value");
  });

  it("writes and refuses controls by path", async () => {
    await load(1);
    await send({ cmd: "control.set", path: "deck.1.trim", value: -2 });
    expect(deckState(1).trim_db).toBe(-2);
    await send({ cmd: "control.set", path: "clip.1.1.launch", value: true }).catch(() => undefined);
    expect(last("error")).toMatchObject({ code: "pad_empty", row: 1, column: 1 });
    expect(await refusal({ cmd: "control.set", path: "deck.1.loaded", value: true })).toBe("control_read_only");
    expect(await refusal({ cmd: "control.set", path: "deck.1.warp", value: 1 })).toBe("unknown_control");
  });

  it("emits only events the engine-event schema accepts", async () => {
    await internalClock();
    await send({ cmd: "clock.set_tempo", bpm: 124 });
    await load(1, { cue_point: { beat: 4 }, hot_cues: [{ index: 3, position: { beat: 8 } }], saved_loops: [{ index: 2, start: { beat: 16 }, beats: 4 }] });
    await send({ cmd: "deck.load", deck: 2, track: TRACK, stems: STEMS });
    advance(1);
    await send({ cmd: "deck.play", deck: 1 });
    await send({ cmd: "deck.play", deck: 2 });
    await send({ cmd: "deck.slip", deck: 1, on: true });
    await send({ cmd: "deck.loop.roll", deck: 1, beats: 0.5, on: true });
    advance(600);
    await send({ cmd: "deck.loop.roll", deck: 1, beats: 0.5, on: false });
    await send({ cmd: "deck.edit.set", deck: 1, regions: [{ source_beat: 0, beats: 8 }, { source_beat: 0, beats: 8 }] });
    await send({ cmd: "clip.load", row: 1, column: 1, clip: CLIP, mode: "gate" });
    advance(1);
    await send({ cmd: "clip.launch", row: 1, column: 1 });
    await send({ cmd: "deck.fx.unit", deck: 1, slot: 1, unit: "delay" });
    await send({ cmd: "fx.catalog.query" });
    await send({ cmd: "deck.beatgrid.shift", deck: 1, ms: 10 });
    advance(3000);
    await send({ cmd: "clip.capture", deck: 1, bars: 1, row: 2, column: 2, path: "cap.wav" });
    await send({ cmd: "output.configure", mode: "none" });
    await refusal({ cmd: "clip.launch", row: 8, column: 8 });
    advance(1000);
    expect(events.length).toBeGreaterThan(100);
    for (const event of events) {
      const ok = schemas(event);
      expect(ok, `${JSON.stringify(event)}: ${JSON.stringify(schemas.errors)}`).toBe(true);
    }
  });
});
