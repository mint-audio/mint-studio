import { MINT_THEME } from "@mint-studio/theme";
import { describe, expect, it } from "vitest";
import { browserDocumentStore } from "../storage/documentStore";
import { ThemeController } from "./themeController";

const memory = () => {
  const data = new Map<string, string>();
  return browserDocumentStore({
    getItem: (key) => data.get(key) ?? null, setItem: (key, value) => void data.set(key, value), removeItem: (key) => void data.delete(key),
    key: (at) => [...data.keys()][at] ?? null, get length() { return data.size; },
  });
};
const media = (matches: boolean) => ({ matches, addEventListener: () => undefined, removeEventListener: () => undefined });
const custom = JSON.stringify({ v: 1, name: "Night", colors: { accent: "#ff8800" } });

describe("ThemeController", () => {
  it("applies Mint's tokens to the root and honors reduced motion", async () => {
    const root = document.createElement("div");
    const controller = new ThemeController(memory(), root, media(true));
    await controller.init();
    expect(root.style.getPropertyValue("--studio-accent")).toBe(MINT_THEME.colors.accent);
    expect(root.style.getPropertyValue("--studio-motion-base")).toBe("0ms");
    expect(root.dataset["reducedMotion"]).toBe("true");
    controller.dispose();
  });

  it("installs a theme, restores it on the next start, and returns to Mint when it is removed", async () => {
    const documents = memory();
    const root = document.createElement("div");
    const first = new ThemeController(documents, root, media(false));
    await first.init();
    expect(await first.install(custom)).toBeNull();
    expect(root.style.getPropertyValue("--studio-accent")).toBe("#ff8800");
    first.dispose();

    const second = new ThemeController(documents, root, media(false));
    await second.init();
    expect(second.state.get().active).toBe("Night");
    await second.uninstall("Night");
    expect(second.state.get().active).toBe(MINT_THEME.name);
    second.dispose();
  });

  it("rejects a broken theme document and keeps the current theme", async () => {
    const controller = new ThemeController(memory(), document.createElement("div"), media(false));
    await controller.init();
    expect(await controller.install("{nope")).toEqual(expect.any(String));
    expect(controller.state.get().active).toBe(MINT_THEME.name);
    controller.dispose();
  });
});
