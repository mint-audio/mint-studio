import { afterEach, describe, expect, it } from "vitest";
import { preferencesFor } from "./panels/settings/preferences";
import { startServices } from "./services.factory";
import { testServices } from "./testServices";

const LOCAL = "org.mint.source.local-files";
let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

const until = async (check: () => boolean, ms = 2000) => {
  const end = Date.now() + ms;
  while (!check()) {
    if (Date.now() > end) throw new Error("timed out");
    await new Promise((done) => setTimeout(done, 5));
  }
};

async function started() {
  const services = testServices();
  await services.profiles.init();
  const stop = startServices(services);
  disposers.push(() => { stop(); services.dispose(); });
  await until(() => services.studio.state.get().connection === "connected");
  return services;
}

describe("startServices", () => {
  it("tells the command executor the workspace at start and on every change", async () => {
    const services = await started();
    expect(services.mock.control.workspace).toBe("studio");
    await services.profiles.update({ workspace: "booth" });
    expect(services.mock.control.workspace).toBe("booth");
    await services.profiles.update({ workspace: "studio" });
    expect(services.mock.control.workspace).toBe("studio");
  });

  it("runs a controller command that binds UI state through the executor, on the focused deck", async () => {
    const services = await started();
    const track = (await services.host.search(LOCAL, "")).tracks[0]!;
    await services.studio.loadTrack(2, LOCAL, track);
    await until(() => services.studio.state.get().decks[2].transport.stems !== null && services.studio.state.get().decks[2].stage === "ready");
    services.view.update((view) => ({ ...view, focusDeck: 2 }));
    services.mock.host.hardware.notify({ type: "command", mapping: "Fictional DJ-2", binding: "play", command: "deck.play", params: { deck: { $from: "focus.deck" } }, needsBinding: true });
    await until(() => services.studio.state.get().decks[2].transport.playing);
  });

  it("says when a controller command has nothing to bind to, and leaves ones the shell ran alone", async () => {
    const services = await started();
    services.mock.host.hardware.notify({ type: "command", mapping: "Fictional DJ-2", binding: "play", command: "deck.play", params: { deck: 1 }, needsBinding: false });
    expect(services.studio.state.get().notice).toBeNull();
    services.mock.host.hardware.notify({ type: "command", mapping: "Fictional DJ-2", binding: "play", command: "deck.play", params: { deck: { $from: "focus.deck" } }, needsBinding: true });
    expect(services.studio.state.get().notice).toEqual({ component: "Fictional DJ-2", message: "deck.play needs a focused deck or a selected track first." });
  });

  it("loads with the auto-gain trim only while the preference is on", async () => {
    const services = await started();
    const tracks = (await services.host.search(LOCAL, "")).tracks;
    await services.studio.loadTrack(1, LOCAL, tracks[0]!);
    await until(() => services.studio.state.get().decks[1].transport.stems !== null && services.studio.state.get().decks[1].stage === "ready");
    const analysed = services.studio.state.get().decks[1];
    expect(analysed.transport.trimDb).not.toBe(0);
    await preferencesFor(services).update((current) => ({ ...current, autoGain: { ...current.autoGain, on: false } }));
    await services.studio.loadTrack(1, LOCAL, tracks[0]!);
    await until(() => services.studio.state.get().decks[1].transport.epoch > analysed.transport.epoch && services.studio.state.get().decks[1].stage === "ready");
    expect(services.studio.state.get().decks[1].transport.trimDb).toBe(0);
  });
});
