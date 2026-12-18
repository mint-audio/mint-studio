import { afterEach, describe, expect, it } from "vitest";
import { testServices } from "../testServices";
import type { Studio, StudioState } from "./studio";

const wait = (check: (state: StudioState) => boolean, studio: Studio) =>
  new Promise<StudioState>((done, fail) => {
    const timer = setTimeout(() => fail(new Error(`timed out; state ${JSON.stringify(studio.state.get().decks[1].stage)}`)), 2000);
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

const fixtures = (options: { readonly splitMs?: number; readonly clock?: () => number } = { splitMs: 10 }) => {
  const services = testServices(options);
  disposers.push(services.dispose);
  return { engine: services.mock.engine, host: services.mock.host, library: services.mock.library, studio: services.studio };
};

describe("Studio", () => {
  it("connects, then loads a cached track into a ready deck", async () => {
    const { studio, host } = fixtures();
    studio.start();
    await wait((state) => state.connection === "connected" && state.outputAvailable, studio);
    const [track] = (await host.search("org.mint.source.local-files", "")).tracks;
    await studio.loadTrack(1, "org.mint.source.local-files", track!);
    const state = await wait((next) => next.decks[1].stage === "ready", studio);
    expect(state.decks[1].track?.id).toBe(track!.id);
    expect(state.decks[1].transport.durationFrames).toBeGreaterThan(0);
  });

  it("shows a failed deck naming the engine, and retry recovers", async () => {
    const { studio, host, engine } = fixtures();
    studio.start();
    await wait((state) => state.connection === "connected", studio);
    const [track] = (await host.search("org.mint.source.local-files", "")).tracks;
    engine.failNextLoad();
    await studio.loadTrack(1, "org.mint.source.local-files", track!);
    const failed = await wait((state) => state.decks[1].stage === "failed", studio);
    expect(failed.decks[1].failure?.component).toBe("Engine");
    await studio.retryLoad(1);
    await wait((state) => state.decks[1].stage === "ready", studio);
  });

  it("marks the output unavailable when the device is lost and available when it returns", async () => {
    const { studio, engine } = fixtures();
    studio.start();
    await wait((state) => state.outputAvailable, studio);
    engine.loseOutputDevice();
    await wait((state) => !state.outputAvailable, studio);
    engine.restoreOutputDevice();
    await wait((state) => state.outputAvailable, studio);
  });

  it("reports a disconnect with its reason and recovers on reconnect, keeping the queue", async () => {
    const { studio, engine, host } = fixtures();
    studio.start();
    await wait((state) => state.connection === "connected", studio);
    const [track] = (await host.search("org.mint.source.local-files", "")).tracks;
    studio.enqueue("org.mint.source.local-files", track!);
    engine.disconnect("test drop");
    const down = await wait((state) => state.connection === "disconnected", studio);
    expect(down.disconnectReason).toBe("test drop");
    expect(down.queue).toHaveLength(1);
    engine.reconnect();
    await wait((state) => state.connection === "connected", studio);
  });

  it("surfaces a stem split failure from the host on the deck", async () => {
    const { studio, host } = fixtures();
    studio.start();
    await wait((state) => state.connection === "connected", studio);
    const uncached = (await host.search("org.mint.source.local-files", "")).tracks[100]!;
    host.failNextStemJob();
    await studio.loadTrack(2, "org.mint.source.local-files", uncached);
    const state = await wait((next) => next.decks[2].stage === "failed", studio);
    expect(state.decks[2].failure?.message).not.toBe("");
  });

  it("reorders and removes queued songs", async () => {
    const { studio, host } = fixtures();
    const [a, b] = (await host.search("org.mint.source.local-files", "")).tracks;
    studio.enqueue("org.mint.source.local-files", a!);
    studio.enqueue("org.mint.source.local-files", b!);
    const [first, second] = studio.state.get().queue;
    studio.moveQueued(second!.key, -1);
    expect(studio.state.get().queue.map((item) => item.key)).toEqual([second!.key, first!.key]);
    studio.removeQueued(first!.key);
    expect(studio.state.get().queue).toHaveLength(1);
  });
});

describe("live clock and waveforms", () => {
  it("extrapolates the playhead between deck.state events at the deck's tempo", async () => {
    let now = 0;
    const { studio, host } = fixtures({ clock: () => now });
    studio.start();
    await wait((state) => state.connection === "connected", studio);
    const { tracks } = await host.search("org.mint.source.local-files", "");
    await studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await wait((state) => state.decks[1].stage === "ready", studio);
    expect(studio.livePosition(1)).toBe(0);
    await studio.command({ cmd: "deck.play", deck: 1 });
    await studio.command({ cmd: "deck.tempo", deck: 1, ratio: 1.5 });
    const at = studio.livePosition(1);
    now += 100;
    expect(studio.livePosition(1) - at).toBeCloseTo(0.15, 2);
    now += 10_000;
    expect(studio.livePosition(1) - at).toBeCloseTo(0.375, 2);
  });

  it("fetches the waveform of a loaded track once", async () => {
    const { studio, host } = fixtures();
    studio.start();
    await wait((state) => state.connection === "connected", studio);
    const { tracks } = await host.search("org.mint.source.local-files", "");
    await studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    const hash = await wait((state) => state.decks[1].transport.stems !== null, studio).then((state) => state.decks[1].transport.stems!.track_hash);
    await new Promise((done) => setTimeout(done, 20));
    const entry = studio.waveforms.get()[hash];
    expect(entry?.state).toBe("ready");
  });
});
