import { describe, expect, it } from "vitest";
import { commandSpec } from "../commands/registry";
import { memoryDocuments } from "../testServices";
import { commandForm, entryShortcut, fuzzyScore, PaletteRecents, paletteCommands, paletteEntries, searchCommands, WORD_MATCH } from "./paletteModel";

describe("palette model", () => {
  it("matches letters in order, word starts first", () => {
    expect(fuzzyScore("pp", "Play / pause")).not.toBeNull();
    expect(fuzzyScore("zz", "Play / pause")).toBeNull();
    expect(fuzzyScore("pp", "Play / pause")!).toBeGreaterThanOrEqual(WORD_MATCH);
    expect(fuzzyScore("pp", "Stop all clips")!).toBeLessThan(WORD_MATCH);
    const found = searchCommands(paletteEntries("studio", [1, 2]), "crossfader center", []);
    expect(found[0]?.spec.id).toBe("mixer.crossfader.center");
  });

  it("lists word matches only, when there are any: letters scattered inside words do not count", () => {
    const labels = searchCommands(paletteEntries("studio", [1, 2]), "rate", []).map((entry) => entry.label);
    expect(labels[0]).toBe("Rate");
    for (const loose of ["Reorder crate", "Relocate file", "Remove from crate", "Move crate", "New tag"]) expect(labels).not.toContain(loose);
    // With no word match, scattered letters still find something: "xfadr" is the crossfader.
    expect(searchCommands(paletteEntries("studio", [1, 2]), "xfadr center", [])[0]?.spec.id).toBe("mixer.crossfader.center");
  });

  it("lists recently used commands first when nothing is typed", () => {
    const listed = searchCommands(paletteEntries("studio", [1, 2]), "", ["view.fullscreen", "deck.sync.toggle@2"]);
    expect(listed.slice(0, 2).map((entry) => entry.label)).toEqual(["Full screen", "Sync on / off · Deck B"]);
  });

  it("gives a deck command one row per shown deck, named, with that deck's key", () => {
    const two = paletteEntries("booth", [1, 2]).filter((entry) => entry.spec.id === "deck.sync.toggle");
    expect(two.map((entry) => entry.label)).toEqual(["Sync on / off · Deck A", "Sync on / off · Deck B"]);
    expect(two.map((entry) => entryShortcut(entry)?.key)).toEqual(["C", "."]);
    const four = paletteEntries("booth", [3, 1, 2, 4]).filter((entry) => entry.spec.id === "deck.loop.halve");
    expect(four.map((entry) => entry.deck)).toEqual([1, 2, 3, 4]);
    expect(entryShortcut(four[2]!)).toBeNull();
    expect(searchCommands(paletteEntries("booth", [1, 2]), "sync b", [])[0]?.label).toBe("Sync · Deck B");
    expect(paletteEntries("studio", [1, 2]).filter((entry) => entry.spec.id === "deck.load_selected").map((entry) => entry.deck)).toEqual([null]);
  });

  it("offers Booth only Booth commands, never sheets, reads or held keys", () => {
    const booth = paletteCommands("booth").map((spec) => spec.id);
    expect(booth).toContain("deck.eject");
    expect(booth).not.toContain("deck.beatgrid.shift");
    expect(booth).not.toContain("view.settings");
    expect(booth).not.toContain("deck.cue");
    expect(booth).not.toContain("crate.list");
    expect(paletteCommands("studio").map((spec) => spec.id)).toContain("view.settings");
  });

  it("builds inline fields from the params schema, and sends to a panel what it cannot ask", () => {
    const jump = commandForm(commandSpec("deck.beat_jump")!);
    expect(jump.blocked).toBeNull();
    expect(jump.fields).toEqual([
      { kind: "deck", name: "deck", required: true },
      { kind: "number", name: "beats", required: true, integer: false, min: -64, max: 64, notZero: true },
    ]);
    expect(commandForm(commandSpec("mixer.crossfader.curve")!).fields[0]).toMatchObject({ kind: "choice", options: [{ value: "smooth" }, { value: "sharp" }, { value: "constant_power" }, { value: "cut" }] });
    expect(commandForm(commandSpec("deck.sync")!).fields.find((field) => field.name === "to")).toMatchObject({ kind: "choice", options: [{ value: "master" }, { value: 1 }, { value: 2 }, { value: 3 }, { value: 4 }] });
    expect(commandForm(commandSpec("track.rate")!).fields[0]).toMatchObject({ kind: "selection", from: "tracks" });
    expect(commandForm(commandSpec("deck.seek")!).blocked).toBe("to");
  });

  it("remembers recent commands in the settings documents", async () => {
    const documents = memoryDocuments();
    const recents = new PaletteRecents(documents);
    await recents.used("clock.tap");
    await recents.used("view.fullscreen");
    await recents.used("clock.tap");
    const again = new PaletteRecents(documents);
    await again.load();
    expect(again.list).toEqual(["clock.tap", "view.fullscreen"]);
  });
});
