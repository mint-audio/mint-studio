import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ControlBridge, LocalRunner, Workspace } from "../bridge/control";
import type { LibraryTrack } from "../bridge/library";
import { testServices } from "../testServices";
import { Commands, HANDLERS, runsInExecutor } from "./executor";
import { BEND_EVERY_MS, bindingLabel, bindKeymap, KEY_BINDINGS } from "./keymap";
import { commandSpec, REGISTRY } from "./registry";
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

  it("steps the waveform zoom per deck from Ctrl + and Ctrl −, and says when it is at the end", async () => {
    const services = await connected();
    services.view.update((view) => ({ ...view, zoomBeats: { 1: 16, 2: 1, 3: 16, 4: 16 } }));
    expect((await services.commands.run("view.waveform.zoom", { step: "in" })).ok).toBe(true);
    expect(services.view.get().zoomBeats).toEqual({ 1: 11.31, 2: 1, 3: 11.31, 4: 11.31 });
    const stuck = await services.commands.run("view.waveform.zoom", { deck: 2, step: "in" });
    expect(stuck.ok && stuck.result).toEqual({ hint: "Deck B is zoomed in as far as it goes" });
    const booth = await connected("booth");
    booth.view.update((view) => ({ ...view, zoomBeats: { 1: 16, 2: 256, 3: 16, 4: 16 } }));
    await booth.commands.run("view.waveform.zoom", { deck: 1, step: "out" });
    expect(booth.view.get().zoomBeats[1]).toBe(32);
    const end = await booth.commands.run("view.waveform.zoom", { deck: 2, step: "out" });
    expect(end.ok && end.result).toEqual({ hint: "Deck B is zoomed out as far as it goes" });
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
      "Pitch bend (nudge) · Deck C · slower", "Pitch bend (nudge) · Deck C · faster", "Pitch bend (nudge) · Deck D · slower", "Pitch bend (nudge) · Deck D · faster",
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

  it("leaves the keys of decks C and D idle while two decks are shown", async () => {
    const services = await connected();
    let count: 2 | 4 = 2;
    disposers.push(bindKeymap({ commands: services.commands, studio: services.studio, workspace: () => "studio", decks: () => count }));
    const { code, mods } = KEY_BINDINGS.find(({ spec, shortcut }) => spec.id === "deck.play_pause" && shortcut.params?.deck === 3)!.shortcut;
    const shiftKey = mods?.includes("shift") ?? false;
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(3, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    const press = new KeyboardEvent("keydown", { code, shiftKey, cancelable: true });
    window.dispatchEvent(press);
    await wait(30);
    expect(press.defaultPrevented).toBe(false);
    expect(services.studio.state.get().decks[3].transport.playing).toBe(false);
    count = 4;
    window.dispatchEvent(new KeyboardEvent("keydown", { code, shiftKey }));
    await wait(30);
    expect(services.studio.state.get().decks[3].transport.playing).toBe(true);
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

  it("says in the hint bar what Ctrl+Z undid and Ctrl+Shift+Z redid", async () => {
    const services = await connected();
    const said: string[] = [];
    disposers.push(bindKeymap({ commands: services.commands, studio: services.studio, workspace: () => "studio", say: (text) => said.push(text) }));
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    expect((await services.commands.run("deck.beatgrid.shift", { deck: 1, ms: 10 })).ok).toBe(true);
    const label = commandSpec("deck.beatgrid.shift")!.label;
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyZ", key: "z", ctrlKey: true }));
    await wait(30);
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyZ", key: "Z", ctrlKey: true, shiftKey: true }));
    await wait(30);
    expect(said).toEqual([`Undone: ${label}. Ctrl+Shift+Z redoes it`, `Redone: ${label}`]);
  });

  it("plays once however long a play key is held", async () => {
    const services = await connected();
    disposers.push(bindKeymap({ commands: services.commands, studio: services.studio, workspace: () => "studio" }));
    const run = vi.spyOn(services.commands, "run");
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyX", key: "x", repeat: true }));
    await wait(5);
    expect(run).not.toHaveBeenCalled();
  });

  it("bends from keydown to keyup at the bend button's rate, ignoring the system's key repeat", async () => {
    const services = await connected();
    disposers.push(bindKeymap({ commands: services.commands, studio: services.studio, workspace: () => "studio" }));
    const run = vi.spyOn(services.commands, "run");
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait(20);
    const bends = () => run.mock.calls.filter(([id]) => id === "deck.bend");
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyF", key: "f" }));
    // The first tick goes on keydown, with no repeat delay.
    expect(bends()).toEqual([["deck.bend", { deck: 1, delta: 1 }]]);
    const started = performance.now();
    for (let at = 0; at < 2; at += 1) {
      await wait(BEND_EVERY_MS * 5);
      window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyF", key: "f", repeat: true }));
    }
    window.dispatchEvent(new KeyboardEvent("keyup", { code: "KeyF", key: "f" }));
    const held = performance.now() - started;
    const count = bends().length;
    // One tick on keydown and one per BEND_EVERY_MS after, whatever the repeats (timers may run late, never early).
    expect(count).toBeLessThanOrEqual(1 + Math.floor(held / BEND_EVERY_MS));
    expect(count).toBeGreaterThanOrEqual(5);
    await wait(BEND_EVERY_MS * 3);
    expect(bends()).toHaveLength(count);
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
    // The executor serves its own app calls: granting a source a folder needs nothing on screen.
    expect(services.commands.available(REGISTRY.commands.find((spec) => spec.id === "library.source.grant")!)).toBe(true);
  });
});

describe("app.quit", () => {
  /** An executor serving remote requests through a fake channel: the test holds the runner the bridge would call. */
  function served() {
    const services = testServices();
    disposers.push(services.dispose);
    let runner: LocalRunner | null = null;
    const control: ControlBridge = {
      run: async (request) => ({ ok: false, command: request.command, error: { code: "no_app", message: "not used" } }),
      serve: (one) => { runner = one; return () => { runner = null; }; },
      setWorkspace: async () => undefined,
      onClients: () => () => undefined,
    };
    const { studio, host, library, analysis, setup, suggest, view } = services;
    const commands = new Commands({ studio, host, library, analysis, setup, suggest, view, control, workspace: () => "studio" });
    commands.start();
    disposers.push(() => commands.stop());
    return { commands, run: (command: string) => runner!({ command, params: {} }) };
  }

  it("answers a remote client before the window quits", async () => {
    const { commands, run } = served();
    const quit = vi.fn();
    commands.provide("quit", quit);
    const { response, answered } = await run("app.quit");
    expect(response).toMatchObject({ ok: true, command: "app.quit" });
    expect(quit).not.toHaveBeenCalled();
    answered!();
    expect(quit).toHaveBeenCalledTimes(1);
  });

  it("is refused at once when nothing on screen can quit, and quits at once from the UI's own run", async () => {
    const { commands, run } = served();
    const refused = await run("app.quit");
    expect(refused.response).toMatchObject({ ok: false, error: { code: "failed", domain: "app", domain_code: "not_shown" } });
    expect(refused.answered).toBeUndefined();
    const quit = vi.fn();
    commands.provide("quit", quit);
    expect(await commands.run("app.quit")).toMatchObject({ ok: true });
    expect(quit).toHaveBeenCalledTimes(1);
  });
});
