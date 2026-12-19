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

/** A deck playing its full mix while its stems split; `loading` settles once they are attached. */
async function mixDeckSplitting() {
  const services = testServices({ splitMs: 120 });
  disposers.push(services.dispose);
  const { studio, mock } = services;
  studio.start();
  await wait((state) => state.connection === "connected", studio);
  const uncached = (await mock.host.search("org.mint.source.local-files", "")).tracks[100]!;
  const loading = studio.loadTrack(1, "org.mint.source.local-files", uncached);
  await wait((state) => state.decks[1].stage === "ready" && state.decks[1].transport.trackHash !== null, studio);
  await studio.command({ cmd: "deck.play", deck: 1 });
  return { studio, loading };
}

describe("Studio: switching a deck to its stems", () => {
  it("attaches the stems under the playing deck: it stays ready and playing, and deck commands meanwhile apply at once", async () => {
    const { studio, loading } = await mixDeckSplitting();
    const stages = new Set<string>();
    const off = studio.state.subscribe(() => stages.add(studio.state.get().decks[1].stage));
    const { epoch } = studio.state.get().decks[1].transport;
    expect(await studio.command({ cmd: "deck.hotcue.set", deck: 1, index: 2, position: { ms: 1000 } })).toBe(true);
    await loading;
    const state = await wait((next) => next.decks[1].transport.stems !== null, studio);
    off();
    expect([...stages]).toEqual(["ready"]);
    expect(state.decks[1].transport).toMatchObject({ playing: true, epoch });
    expect(state.decks[1].cues[2]).toBeCloseTo(1, 3);
    expect(state.decks[1].error).toBeNull();
    expect(state.notice).toBeNull();
  });

  it("clears a deck's last refusal when the stems arrive", async () => {
    const { studio, loading } = await mixDeckSplitting();
    expect(await studio.command({ cmd: "deck.loop.set", deck: 1, beats: 0 })).toBe(false);
    expect(studio.state.get().decks[1].error).not.toBeNull();
    await loading;
    await wait((state) => state.decks[1].transport.stems !== null, studio);
    expect(studio.state.get().decks[1].error).toBeNull();
  });
});
