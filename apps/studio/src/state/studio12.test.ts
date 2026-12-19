import { describe, expect, it } from "vitest";
import type { EngineBridge, EngineCommand, EngineEvent, EngineFeature, EngineMessage } from "../bridge/engine";
import { analysisResultOf, demoCatalog } from "../bridge/mock/catalog";
import { MockAnalysis } from "../bridge/mock/analysis";
import { MockLibrary } from "../bridge/mock/library";
import { MockHost } from "../bridge/mockHost";
import { padKey } from "./pads";
import { applyEngineEvent, initialState, Studio } from "./studio";

const base = { v: 1, frame: 0 } as const;
const LOCAL = "org.mint.source.local-files";
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** An engine that acknowledges everything and lets the test speak for it. */
class ScriptedEngine implements EngineBridge {
  readonly label = "Scripted engine";
  readonly sent: EngineCommand[] = [];
  private readonly listeners = new Set<(message: EngineMessage) => void>();

  constructor(private readonly features: readonly EngineFeature[]) {}

  subscribe(listener: (message: EngineMessage) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  async send(command: EngineCommand): Promise<number> {
    this.sent.push(command);
    if (command.cmd === "hello") this.emit({ ...base, event: "hello", engine_version: "test", protocol: { major: 1, minor: 2 }, sample_rate: 48000, features: this.features });
    if (command.cmd === "deck.load") {
      this.emit({ ...base, event: "deck.loaded", seq: 1, deck: command.deck, track_hash: command.stems!.track_hash, model_id: command.stems!.model_id, duration_frames: 48000 * 120, sample_rate: 48000, bpm: 120, beats_per_bar: 4, epoch: 1, load_ms: 1 });
      this.emit({ ...base, event: "deck.ready", seq: 1, deck: command.deck, epoch: 1, start_frame: 0, ahead_frames: 0, prime_ms: 1 });
    }
    return 0;
  }

  reconnect(): void {
    this.connect();
  }

  connect(): void {
    for (const listener of this.listeners) listener({ kind: "connection", state: "connected" });
  }

  emit(event: EngineEvent): void {
    for (const listener of this.listeners) listener({ kind: "event", event });
  }
}

const deckState = (playing: boolean, position: number) => ({
  ...base, event: "deck.state" as const, deck: 1 as const, epoch: 1, loaded: true, playing, position_frame: position, beat: 0, bar: 1, step: 1, bpm: 120, tempo_ratio: 1,
  pitch_semitones: 0, keylock: false, sync: "off" as const, sync_locked: false, loop: null,
});

async function rig(features: readonly EngineFeature[] = ["clock", "pad_grid", "fx_catalog", "trim", "saved_loops", "beatgrid_edit"]) {
  const engine = new ScriptedEngine(features);
  const host = new MockHost({ latencyMs: 0, splitMs: 0 });
  const library = new MockLibrary({ latencyMs: 0 });
  const analysis = new MockAnalysis({ latencyMs: 0 });
  let now = 0;
  const studio = new Studio({ engine, host, library, analysis, clock: () => now, now: () => Date.UTC(2026, 0, 2) });
  studio.start();
  engine.connect();
  await wait(5);
  const { tracks } = await host.search(LOCAL, "");
  await studio.loadTrack(1, LOCAL, tracks[0]!);
  await wait(5);
  return { engine, library, analysis, studio, advance: (ms: number) => { now += ms; } };
}

describe("engine protocol 1.2 state", () => {
  it("reads features, the clock, pads, effects and an output with no device", () => {
    let state = applyEngineEvent(initialState(), { ...base, event: "hello", engine_version: "x", protocol: { major: 1, minor: 2 }, sample_rate: 48000, features: ["clock"] });
    expect(state.features).toEqual(["clock"]);
    state = applyEngineEvent(state, { ...base, event: "clock.state", bpm: 124, beat: 8.5, bar: 3, bar_beat: 1, beats_per_bar: 4, source: "deck", master_deck: 2, pinned: true, epoch: 1 });
    expect(state.clock).toMatchObject({ bpm: 124, masterDeck: 2, pinned: true, barBeat: 1 });
    state = applyEngineEvent(state, { ...base, event: "clip.state", row: 2, column: 3, state: "queued", mode: "loop", beats: 8, follow_tempo: true, at_beat: 12, position_beats: null });
    expect(state.pads[padKey(2, 3)]).toMatchObject({ state: "queued", atBeat: 12, pending: false });
    state = applyEngineEvent(state, { ...base, event: "fx.catalog", units: [{ id: "echo", name: "Echo", release: true, params: [] }] });
    expect(state.fx.catalog?.map((unit) => unit.id)).toEqual(["echo"]);
    state = applyEngineEvent(state, {
      ...base, event: "output.state", host: null, mode: "none", master: null, cue: null, sample_rate: 48000, requested_frames: 256, granted_frames: 256,
      reported_latency_ms: 0, measured_round_trip_ms: null, render_ahead_frames: 0, load_lead_ms: null,
    });
    expect(state.outputAvailable).toBe(false);
    expect(state.output).toMatchObject({ host: null, device: null, mode: "none" });
  });

  it("subscribes to the 1.2 controls and asks for the effects catalog only from a 1.2 engine", async () => {
    const { engine } = await rig();
    expect(engine.sent.filter((one) => one.cmd === "state.subscribe").map((one) => (one as { id: string }).id)).toEqual(["ui", "ui-12"]);
    expect(engine.sent.some((one) => one.cmd === "fx.catalog.query")).toBe(true);
    const old = await rig([]);
    expect(old.engine.sent.filter((one) => one.cmd === "state.subscribe")).toHaveLength(1);
  });

  it("adds a loaded track to the library and saves the deck's cues there when the engine reports them", async () => {
    const { engine, library, studio } = await rig();
    const uid = studio.state.get().decks[1].trackUid!;
    expect(uid).toMatch(/^[0-9A-Z]{26}$/);
    engine.emit({ ...base, event: "deck.cues.changed", deck: 1, cue_point: { beat: 0, ms: 0 }, hot_cues: [{ index: 3, beat: 4, ms: 2000 }], saved_loops: [] });
    await wait(5);
    expect(studio.state.get().decks[1].cues).toEqual({ 3: 2 });
    expect((await library.cuesGet(uid)).cues).toMatchObject([{ kind: "hot", index: 3, position_ms: 2000 }]);
    const reloaded = await library.cuesForDeck(uid);
    expect(reloaded.hot_cues).toEqual([{ index: 3, position: { ms: 2000 } }]);
  });

  it("saves an edited grid, and says so when the track's grid is locked", async () => {
    const { engine, library, studio } = await rig();
    const uid = studio.state.get().decks[1].trackUid!;
    const grid = { beats: [0, 0.5, 1, 1.5], bpm: 120, downbeat_index: 0, beats_per_bar: 4 };
    engine.emit({ ...base, event: "deck.beatgrid.changed", deck: 1, reason: "shift", beat_grid: grid });
    await wait(5);
    expect(await library.gridGet(uid)).toMatchObject({ origin: "user", bpm: 120 });
    await library.gridLock({ track: uid, locked: true });
    engine.emit({ ...base, event: "deck.beatgrid.changed", deck: 1, reason: "shift", beat_grid: { ...grid, beats: [0.01, 0.51, 1.01, 1.51] } });
    await wait(5);
    expect(studio.state.get().notice?.message).toMatch(/^Grid is locked/);
  });

  it("drops the stored override when a change brings the deck back to the analysis grid, so it no longer reads edited", async () => {
    const { engine, library, analysis, studio } = await rig();
    const uid = studio.state.get().decks[1].trackUid!;
    const hash = studio.state.get().decks[1].transport.trackHash!;
    analysis.putResult({ ...analysisResultOf(demoCatalog()[0]!, "2026-01-02T00:00:00Z"), track_hash: hash });
    const analysed = (await analysis.result(hash))!.grid!;
    const back = { beats: analysed.beats, bpm: 120, downbeat_index: analysed.downbeat_index, beats_per_bar: analysed.beats_per_bar };
    engine.emit({ ...base, event: "deck.beatgrid.changed", deck: 1, reason: "shift", beat_grid: { ...back, beats: back.beats.map((beat) => beat + 0.01) } });
    await wait(5);
    expect(await library.gridGet(uid)).not.toBeNull();
    engine.emit({ ...base, event: "deck.beatgrid.changed", deck: 1, reason: "shift", beat_grid: back });
    await wait(5);
    expect(await library.gridGet(uid)).toBeNull();
  });

  it("records a play in the history with the time the deck was heard", async () => {
    const { engine, library, studio, advance } = await rig();
    engine.emit(deckState(true, 0));
    for (let at = 1; at <= 40; at += 1) {
      advance(1000);
      engine.emit(deckState(true, at * 48000));
    }
    await studio.eject(1);
    await wait(5);
    const [current] = (await library.historySessions({ limit: 1 })).sessions;
    const session = await library.historyGet(current!.uid);
    expect(session.plays).toMatchObject([{ deck: 1, played_ms: 40_000, counted: true }]);
  });

  it("remembers the effect unit of a slot from the acknowledged command", async () => {
    const { studio } = await rig();
    await studio.command({ cmd: "deck.fx.unit", deck: 1, slot: 2, unit: "echo", stems: ["voice"] });
    await studio.command({ cmd: "fx.master.unit", slot: 1, unit: "reverb" });
    expect(studio.state.get().fx.decks[1][2]).toEqual({ unit: "echo", stems: ["voice"] });
    expect(studio.state.get().fx.master[1]).toEqual({ unit: "reverb" });
  });
});
