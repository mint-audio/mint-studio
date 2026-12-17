import { describe, expect, it } from "vitest";
import { browserDocumentStore } from "../storage/documentStore";
import { DEFAULT_PROFILE, ProfileController } from "./profiles";

const memory = () => {
  const data = new Map<string, string>();
  return browserDocumentStore({
    getItem: (key) => data.get(key) ?? null, setItem: (key, value) => void data.set(key, value), removeItem: (key) => void data.delete(key),
    key: (at) => [...data.keys()][at] ?? null, get length() { return data.size; },
  });
};

describe("ProfileController", () => {
  it("saves a layout and reads it back after a restart", async () => {
    const documents = memory();
    const first = new ProfileController(documents);
    await first.init();
    await first.save("Stage", { grid: 1 });
    await first.activate("Stage");

    const second = new ProfileController(documents);
    await second.init();
    expect(second.state.get()).toMatchObject({ names: ["Stage"], active: "Stage" });
    expect(await second.load("Stage")).toEqual({ grid: 1 });
  });

  it("falls back to the default layout and says why when a profile is corrupt", async () => {
    const documents = memory();
    await documents.write("profiles", "Broken", "{not json");
    const profiles = new ProfileController(documents);
    await profiles.init();
    expect(await profiles.load("Broken")).toBeNull();
    expect(profiles.state.get().problem).toContain("Broken");
    expect(profiles.state.get().active).toBe(DEFAULT_PROFILE);
  });

  it("rejects names the app-data store would refuse", async () => {
    const profiles = new ProfileController(memory());
    await expect(profiles.save("../evil", {})).rejects.toThrow(/not a valid profile name/);
  });
});
