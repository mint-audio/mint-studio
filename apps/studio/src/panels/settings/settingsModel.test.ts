import { describe, expect, it } from "vitest";
import { commandSpec } from "../../commands/registry";
import { memoryDocuments } from "../../testServices";
import { ProfileController } from "../../workspace/profiles";
import { concretePath, pathWords, placeholdersOf, placeholderValues, searchControls, WRITABLE } from "./controlCatalog";
import { addedId, bindingRows, canAddKey, captureKey, chordLabel, conflictsWith, effectiveBindings } from "./keys";
import { autoGainDb, DEFAULT_PREFERENCES, PreferencesController, readPreferences, writePreferences } from "./preferences";

const key = (code: string, mods: Partial<Record<"ctrlKey" | "metaKey" | "shiftKey" | "altKey", boolean>> = {}) =>
  ({ code, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...mods });

describe("Key bindings", () => {
  it("captures a chord with the primary modifier per platform, waits on a lone modifier, cancels on Escape and refuses Tab", () => {
    expect(captureKey(key("KeyK", { ctrlKey: true }), false)).toEqual({ kind: "chord", chord: { code: "KeyK", key: "Ctrl K", mods: ["primary"] } });
    expect(captureKey(key("KeyK", { metaKey: true, shiftKey: true }), true)).toEqual({ kind: "chord", chord: { code: "KeyK", key: "Ctrl Shift K", mods: ["primary", "shift"] } });
    expect(chordLabel({ code: "KeyK", key: "Ctrl Shift K", mods: ["primary", "shift"] }, true)).toBe("Cmd Shift K");
    expect(captureKey(key("ShiftLeft", { shiftKey: true }), false)).toEqual({ kind: "wait" });
    expect(captureKey(key("Escape"), false)).toEqual({ kind: "cancel" });
    expect(captureKey(key("Tab"), false).kind).toBe("refused");
    expect(captureKey(key("ArrowLeft", { altKey: true }), false)).toEqual({ kind: "chord", chord: { code: "ArrowLeft", key: "Alt ←", mods: ["alt"] } });
  });

  it("applies overrides to the registry's keys, unbinds with null, and adds keys to commands without one", () => {
    const defaults = bindingRows({});
    const play = defaults.find((row) => row.id === "deck.play_pause#0")!;
    expect(play.chord?.code).toBe("KeyX");
    const rows = bindingRows({ "deck.play_pause#0": { code: "KeyP", key: "P", mods: [] }, "view.palette#0": null, [addedId(commandSpec("app.undo")!)]: { code: "F9", key: "F9", mods: [] } });
    expect(rows.find((row) => row.id === "deck.play_pause#0")).toMatchObject({ chord: { code: "KeyP" }, changed: true });
    expect(rows.find((row) => row.id === "view.palette#0")).toMatchObject({ chord: null, changed: true });
    expect(rows.find((row) => row.id === "app.undo#+")).toMatchObject({ chord: { code: "F9" } });
    const fired = effectiveBindings({ "deck.play_pause#0": { code: "KeyP", key: "P", mods: [] }, "view.palette#0": null });
    expect(fired.find((binding) => binding.spec.id === "deck.play_pause" && binding.shortcut.params?.deck === 1)?.shortcut.code).toBe("KeyP");
    expect(fired.some((binding) => binding.spec.id === "view.palette")).toBe(false);
  });

  it("finds a conflict only where both commands can run", () => {
    const rows = bindingRows({});
    const play = rows.find((row) => row.id === "deck.play_pause#0")!;
    const conflicts = conflictsWith(rows, play.id, play.spec, { code: "KeyK", key: "Ctrl K", mods: ["primary"] });
    expect(conflicts.map((row) => row.spec.id)).toEqual(["view.palette"]);
    expect(conflictsWith(rows, play.id, play.spec, { code: "KeyX", key: "X", mods: [] })).toEqual([]);
    expect(conflictsWith(rows, play.id, play.spec, { code: "F12", key: "F12", mods: [] })).toEqual([]);
  });

  it("offers added keys only for commands that act and need no arguments", () => {
    expect(canAddKey(commandSpec("app.undo")!)).toBe(true);
    expect(canAddKey(commandSpec("library.tags")!)).toBe(false);
    expect(canAddKey(commandSpec("deck.play")!)).toBe(false);
  });
});

describe("Preferences", () => {
  it("reads a stored document leniently, field by field, and writes it back the same", () => {
    const read = readPreferences(JSON.stringify({ v: 1, waveform_colour: "rainbow", auto_gain: { on: false, target_lufs: -60 }, quantize: { deck: false, launch: "4bars" }, keys: { "a#0": null, "b#0": { code: "KeyB", key: "B", mods: ["primary", "meta"] }, "c#0": 3 }, ui_scale: 175 }));
    expect(read).toEqual({
      keys: { "a#0": null, "b#0": { code: "KeyB", key: "B", mods: ["primary"] } }, waveformColour: "auto", autoGain: { on: false, targetLufs: -10 }, quantize: { deck: false, launch: "4bars" },
      uiScale: "auto",
    });
    expect(readPreferences(writePreferences({ ...read, uiScale: 125 })).uiScale).toBe(125);
    expect(readPreferences(writePreferences(read))).toEqual(read);
    expect(() => readPreferences("[]")).toThrow();
  });

  it("computes auto-gain for a target without pushing peaks over −1 dBTP", () => {
    expect(autoGainDb(-14, -6, -10)).toBe(4);
    expect(autoGainDb(-14, -2, -10)).toBe(1);
    expect(autoGainDb(-6, -0.5, -10)).toBe(-4);
    expect(autoGainDb(-60, -40, -5)).toBe(12);
    expect(autoGainDb(null, -1, -10)).toBeNull();
  });

  it("keeps preferences per profile and follows profile switches", async () => {
    const documents = memoryDocuments();
    const profiles = new ProfileController(documents);
    await profiles.init();
    const controller = new PreferencesController(documents, profiles);
    const stop = controller.start();
    await controller.load("Default");
    await controller.update((current) => ({ ...current, waveformColour: "mono" }));
    await profiles.saveAs("Club");
    await profiles.open("Club");
    await new Promise((done) => setTimeout(done, 0));
    expect(controller.state.get()).toMatchObject({ profile: "Club", preferences: DEFAULT_PREFERENCES });
    await profiles.open("Default");
    await new Promise((done) => setTimeout(done, 0));
    expect(controller.state.get().preferences.waveformColour).toBe("mono");
    stop();
  });
});

describe("Control catalog", () => {
  it("lists only writable controls and fills placeholders into a concrete path", () => {
    expect(WRITABLE.every((control) => control.access !== "ro")).toBe(true);
    expect(placeholdersOf("deck.{deck}.stem.{stem}.gain")).toEqual(["deck", "stem"]);
    expect(placeholderValues("deck")).toEqual(["1", "2", "3", "4"]);
    expect(placeholderValues("stem")).toEqual(["voice", "drums", "bass", "rest"]);
    expect(concretePath("deck.{deck}.stem.{stem}.gain", { deck: "2" })).toBe("deck.2.stem.voice.gain");
    expect(pathWords("deck.2.stem.drums.gain")).toBe("Deck B · stem · drums · gain");
    expect(pathWords("deck.1.hotcue.3.trigger")).toBe("Deck A · hot cue 3 · trigger");
  });

  it("searches by every word across path, description and group", () => {
    expect(searchControls("crossfader").map((control) => control.path)).toEqual(expect.arrayContaining(["mixer.crossfader", "mixer.crossfader.curve", "deck.{deck}.xfade"]));
    expect(searchControls("crossfader curve").map((control) => control.path)).toEqual(["mixer.crossfader.curve"]);
    expect(searchControls("stem kill").map((control) => control.path)).toContain("deck.{deck}.stem.{stem}.kill");
    expect(searchControls("level").some((control) => control.access === "ro")).toBe(false);
  });
});
