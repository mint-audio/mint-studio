import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import type { AutomixArrangement, AutomixOptions, AutomixTrack } from "../host";
import { MockEngine } from "../mockEngine";
import { MockAutomix, planArrangement } from "./automix";

const SCHEMAS = resolve(__dirname, "../../../../../schemas");
const ajv = new Ajv2020({ strict: false, allErrors: true });
addFormats(ajv);
for (const file of readdirSync(SCHEMAS).filter((name) => name.endsWith(".schema.json"))) ajv.addSchema(JSON.parse(readFileSync(resolve(SCHEMAS, file), "utf8")));
const validArrangement = (value: unknown) => {
  const validate = ajv.getSchema("https://mint-studio.dev/schemas/automix-arrangement.schema.json")!;
  return validate(value) ? "valid" : JSON.stringify(validate.errors).slice(0, 600);
};

const OPTIONS: AutomixOptions = { vibe: "build", bold: "club", stay: "medium", lead: true, max_decks: 2 };
/** A generated track: `beats` beats at `bpm` from 0.1 s, stems ready unless told otherwise. */
const track = (n: number, bpm: number, energy: number, ready = true): AutomixTrack => {
  const beats = Array.from({ length: 640 }, (_, at) => 0.1 + (at * 60) / bpm);
  return {
    track: { plugin_id: "org.mint.source.local-files", track_id: `t${n}` }, title: `Track ${n}`, artist: `Artist ${n}`, track_hash: String(n).repeat(64).slice(0, 64),
    duration_seconds: beats[beats.length - 1]! + 1, bpm, beats, downbeat_index: 0, beats_per_bar: 4, key: null, energy,
    stems: ready ? { state: "ready", model_id: "htdemucs" } : { state: "absent" }, sections: [],
  };
};
const TRACKS = [track(1, 124, 0.5), track(2, 126, 0.7), track(3, 122, 0.4), track(4, 128, 0.8), track(5, 125, 0.6, false)];
type Planned = AutomixArrangement & { songs: { id: string; at_beat: number; beats: number; locked: boolean }[]; parts: { lane: string }[]; lanes: { song: string; stem: string }[]; excluded: unknown[] };

let engines: MockEngine[] = [];
afterEach(() => { engines.forEach((engine) => engine.dispose()); engines = []; });

describe("mock automix planner", () => {
  it("plans a schema-valid arrangement with stem lanes, parts and changes, placing the song without stems on its full mix", () => {
    const plan = planArrangement({ seed: 11, options: OPTIONS, tracks: TRACKS }) as Planned;
    expect(validArrangement(plan)).toBe("valid");
    expect(plan.songs).toHaveLength(5);
    expect(plan.lanes).toHaveLength(17);
    expect(plan.transitions).toHaveLength(4);
    expect(plan.songs[0]!.at_beat).toBe(0);
    const fullMix = plan.songs.find((song) => song.track.track_id === "t5")!;
    expect(fullMix.model_id).toBeUndefined();
    expect(plan.lanes.filter((lane) => lane.song === fullMix.id).map((lane) => lane.stem)).toEqual(["rest"]);
    expect(plan.transitions.filter((one) => one.from_song === fullMix.id || one.to_song === fullMix.id).every((one) => one.kind === "fade" || one.kind === "cut")).toBe(true);
    expect(plan.diagnostics).toContainEqual(expect.objectContaining({ code: "stems_missing", severity: "info", ref: "t5" }));
  });

  it("gives the same plan for the same seed and keeps locked songs exactly when re-planned", () => {
    const first = planArrangement({ seed: 11, options: OPTIONS, tracks: TRACKS }) as Planned;
    expect(planArrangement({ seed: 11, options: OPTIONS, tracks: TRACKS })).toEqual(first);
    const pinned = { ...first, songs: first.songs.map((song, at) => (at === 2 ? { ...song, at_beat: song.at_beat + 16, locked: true, origin: "user" } : song)) } as Planned;
    const again = planArrangement({ seed: 99, options: OPTIONS, tracks: TRACKS, base: pinned }) as Planned;
    expect(validArrangement(again)).toBe("valid");
    expect(again.revision).toBe(2);
    expect(again.songs.find((song) => song.id === pinned.songs[2]!.id)).toEqual(pinned.songs[2]);
    expect(again.diagnostics.filter((one) => one.severity === "error")).toEqual([]);
  });

  it("never brings back an excluded track", () => {
    const first = planArrangement({ seed: 3, options: OPTIONS, tracks: TRACKS }) as Planned;
    const without = { ...first, excluded: [{ plugin_id: "org.mint.source.local-files", track_id: "t2" }] } as Planned;
    const again = planArrangement({ seed: 3, options: OPTIONS, tracks: TRACKS, base: without }) as Planned;
    expect(again.songs.map((song) => (song as unknown as { track: { track_id: string } }).track.track_id)).not.toContain("t2");
  });

  it("refuses to play an arrangement with silence in it", async () => {
    const plan = planArrangement({ seed: 11, options: OPTIONS, tracks: TRACKS }) as Planned;
    const gap = { ...plan, songs: plan.songs.map((song, at) => (at === 1 ? { ...song, at_beat: song.at_beat + 400 } : song)) } as Planned;
    await expect(new MockAutomix().apply(gap, TRACKS)).rejects.toMatchObject({ code: "no_fit" });
  });

  it("plays the first song on an engine and reports itself running until stopped", async () => {
    const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
    engines.push(engine);
    await new Promise<void>((connected) => engine.subscribe((message) => { if (message.kind === "connection" && message.state === "connected") connected(); }));
    const sent: string[] = [];
    const send = engine.send.bind(engine);
    engine.send = (command) => { sent.push(command.cmd); return send(command); };
    const automix = new MockAutomix(engine);
    const plan = planArrangement({ seed: 11, options: OPTIONS, tracks: TRACKS });
    await automix.apply(plan, TRACKS);
    await expect.poll(() => sent.includes("deck.play"), { timeout: 2000 }).toBe(true);
    expect(sent[0]).toBe("deck.load");
    expect((await automix.status()).active).toBe(true);
    await automix.stop();
    expect((await automix.status()).active).toBe(false);
  });
});
