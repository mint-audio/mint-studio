import { describe, expect, it } from "vitest";
import { memoryDocuments } from "../testServices";
import { DEFAULT_PROFILE, ProfileController, renamePanels } from "./profiles";

describe("ProfileController", () => {
  it("keeps a layout per workspace and deck count, and the settings, across a restart", async () => {
    const documents = memoryDocuments();
    const first = new ProfileController(documents);
    await first.init();
    await first.saveAs("Stage");
    await first.update({ decks: 4, workspace: "booth", dim: 70, boothLocked: false });
    await first.saveLayout("booth-4", { grid: 4 });
    await first.saveLayout("studio-2", { grid: 2 });

    const second = new ProfileController(documents);
    await second.init();
    expect(second.state.get()).toMatchObject({ names: ["Stage"], active: "Stage", settings: { decks: 4, workspace: "booth", dim: 70, boothLocked: false } });
    expect(second.layout("booth-4")).toEqual({ grid: 4 });
    expect(second.layout("studio-2")).toEqual({ grid: 2 });
    expect(second.layout("studio-4")).toBeNull();
  });

  it("reads a v1 profile once as studio-2 with the renamed panels, and writes it back as v2", async () => {
    const documents = memoryDocuments();
    const v1 = { panels: { browser: { id: "browser", contentComponent: "browser", title: "Browser" }, arrangement: { id: "arrangement" } }, activePanel: "browser" };
    await documents.write("profiles", "Old", JSON.stringify({ v: 1, name: "Old", layout: v1 }));
    await documents.write("settings", "workspace", JSON.stringify({ v: 1, activeProfile: "Old" }));
    const profiles = new ProfileController(documents);
    await profiles.init();
    expect(profiles.layout("studio-2")).toEqual({
      panels: { library: { id: "library", contentComponent: "library", title: "Browser" }, timeline: { id: "timeline" } }, activePanel: "library",
    });
    expect(profiles.state.get().settings).toMatchObject({ decks: 2, workspace: "studio", boothLocked: true });
    expect(JSON.parse((await documents.read("profiles", "Old"))!)).toMatchObject({ v: 2, decks: 2, workspace: "studio" });
  });

  it("falls back to the defaults and says why when a profile is corrupt", async () => {
    const documents = memoryDocuments();
    await documents.write("profiles", "Broken", "{not json");
    await documents.write("settings", "workspace", JSON.stringify({ v: 1, activeProfile: "Broken" }));
    const profiles = new ProfileController(documents);
    await profiles.init();
    expect(profiles.layout("studio-2")).toBeNull();
    expect(profiles.state.get().problem).toContain("Broken");
    expect(profiles.state.get().settings.decks).toBe(2);
  });

  it("starts on the default profile and rejects names the app-data store would refuse", async () => {
    const profiles = new ProfileController(memoryDocuments());
    await profiles.init();
    expect(profiles.state.get().active).toBe(DEFAULT_PROFILE);
    await expect(profiles.saveAs("../evil")).rejects.toThrow(/not a valid profile name/);
  });

  it("renames panel ids anywhere in a layout, leaving titles alone", () => {
    expect(renamePanels({ views: ["browser", "mixer"], panels: { browser: { title: "browser" } } }, { browser: "library" }))
      .toEqual({ views: ["library", "mixer"], panels: { library: { title: "library" } } });
  });
});
