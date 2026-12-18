import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import type { Workspace } from "../bridge/control";
import type { LibraryTrack } from "../bridge/library";
import { testServices } from "../testServices";
import { HANDLERS, runsInExecutor } from "./executor";
import { bindKeymap, KEY_BINDINGS } from "./keymap";
import { REGISTRY } from "./registry";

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
  });

  it("reports an engine refusal with the engine's code", async () => {
    const services = await connected();
    expect(await services.commands.run("deck.play", { deck: 1 })).toMatchObject({ ok: false, error: { code: "failed", domain: "engine", domain_code: "deck_empty" } });
  });

  it("sends undoable commands through the executor, binding the selection, and has no undo in the browser", async () => {
    const services = await connected();
    services.mock.library.addTrack(libraryTrack("01JH0000000000000000000000"));
    services.view.update((view) => ({ ...view, selection: { ...view.selection, tracks: ["01JH0000000000000000000000"] } }));
    const params = services.commands.bind({ uids: { $from: "selection.tracks" }, rating: 4 });
    expect(await services.commands.run("track.rate", params)).toMatchObject({ ok: true, result: { updated: 1 } });
    const { tracks } = await services.library.tracksGet(["01JH0000000000000000000000"]);
    expect(tracks[0]?.user.rating).toBe(4);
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
