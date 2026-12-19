import { afterEach, describe, expect, it } from "vitest";
import { preferencesFor } from "../panels/settings/preferences";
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

/** Services whose profile prefers `deck` quantize and `launch` pad quantize, connected. */
async function preferring(deck: boolean, launch: "off" | "beat" | "bar" | "2bars" | "4bars") {
  const services = testServices();
  disposers.push(services.dispose);
  await services.profiles.init();
  const preferences = preferencesFor(services);
  await new Promise<void>((done) => {
    const check = () => { if (preferences.state.get().loaded) { off(); done(); } };
    const off = preferences.state.subscribe(check);
    check();
  });
  await preferences.update((current) => ({ ...current, quantize: { deck, launch } }));
  services.studio.start();
  await wait((state) => state.connection === "connected", services.studio);
  return services;
}

describe("Studio: the quantize preference", () => {
  it("sets the pad grid's launch quantize once the engine is connected", async () => {
    const { studio } = await preferring(true, "4bars");
    await wait((state) => state.controls["grid.quantize"] === "4bars", studio);
  });

  it("starts each newly loaded deck with the preferred quantize, whatever the deck was left with", async () => {
    const { studio, mock } = await preferring(true, "bar");
    const tracks = (await mock.host.search("org.mint.source.local-files", "")).tracks;
    await studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait((state) => state.decks[1].stage === "ready" && state.decks[1].transport.quantize, studio);
    expect(await studio.command({ cmd: "deck.quantize", deck: 1, on: false })).toBe(true);
    await wait((state) => !state.decks[1].transport.quantize, studio);
    await studio.loadTrack(1, "org.mint.source.local-files", tracks[1]!);
    await wait((state) => state.decks[1].stage === "ready" && state.decks[1].transport.quantize, studio);
  });

  it("leaves a deck's quantize off when the profile prefers it off", async () => {
    const { studio, mock } = await preferring(false, "bar");
    const [track] = (await mock.host.search("org.mint.source.local-files", "")).tracks;
    await studio.loadTrack(1, "org.mint.source.local-files", track!);
    await wait((state) => state.decks[1].stage === "ready" && state.decks[1].grid !== null, studio);
    await new Promise((done) => setTimeout(done, 20));
    expect(studio.state.get().decks[1].transport.quantize).toBe(false);
    expect(studio.state.get().controls["deck.1.quantize"]).toBe(false);
  });
});
