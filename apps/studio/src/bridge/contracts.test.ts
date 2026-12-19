import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { REGISTRY } from "../commands/registry";
import type { AnalysisEvent, AnalysisResult } from "./analysis";
import type { ControlRequest, ControlResponse } from "./control";
import type { ClipRef, EngineCommand, EngineEvent, EngineMessage } from "./engine";
import type { LibraryEvent, LibraryQuery, LibraryTrack } from "./library";
import { MockEngine } from "./mockEngine";
import { MockHost } from "./mockHost";
import type { ProvisionEvent, SetupPlan } from "./setup";
import type { Suggestions } from "./suggest";

const SCHEMAS = resolve(__dirname, "../../../../schemas");
const BASE = "https://mint-studio.dev/schemas/";

/** Every contract schema, so cross-schema `$ref`s resolve. */
function contracts() {
  const ajv = new Ajv2020({ strict: false, allErrors: true });
  addFormats(ajv);
  for (const file of readdirSync(SCHEMAS).filter((name) => name.endsWith(".schema.json"))) {
    ajv.addSchema(JSON.parse(readFileSync(resolve(SCHEMAS, file), "utf8")));
  }
  return (name: string) => {
    const validate = ajv.getSchema(`${BASE}${name}.schema.json`);
    if (!validate) throw new Error(`No schema ${name}`);
    return (value: unknown) => {
      const ok = validate(value) as boolean;
      return { ok, errors: JSON.stringify(validate.errors) };
    };
  };
}

const schema = contracts();
const wire = (cmd: EngineCommand, seq: number) => ({ v: 1, seq, client: "ui", ...cmd });
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
const clip: ClipRef = { path: "clips/generated-loop.wav", bpm: 124, beats: 16, start_ms: 0, gain_db: -3 };

/** One sample of every command 1.2 adds (docs/engine-protocol.md, Commands), as the UI types them. */
const COMMANDS_12: readonly EngineCommand[] = [
  { cmd: "hello", protocol: { major: 1, minor: 2 } },
  { cmd: "output.configure", mode: "none" },
  { cmd: "deck.load", deck: 3, track: { plugin_id: "org.mint.source.local-files", track_id: "a.flac" }, mix: { path: "/music/a.flac", track_hash: "a".repeat(64) } },
  {
    cmd: "deck.load", deck: 4, track: { plugin_id: "org.mint.source.local-files", track_id: "b.flac" }, stems: { track_hash: "b".repeat(64), model_id: "htdemucs" },
    beat_grid: { beats: [0.5, 1, 1.5, 2], bpm: 120, downbeat_index: 0, beats_per_bar: 4 }, gain_db: -2.5, cue_point: { ms: 500 },
    hot_cues: [{ index: 1, position: { ms: 1000 } }], saved_loops: [{ index: 1, start: { beat: 0 }, beats: 4 }],
    edit: [{ source_beat: 0, beats: 4 }],
  },
  { cmd: "deck.load", deck: 1, track: { plugin_id: "org.mint.source.local-files", track_id: "c.flac" }, stems: { track_hash: "c".repeat(64), model_id: "htdemucs" } },
  { cmd: "deck.seek", deck: 1, to: { beat: 4 }, relative: true, quantize: true },
  { cmd: "deck.seek", deck: 1, to: { beat: 8 }, timeline: true },
  { cmd: "deck.jog", deck: 1, delta: 0.2, mode: "bend" },
  { cmd: "deck.tempo", deck: 1, bpm: 126, ramp: { beats: 8 } },
  { cmd: "deck.sync", deck: 2, mode: "phase", to: "master" },
  { cmd: "deck.beatgrid.shift", deck: 1, ms: -10 },
  { cmd: "deck.beatgrid.set_bpm", deck: 1, bpm: 128 },
  { cmd: "deck.beatgrid.set_downbeat", deck: 1 },
  { cmd: "deck.beatgrid.tap", deck: 1 },
  { cmd: "deck.beatgrid.scale", deck: 1, factor: 2 },
  { cmd: "deck.beatgrid.reset", deck: 1 },
  { cmd: "deck.loop.saved.set", deck: 1, index: 2, loop: { start: { beat: 16 }, beats: 8 } },
  { cmd: "deck.loop.saved.set", deck: 1, index: 2, loop: null },
  { cmd: "deck.loop.recall", deck: 1, index: 2 },
  { cmd: "deck.fx.unit", deck: 1, slot: 1, unit: "echo", stems: ["voice"] },
  { cmd: "deck.fx.unit", deck: 1, slot: 2, unit: null },
  { cmd: "deck.fx.on", deck: 1, slot: 1, on: true },
  { cmd: "deck.fx.mix", deck: 1, slot: 1, mix: 0.4 },
  { cmd: "deck.fx.param", deck: 1, slot: 1, param: 1, value: 0.25 },
  { cmd: "deck.fx.release", deck: 1, slot: 1 },
  { cmd: "deck.quantize", deck: 1, on: true },
  { cmd: "deck.slip", deck: 1, on: true },
  { cmd: "deck.reverse", deck: 1, on: true },
  { cmd: "deck.censor", deck: 1, on: false },
  { cmd: "deck.trim", deck: 1, gain_db: 3 },
  { cmd: "deck.edit.set", deck: 1, regions: [{ source_beat: 0, beats: 16 }, { source_beat: 32, beats: 16 }] },
  { cmd: "deck.edit.set", deck: 1, regions: null },
  { cmd: "fx.catalog.query" },
  { cmd: "fx.master.unit", slot: 1, unit: "reverb" },
  { cmd: "fx.master.on", slot: 2, on: true },
  { cmd: "fx.master.mix", slot: 1, mix: 0.3 },
  { cmd: "fx.master.param", slot: 1, param: 1, value: 0.6 },
  { cmd: "clock.set_tempo", bpm: 124, ramp: { beats: 16 } },
  { cmd: "clock.set_tempo", beats_per_bar: 3 },
  { cmd: "clock.tap" },
  { cmd: "clock.nudge", beats: -0.25 },
  { cmd: "clock.source", source: "internal" },
  { cmd: "clock.source", source: "deck", deck: 2 },
  { cmd: "clip.load", row: 1, column: 1, clip, mode: "loop", follow_tempo: true },
  { cmd: "clip.unload", row: 1, column: 1 },
  { cmd: "clip.launch", row: 1, column: 1, quantize: "bar" },
  { cmd: "clip.launch", row: 2, column: 3, action: "release" },
  { cmd: "clip.stop", row: 1, quantize: "beat" },
  { cmd: "clip.stop", all: true },
  { cmd: "column.launch", column: 4 },
  { cmd: "grid.quantize", value: "4bars" },
  { cmd: "row.gain", row: 1, gain: 1.2 },
  { cmd: "row.mute", row: 1, on: true },
  { cmd: "row.filter", row: 1, value: -0.5 },
  { cmd: "row.cue", row: 1, on: true },
  { cmd: "clip.capture", deck: 1, bars: 4, row: 8, column: 8, path: "clips/.incoming/x.wav", stems: ["drums"], mode: "loop", launch: true },
  { cmd: "deck.play", deck: 1, at: { deck: 2, timeline_beat: 64 }, tag: "set" },
];

const base = { v: 1, frame: 96000 } as const;

/** One sample of every event 1.2 adds or changes, as the UI types them. */
const EVENTS_12: readonly EngineEvent[] = [
  {
    ...base, event: "hello", engine_version: "0.3.0", protocol: { major: 1, minor: 2 }, sample_rate: 48000,
    features: ["clock", "pad_grid", "clip_capture", "edit_list", "quantized_seek", "slip", "reverse", "saved_loops", "beatgrid_edit", "trim", "jog_bend", "fx_catalog", "fx_master", "fx_release", "output_none", "gridless", "mix_load"],
    decks: 4, grid: { rows: 8, columns: 8 },
  },
  {
    ...base, event: "output.state", host: null, mode: "none", master: null, cue: null, sample_rate: 48000, requested_frames: 256, granted_frames: 256,
    reported_latency_ms: 0, measured_round_trip_ms: null, render_ahead_frames: 0, load_lead_ms: null,
  },
  { ...base, event: "deck.loaded", seq: 3, deck: 3, track_hash: "a".repeat(64), model_id: null, duration_frames: 480000, sample_rate: 48000, bpm: null, beats_per_bar: null, epoch: 2, load_ms: 40, gain_db: -1.5 },
  {
    ...base, event: "deck.state", deck: 1, epoch: 1, loaded: true, playing: true, position_frame: 48000, beat: 2, bar: 1, step: 3, bpm: 124, tempo_ratio: 1,
    pitch_semitones: 0, keylock: true, sync: "phase", sync_locked: true, loop: null, master: true, quantize: true, reverse: false, trim_db: -1.5,
    slip: { on: true, shadow_beat: 2.5 }, edit: { region: 0, timeline_beat: 2, timeline_beats: 32 },
  },
  {
    ...base, event: "deck.state", deck: 3, epoch: 2, loaded: true, playing: false, position_frame: 0, beat: null, bar: null, step: null, bpm: null, tempo_ratio: 1,
    pitch_semitones: 0, keylock: false, sync: "off", sync_locked: false, loop: null, master: false, quantize: false, reverse: false, trim_db: 0,
    slip: { on: false, shadow_beat: null }, edit: null,
  },
  { ...base, event: "meter", master: [0.5, 0.5], cue: [0, 0], decks: [], rows: [{ row: 1, peak: [0.2, 0.3] }] },
  { ...base, event: "clock.state", bpm: 124, beat: 33.5, bar: 9, bar_beat: 2, beats_per_bar: 4, source: "deck", master_deck: 1, pinned: false, epoch: 1 },
  { ...base, event: "clock.state", bpm: 120, beat: 0, bar: 1, bar_beat: 1, beats_per_bar: 4, source: "internal", master_deck: null, pinned: false, epoch: 1 },
  { ...base, event: "clip.state", row: 1, column: 1, state: "empty", mode: null, beats: null, follow_tempo: null, at_beat: null, position_beats: null },
  { ...base, event: "clip.state", row: 1, column: 2, state: "queued", mode: "loop", beats: 16, follow_tempo: true, at_beat: 36, position_beats: null, seq: 7 },
  { ...base, event: "clip.state", row: 1, column: 3, state: "playing", mode: "oneshot", beats: 4, follow_tempo: false, at_beat: null, position_beats: 1.5 },
  {
    ...base, event: "clip.captured", seq: 12, client: "ui", deck: 1, row: 1, column: 1, stems: ["drums", "bass"], clip: { path: "clips/capture.wav", bpm: 124, beats: 16 },
    source_regions: [{ source_beat: 64, beats: 16 }], frames: 371520,
  },
  { ...base, event: "deck.beatgrid.changed", deck: 1, reason: "set_bpm", renumbered: true, beat_grid: { beats: [0, 0.5, 1], bpm: 120, downbeat_index: 0, beats_per_bar: 4 } },
  { ...base, event: "deck.beatgrid.changed", deck: 1, reason: "reset", beat_grid: null },
  {
    ...base, event: "deck.cues.changed", deck: 1, cue_point: { beat: 0, ms: 0 }, hot_cues: [{ index: 1, beat: 16, ms: 7742 }],
    saved_loops: [{ index: 1, start_beat: 32, start_ms: 15484, beats: 8 }],
  },
  {
    ...base, event: "fx.catalog", units: [{
      id: "echo", name: "Echo", release: true,
      params: [{ index: 1, name: "Time", unit: "beats", min: 0.125, max: 2, default: 0.42, scale: "steps", steps: [0.125, 0.25, 0.5, 0.75, 1, 2], beat_synced: true }],
    }],
  },
  { ...base, event: "error", seq: 9, client: "ui", code: "pad_busy", message: "The pad is capturing.", row: 1, column: 1 },
];

describe("1.2 engine protocol types against the schemas", () => {
  it("every command 1.2 adds, as the UI types it, is a valid engine-command", () => {
    const valid = schema("engine-command");
    COMMANDS_12.forEach((cmd, at) => {
      const { ok, errors } = valid(wire(cmd, at + 1));
      expect(ok, `${cmd.cmd}: ${errors}`).toBe(true);
    });
  });

  it("every event 1.2 adds or changes, as the UI types it, is a valid engine-event", () => {
    const valid = schema("engine-event");
    for (const event of EVENTS_12) {
      const { ok, errors } = valid(event);
      expect(ok, `${event.event}: ${errors}`).toBe(true);
    }
  });

  it("a clip ref is a valid engine-clip-ref", () => {
    expect(schema("engine-clip-ref")(clip).ok).toBe(true);
  });
});

describe("host bridge types against the schemas", () => {
  it("library, analysis, stems setup, suggestions and control samples validate", () => {
    const at = "2026-01-02T03:04:05Z";
    const track: LibraryTrack = {
      uid: "01JH0000000000000000000000", identity: "content", content_hash: "d".repeat(64),
      locations: [{ plugin_id: "org.mint.source.local-files", track_id: "d.flac", status: "ok", primary: true, seen_at: at }],
      meta: { title: "Generated Tone", artist: "Test Signal", bpm: 124, key: { tonic: 9, mode: "minor" } }, overrides: [], analysis: null,
      user: { rating: 4, colour: null, comment: "", tags: [] }, stats: { play_count: 0, last_played_at: null },
      flags: { has_stems: false, has_cues: false, has_edits: false, grid_locked: false, missing: false }, added_at: at, updated_at: at,
    };
    const query: LibraryQuery = { text: "tone", scope: { source: "org.mint.source.local-files" }, sort: [{ field: "bpm", dir: "asc" }], limit: 50 };
    const changed: LibraryEvent = { type: "library.changed", revision: 3, external: false, areas: ["cues"], tracks: { added: [], updated: [track.uid], removed: [] } };
    const result: AnalysisResult = {
      schema_version: 1, analysis_version: 1, track_hash: "d".repeat(64), decode_sample_rate: 44100, duration_seconds: 30, analysed_at: at, bpm: 124,
      grid: { beats: [0.1, 0.58], downbeat_index: 0, beats_per_bar: 4, trust: 0.9, source: "dsp" }, key: { tonic: 9, mode: "minor", confidence: 0.8, source: "dsp" },
      energy: 0.6, sections: [], loudness: { integrated_lufs: -9.5, true_peak_db: -0.4, target_lufs: -11, gain_db: -1.5 }, models: { beats: null, key: null },
    };
    const analysisEvent: AnalysisEvent = { type: "analysis.progress", job_id: "job-1", stage: "grid", fraction: 0.5 };
    const plan: SetupPlan = {
      schema_version: 1, os: "linux", model_id: "htdemucs", reason: "No GPU found; HT-Demucs runs on the CPU.", expected: { provider: "cpu", device: "CPU" },
      steps: [
        { asset: { kind: "model", id: "htdemucs" }, state: "needs_consent", remaining_bytes: 1000, license: { spdx: "MIT", verified: true } },
        {
          asset: { kind: "runtime_pack", id: "cpu-linux" }, state: "blocked", remaining_bytes: 0, blocked_code: "source_missing",
          blocked_reason: "No download is published for the CPU runtime pack (cpu-linux) yet; choose a sources file or a runtime pack folder.",
        },
      ],
      download_bytes: 1000, benchmark_needed: true,
    };
    const provision: ProvisionEvent = { type: "provision.done", job_id: "job-2", asset: { kind: "model", id: "htdemucs" }, already_installed: false };
    const suggestions: Suggestions = { schema_version: 1, from: { plugin_id: "org.mint.source.local-files", track_id: "d.flac" }, master_bpm: 124, suggestions: [], skipped: [] };
    const request: ControlRequest = { v: 1, id: 1, command: "deck.play", params: { deck: 1 } };
    const response: ControlResponse = { id: 1, ok: false, command: "deck.play", error: { code: "failed", message: "No track", domain: "engine", domain_code: "deck_empty" } };
    const samples: readonly [string, unknown][] = [
      ["library-track", track], ["library-query", query], ["library-event", changed], ["analysis-result", result], ["analysis-event", analysisEvent],
      ["stem-setup-plan", plan], ["stem-provision-event", provision], ["automix-suggestions", suggestions], ["control-request", request],
      ["control-response", response], ["control-registry", REGISTRY],
    ];
    for (const [name, value] of samples) {
      const { ok, errors } = schema(name)(value);
      expect(ok, `${name}: ${errors}`).toBe(true);
    }
  });
});

describe("mock engine against the engine protocol schemas", () => {
  it("emits only valid events and accepts only valid UI commands for a full load-and-play session", async () => {
    const event = schema("engine-event");
    const command = schema("engine-command");
    const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
    const events: unknown[] = [];
    const commands: EngineCommand[] = [];
    engine.subscribe((message: EngineMessage) => message.kind === "event" && events.push(message.event));
    await wait(10);

    const host = new MockHost({ latencyMs: 0, splitMs: 0 });
    const [track, other] = (await host.search("org.mint.source.local-files", "")).tracks;
    const prepared = await host.prepareTrack("org.mint.source.local-files", track!, "job-1");
    const second = await host.prepareTrack("org.mint.source.local-files", other!, "job-2");
    const send = async (cmd: EngineCommand) => { commands.push(cmd); await engine.send(cmd); };
    await send({ cmd: "hello", protocol: { major: 1, minor: 0 } });
    await send({ cmd: "state.subscribe", id: "ui", paths: ["deck.*.gain", "mixer.crossfader"], rate_hz: 30 });
    await send({ cmd: "deck.load", deck: 1, track: prepared.track, stems: prepared.stems, ...(prepared.beat_grid ? { beat_grid: prepared.beat_grid } : {}) });
    await send({ cmd: "deck.load", deck: 2, track: second.track, stems: second.stems, ...(second.beat_grid ? { beat_grid: second.beat_grid } : {}), prepare: true });
    // Both decks ready before they are played: a fixed wait was too short when the machine is busy.
    const ready = (deck: number) => events.some((one) => (one as { event: string; deck?: number }).event === "deck.ready" && (one as { deck?: number }).deck === deck);
    await vi.waitFor(() => expect(ready(1) && ready(2)).toBe(true));
    await send({ cmd: "deck.play", deck: 1 });
    await send({ cmd: "deck.stem.gain", deck: 1, stem: "drums", gain: 0.5 });
    await send({ cmd: "deck.stem.kill", deck: 1, stem: "bass", on: true });
    await send({ cmd: "deck.stem.solo", deck: 1, stem: "voice", on: true });
    await send({ cmd: "deck.tempo", deck: 1, ratio: 1.02 });
    await send({ cmd: "deck.sync", deck: 1, mode: "tempo" });
    await send({ cmd: "deck.seek", deck: 1, to: { frame: 48000 } });
    await send({ cmd: "deck.seek", deck: 1, to: { beat: -4 }, relative: true });
    await send({ cmd: "deck.hotcue.set", deck: 1, index: 3, position: { ms: 1500 } });
    await send({ cmd: "deck.hotcue.trigger", deck: 1, index: 3, action: "press" });
    await send({ cmd: "deck.hotcue.trigger", deck: 1, index: 3, action: "release" });
    await send({ cmd: "deck.hotcue.clear", deck: 1, index: 3 });
    await send({ cmd: "deck.loop.set", deck: 1, beats: 4, enable: true });
    await send({ cmd: "deck.loop.resize", deck: 1, factor: 0.5 });
    await send({ cmd: "deck.loop.move", deck: 1, beats: -1 });
    await send({ cmd: "deck.loop.active", deck: 1, on: false });
    await send({ cmd: "deck.loop.clear", deck: 1 });
    await send({ cmd: "deck.loop.roll", deck: 1, beats: 0.25, on: true });
    await send({ cmd: "deck.loop.roll", deck: 1, beats: 0.25, on: false });
    await send({ cmd: "deck.keylock", deck: 1, on: false });
    await send({ cmd: "deck.pitch", deck: 1, semitones: -2 });
    await send({ cmd: "deck.filter", deck: 1, value: -0.4 });
    await send({ cmd: "deck.eq.kill", deck: 1, band: "low", on: true });
    await send({ cmd: "mixer.deck.fader", deck: 1, value: 0.7 });
    await send({ cmd: "mixer.deck.xfade", deck: 1, side: "left" });
    await send({ cmd: "mixer.cue.route", deck: 1, on: true });
    await send({ cmd: "mixer.cue.mix", value: 0.3 });
    await send({ cmd: "mixer.cue.gain", gain: 1.1 });
    await send({ cmd: "mixer.crossfader.curve", curve: "sharp" });
    await send({ cmd: "record.start" });
    await send({ cmd: "record.stop" });
    await send({ cmd: "deck.cue", deck: 1, action: "press" });
    await send({ cmd: "deck.eq", deck: 1, band: "low", gain: 0.8 });
    await send({ cmd: "mixer.deck.gain", deck: 1, gain: 0.9 });
    await send({ cmd: "mixer.crossfader", value: -0.5 });
    await send({ cmd: "mixer.master.gain", gain: 1 });
    await send({ cmd: "deck.pause", deck: 1 });
    await send({ cmd: "deck.eject", deck: 1 });
    await wait(60);
    engine.dispose();

    commands.forEach((cmd, at) => {
      const { ok, errors } = command(wire(cmd, at + 1));
      expect(ok, `${cmd.cmd}: ${errors}`).toBe(true);
    });
    expect(events.length).toBeGreaterThan(5);
    for (const one of events) {
      const { ok, errors } = event(one);
      expect(ok, `${JSON.stringify(one)}: ${errors}`).toBe(true);
    }
  });
});
