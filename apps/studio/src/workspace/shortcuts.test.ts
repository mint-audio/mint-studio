import { afterEach, describe, expect, it } from "vitest";
import { MockEngine } from "../bridge/mockEngine";
import { MockHost } from "../bridge/mockHost";
import { Studio } from "../state/studio";
import { SHORTCUTS, bindShortcuts } from "./shortcuts";

let cleanup: (() => void)[] = [];
afterEach(() => { cleanup.forEach((one) => one()); cleanup = []; });

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));

describe("keyboard shortcuts", () => {
  it("binds each physical key once", () => {
    const codes = SHORTCUTS.map((one) => one.code);
    expect(new Set(codes).size).toBe(codes.length);
  });

  it("plays deck A with X, and ignores the key while typing", async () => {
    const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
    const host = new MockHost({ latencyMs: 0, splitMs: 0 });
    const studio = new Studio({ engine, host });
    studio.start();
    cleanup.push(() => { studio.stop(); engine.dispose(); }, bindShortcuts(studio));
    await wait(5);
    const { tracks } = await host.search("local-files", "");
    await studio.loadTrack(1, "local-files", tracks[0]!);
    await wait(10);
    const input = document.createElement("input");
    document.body.append(input);
    cleanup.push(() => input.remove());
    input.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyX", key: "x", bubbles: true }));
    await wait(5);
    expect(studio.state.get().decks[1].transport.playing).toBe(false);
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyX", key: "x" }));
    await wait(30);
    expect(studio.state.get().decks[1].transport.playing).toBe(true);
  });
});
