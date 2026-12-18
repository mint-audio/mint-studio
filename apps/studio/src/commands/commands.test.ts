import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Workspace } from "../bridge/control";
import type { LibraryTrack } from "../bridge/library";
import { testServices } from "../testServices";
import { HANDLERS, runsInExecutor } from "./executor";
import { bindingLabel, bindKeymap, KEY_BINDINGS } from "./keymap";
import { REGISTRY } from "./registry";
import { effectiveBindings } from "../panels/settings/keys";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

async function connected(workspace: Workspace = "studio") {
  const services = testServices();
  disposers.push(services.dispose);
  await services.profiles.init();
  await services.profiles.update({ workspace });
  services.studio.start();
  services.commands.start();
  await wait(5);
  return services;
}

const at = "2026-01-02T03:04:05Z";
const libraryTrack = (uid: string): LibraryTrack => ({
  uid, identity: "provisional", content_hash: null, locations: [{ plugin_id: "org.mint.source.local-files", track_id: `${uid}.flac`, status: "ok", primary: true, seen_at: at }],
  meta: { title: "Generated Tone", artist: "Test Signal", bpm: null, key: null }, overrides: [], analysis: null,
  user: { rating: 0, colour: null, comment: "", tags: [] }, stats: { play_count: 0, last_played_at: null },
  flags: { has_stems: false, has_cues: false, has_edits: false, grid_locked: false, missing: false }, added_at: at, updated_at: at,
});

describe("command registry", () => {
  it("every command runs somewhere: a UI handler, or the app's executor", () => {
    const orphans = REGISTRY.commands.filter((spec) => !HANDLERS[spec.id] && !runsInExecutor(spec)).map((spec) => spec.id);
    expect(orphans).toEqual([]);
    const ids = new Set(REGISTRY.commands.map((spec) => spec.id));
    expect(Object.keys(HANDLERS).filter((id) => !ids.has(id))).toEqual([]);
  });

  it("binds each physical key once per workspace", () => {
    for (const workspace of ["studio", "booth"] as const) {
      const keys = KEY_BINDINGS.filter(({ spec }) => spec.workspaces.includes(workspace))
        .map(({ shortcut }) => `${[...(shortcut.mods ?? [])].sort().join("+")}+${shortcut.code}`);
      expect(new Set(keys).size).toBe(keys.length);
    }
  });

  it("labels each bend and clock nudge key by its direction", () => {
    const labels = KEY_BINDINGS.filter(({ spec }) => spec.id === "deck.bend" || spec.id === "clock.nudge").map(bindingLabel);
    expect(labels).toEqual([
      "Pitch bend (nudge) · Deck A · slower", "Pitch bend (nudge) · Deck A · faster", "Pitch bend (nudge) · Deck B · slower", "Pitch bend (nudge) · Deck B · faster",
      "Nudge clock · −0.05 beats", "Nudge clock · +0.05 beats",
    ]);
  });

  it("every default key's params, bound, are valid params of its command", () => {
    const ajv = new Ajv2020({ strict: false });
    addFormats(ajv);
    const dir = resolve(__dirname, "../../../../schemas");
    for (const file of readdirSync(dir).filter((name) => name.endsWith(".schema.json"))) ajv.addSchema(JSON.parse(readFileSync(resolve(dir, file), "utf8")));
    const bound = { "selection.tracks": ["01JH0000000000000000000000"], "selection.crate": "01JH0000000000000000000001", "focus.deck": 1 } as Record<string, unknown>;
    for (const { spec, shortcut } of KEY_BINDINGS) {
      const params = Object.fromEntries(Object.entries(shortcut.params ?? {}).map(([name, value]) =>
        [name, typeof value === "object" && value !== null && "$from" in value ? bound[(value as { $from: string }).$from] : value]));
      const full = spec.momentary ? { ...params, action: "press" } : params;
      const validate = ajv.compile(spec.params);
      expect(validate(full), `${spec.id} ${shortcut.key}: ${JSON.stringify(validate.errors)}`).toBe(true);
    }
  });
});

describe("command executor", () => {
  it("plays deck A with X from the registry's keys, and leaves a text field's keys alone", async () => {
    const services = await connected();
    disposers.push(bindKeymap({ commands: services.commands, studio: services.studio, workspace: () => "studio" }));
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    const input = document.createElement("input");
    document.body.append(input);
    disposers.push(() => input.remove());
    input.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyX", key: "x", bubbles: true }));
    await wait(5);
    expect(services.studio.state.get().decks[1].transport.playing).toBe(false);
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyX", key: "x" }));
    await wait(30);
    expect(services.studio.state.get().decks[1].transport.playing).toBe(true);
  });

  it("fires the keys in use: a profile's changed key plays deck A and the registry's old one no longer does", async () => {
    const services = await connected();
    expect(KEY_BINDINGS.find(({ spec }) => spec.id === "deck.play_pause")?.shortcut).toMatchObject({ code: "KeyX", params: { deck: 1 } });
    const bindings = effectiveBindings({ "deck.play_pause#0": { code: "KeyJ", key: "J", mods: [] } });
    disposers.push(bindKeymap({ commands: services.commands, studio: services.studio, workspace: () => "studio", bindings }));
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyX", key: "x" }));
    await wait(30);
    expect(services.studio.state.get().decks[1].transport.playing).toBe(false);
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyJ", key: "j" }));
    await wait(30);
    expect(services.studio.state.get().decks[1].transport.playing).toBe(true);
  });

  it("keeps bending while a bend key is held, and plays once however long a play key is held", async () => {
    const services = await connected();
    disposers.push(bindKeymap({ commands: services.commands, studio: services.studio, workspace: () => "studio" }));
    const run = vi.spyOn(services.commands, "run");
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyF", key: "f", repeat: true }));
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyX", key: "x", repeat: true }));
    await wait(5);
    expect(run.mock.calls).toEqual([["deck.bend", { deck: 1, delta: 1 }]]);
  });

  it("sets an empty hot cue on press and answers in control-response shape", async () => {
    const services = await connected();
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    const response = await services.commands.run("deck.hotcue", { deck: 1, index: 2, action: "press" });
    expect(response).toMatchObject({ ok: true, command: "deck.hotcue" });
    expect(services.studio.state.get().decks[1].cues[2]).toBeTypeOf("number");
  });

  it("refuses unknown commands, missing params and Studio-only commands in Booth", async () => {
    const booth = await connected("booth");
    expect(await booth.commands.run("deck.fly", {})).toMatchObject({ ok: false, error: { code: "unknown_command" } });
    expect(await booth.commands.run("deck.play", {})).toMatchObject({ ok: false, error: { code: "invalid_params", param: "deck" } });
    expect(await booth.commands.run("deck.beatgrid.tap", { deck: 1 })).toMatchObject({ ok: false, error: { code: "refused_workspace" } });
    expect(await booth.commands.run("crate.create", { name: "Crate", kind: "crate" })).toMatchObject({ ok: false, error: { code: "refused_workspace" } });
  });

  it("sets the cue point at a stored position without moving the playhead, or at the playhead without one", async () => {
    const services = await connected();
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    expect(await services.commands.run("deck.seek", { deck: 1, to: { ms: 1000 } })).toMatchObject({ ok: true });
    await wait(20);
    const { positionFrame, sampleRate } = services.studio.state.get().decks[1].transport;
    expect(await services.commands.run("deck.cue.set", { deck: 1, position: { ms: 2000 } })).toMatchObject({ ok: true });
    await wait(20);
    expect(services.studio.state.get().decks[1].cuePoint).toBeCloseTo(2, 2);
    expect(services.studio.state.get().decks[1].transport.positionFrame).toBe(positionFrame);
    expect(await services.commands.run("deck.cue.set", { deck: 1 })).toMatchObject({ ok: true });
    await wait(20);
    expect(services.studio.state.get().decks[1].cuePoint).toBeCloseTo(positionFrame / sampleRate, 2);
  });

  it("reports an engine refusal with the engine's code", async () => {
    const services = await connected();
    expect(await services.commands.run("deck.play", { deck: 1 })).toMatchObject({ ok: false, error: { code: "failed", domain: "engine", domain_code: "deck_empty" } });
  });

  it("sends undoable commands through the executor, binding the selection; the browser undoes grid edits only", async () => {
    const services = await connected();
    services.mock.library.addTrack(libraryTrack("01JH0000000000000000000000"));
    services.view.update((view) => ({ ...view, selection: { ...view.selection, tracks: ["01JH0000000000000000000000"] } }));
    const params = services.commands.bind({ uids: { $from: "selection.tracks" }, rating: 4 });
    expect(await services.commands.run("track.rate", params)).toMatchObject({ ok: true, result: { updated: 1 } });
    const { tracks } = await services.library.tracksGet(["01JH0000000000000000000000"]);
    expect(tracks[0]?.user.rating).toBe(4);
    expect(await services.commands.run("app.undo")).toMatchObject({ ok: false, error: { code: "nothing_to_undo", message: expect.stringContaining("beat grid edits only") } });
  });

  it("undoes and redoes grid edits in the browser with the opposite edit, and stops at any other undoable command", async () => {
    const services = await connected();
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    const bpm = () => services.studio.state.get().decks[1].grid?.bpm;
    const downbeat = () => services.studio.state.get().decks[1].grid?.downbeat_index;
    const loaded = bpm()!;
    expect(loaded).toBeGreaterThan(0);
    expect(await services.commands.run("deck.beatgrid.scale", { deck: 1, factor: 2 })).toMatchObject({ ok: true });
    expect(await services.commands.run("deck.beatgrid.set_bpm", { deck: 1, bpm: 300 })).toMatchObject({ ok: true });
    await wait(5);
    expect(bpm()).toBe(300);
    expect(await services.commands.run("app.undo")).toMatchObject({ ok: true, result: { undone: ["deck.beatgrid.set_bpm"] } });
    await wait(5);
    expect(bpm()).toBeCloseTo(loaded * 2, 6);
    expect(await services.commands.run("app.undo")).toMatchObject({ ok: true, result: { undone: ["deck.beatgrid.scale"] } });
    await wait(5);
    expect(bpm()).toBeCloseTo(loaded, 6);
    expect(await services.commands.run("app.redo")).toMatchObject({ ok: true, result: { redone: ["deck.beatgrid.scale"] } });
    await wait(5);
    expect(bpm()).toBeCloseTo(loaded * 2, 6);
    expect(await services.commands.run("app.undo")).toMatchObject({ ok: true });
    const before = downbeat();
    expect(await services.commands.run("deck.seek", { deck: 1, to: { beat: 5 } })).toMatchObject({ ok: true });
    expect(await services.commands.run("deck.beatgrid.set_downbeat", { deck: 1 })).toMatchObject({ ok: true });
    await wait(5);
    expect(downbeat()).not.toBe(before);
    expect(await services.commands.run("app.undo")).toMatchObject({ ok: true });
    await wait(5);
    expect(downbeat()).toBe(before);
    expect(await services.commands.run("deck.beatgrid.shift", { deck: 1, ms: 10 })).toMatchObject({ ok: true });
    expect(await services.commands.run("deck.cue.set", { deck: 1, position: { ms: 500 } })).toMatchObject({ ok: true });
    expect(await services.commands.run("app.undo")).toMatchObject({ ok: false, error: { code: "nothing_to_undo" } });
  });

  it("runs app-scope commands on what the screen provides, and says when nothing does", async () => {
    const services = await connected();
    expect(await services.commands.run("view.palette")).toMatchObject({ ok: false, error: { code: "failed", domain: "app", domain_code: "not_shown" } });
    let opened = 0;
    const stop = services.commands.provide("palette", () => { opened += 1; });
    expect(await services.commands.run("view.palette")).toMatchObject({ ok: true });
    stop();
    expect(opened).toBe(1);
    expect(services.commands.available(REGISTRY.commands.find((spec) => spec.id === "view.palette")!)).toBe(false);
  });
});
