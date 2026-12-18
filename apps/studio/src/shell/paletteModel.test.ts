import { describe, expect, it } from "vitest";
import { commandSpec } from "../commands/registry";
import { memoryDocuments } from "../testServices";
import { commandForm, fuzzyScore, PaletteRecents, paletteCommands, searchCommands } from "./paletteModel";

describe("palette model", () => {
  it("matches letters in order, word starts first", () => {
    expect(fuzzyScore("pp", "Play / pause")).not.toBeNull();
    expect(fuzzyScore("zz", "Play / pause")).toBeNull();
    expect(fuzzyScore("pp", "Play / pause")!).toBeGreaterThan(fuzzyScore("pp", "Stop all clips")!);
    const found = searchCommands(paletteCommands("studio"), "crossfader center", []);
    expect(found[0]?.id).toBe("mixer.crossfader.center");
  });

  it("lists recently used commands first when nothing is typed", () => {
    const listed = searchCommands(paletteCommands("studio"), "", ["view.fullscreen", "clock.tap"]);
    expect(listed.slice(0, 2).map((spec) => spec.id)).toEqual(["view.fullscreen", "clock.tap"]);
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
