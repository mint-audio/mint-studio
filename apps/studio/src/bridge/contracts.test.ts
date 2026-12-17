import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import type { EngineCommand, EngineMessage } from "./engine";
import { MockEngine } from "./mockEngine";
import { MockHost } from "./mockHost";

const schema = (name: string): object => JSON.parse(readFileSync(resolve(__dirname, `../../../../schemas/${name}.schema.json`), "utf8"));

function validators() {
  const ajv = new Ajv2020({ strict: false });
  addFormats(ajv);
  ajv.addSchema(schema("engine-cache-ref"));
  return { event: ajv.compile(schema("engine-event")), command: ajv.compile(schema("engine-command")) };
}

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

describe("mock engine against the engine protocol schemas", () => {
  it("emits only valid events and accepts only valid UI commands for a full load-and-play session", async () => {
    const { event, command } = validators();
    const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
    const events: unknown[] = [];
    const commands: EngineCommand[] = [];
    engine.subscribe((message: EngineMessage) => message.kind === "event" && events.push(message.event));
    await wait(10);

    const host = new MockHost({ latencyMs: 0, splitMs: 0 });
    const [track, other] = (await host.search("local-files", "")).tracks;
    const prepared = await host.prepareTrack("local-files", track!, "job-1");
    const second = await host.prepareTrack("local-files", other!, "job-2");
    const send = async (cmd: EngineCommand) => { commands.push(cmd); await engine.send(cmd); };
    await send({ cmd: "hello", protocol: { major: 1, minor: 0 } });
    await send({ cmd: "state.subscribe", id: "ui", paths: ["deck.*.gain", "mixer.crossfader"], rate_hz: 30 });
    await send({ cmd: "deck.load", deck: 1, track: prepared.track, stems: prepared.stems, beat_grid: prepared.beat_grid });
    await send({ cmd: "deck.load", deck: 2, track: second.track, stems: second.stems, beat_grid: second.beat_grid, prepare: true });
    await wait(20);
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

    const wire = (cmd: EngineCommand, seq: number) => ({ v: 1, seq, client: "ui", ...cmd });
    commands.forEach((cmd, at) => expect(command(wire(cmd, at + 1)), `${cmd.cmd}: ${JSON.stringify(command.errors)}`).toBe(true));
    expect(events.length).toBeGreaterThan(5);
    for (const one of events) expect(event(one), `${JSON.stringify(one)}: ${JSON.stringify(event.errors)}`).toBe(true);
  });
});
