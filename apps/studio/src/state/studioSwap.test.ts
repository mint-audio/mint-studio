import { afterEach, describe, expect, it } from "vitest";
import { testServices } from "../testServices";
import type { Studio, StudioState } from "./studio";

const wait = (check: (state: StudioState) => boolean, studio: Studio) =>
  new Promise<StudioState>((done, fail) => {
    const timer = setTimeout(() => fail(new Error("timed out")), 2000);
    const test = () => {
      if (!check(studio.state.get())) return;
      clearTimeout(timer);
      off();
      done(studio.state.get());
    };
    const off = studio.state.subscribe(test);
    test();
  });

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

/** A deck playing its full mix, paused, with its stems split and waiting (`stemsReady`). */
async function mixDeckWithStemsReady() {
  const services = testServices({ splitMs: 120 });
  disposers.push(services.dispose);
  const { studio, mock } = services;
  studio.start();
  await wait((state) => state.connection === "connected", studio);
  const uncached = (await mock.host.search("org.mint.source.local-files", "")).tracks[100]!;
  const loading = studio.loadTrack(1, "org.mint.source.local-files", uncached);
  await wait((state) => state.decks[1].stage === "ready" && state.decks[1].transport.trackHash !== null, studio);
  await studio.command({ cmd: "deck.play", deck: 1 });
  await loading;
  await wait((state) => state.decks[1].stemsReady !== null, studio);
  await studio.command({ cmd: "deck.pause", deck: 1 });
  return { studio, engine: mock.engine };
}

describe("Studio: switching a deck to its stems", () => {
  it("keeps the deck ready at its position, and deck commands sent meanwhile wait for the new load instead of being refused", async () => {
    const { studio } = await mixDeckWithStemsReady();
    const stages = new Set<string>();
    const off = studio.state.subscribe(() => stages.add(studio.state.get().decks[1].stage));
    const { positionFrame, sampleRate } = studio.state.get().decks[1].transport;
    const swapping = studio.swapToStems(1);
    // Sent while the engine has no track on the deck: it waits for `deck.ready`, then sets the cue.
    const cue = studio.command({ cmd: "deck.hotcue.set", deck: 1, index: 2, position: { ms: 1000 } });
    expect(await swapping).toBe(true);
    expect(await cue).toBe(true);
    off();
    const state = await wait((next) => next.decks[1].transport.stems !== null, studio);
    expect([...stages]).toEqual(["ready"]);
    // Where it stood, to the millisecond `deck.load start` carries.
    expect(Math.abs(state.decks[1].transport.positionFrame - positionFrame)).toBeLessThanOrEqual(sampleRate / 1000);
    expect(state.decks[1].error).toBeNull();
    expect(state.notice).toBeNull();
  });

  it("clears a deck's last refusal when a load arrives", async () => {
    const { studio } = await mixDeckWithStemsReady();
    expect(await studio.command({ cmd: "deck.loop.set", deck: 1, beats: 0 })).toBe(false);
    expect(studio.state.get().decks[1].error).not.toBeNull();
    await studio.swapToStems(1);
    await wait((state) => state.decks[1].transport.stems !== null, studio);
    expect(studio.state.get().decks[1].error).toBeNull();
  });
});
