import { describe, expect, it } from "vitest";
import { commonFolder, mapFolder } from "./relinkPaths";

describe("relinking moved files", () => {
  it("finds the folder every missing file was in", () => {
    expect(commonFolder(["D:\\Music\\House\\a.mp3", "d:\\music\\Techno\\b.mp3"])).toBe("D:\\Music");
    expect(commonFolder(["/Users/dj/Music/a.mp3", "/Users/dj/Music/b.mp3"])).toBe("/Users/dj/Music");
    expect(commonFolder(["/a/x.mp3", "D:/b/y.mp3"])).toBe("");
    expect(commonFolder([])).toBe("");
  });

  it("swaps the old folder for the new one by whole folder names, either separator", () => {
    expect(mapFolder("D:\\Music\\House\\a.mp3", "d:/music", "/Volumes/Music")).toBe("/Volumes/Music/House/a.mp3");
    expect(mapFolder("/Users/dj/Music/a.mp3", "/Users/dj/Music/", "E:\\Tracks")).toBe("E:\\Tracks\\a.mp3");
    expect(mapFolder("D:\\Musical\\a.mp3", "D:\\Music", "/x")).toBeNull();
    expect(mapFolder("D:\\Music", "D:\\Music", "/x")).toBeNull();
    expect(mapFolder("D:\\Music\\a.mp3", "  ", "/x")).toBeNull();
  });
});
