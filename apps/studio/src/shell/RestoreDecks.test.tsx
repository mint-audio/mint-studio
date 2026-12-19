import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { RestoreDecks } from "./RestoreDecks";

const SOURCE = "org.mint.source.local-files";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function playing() {
  const services = testServices();
  disposers.push(services.dispose);
  services.studio.start();
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  render(<ServicesProvider services={services}><RestoreDecks /></ServicesProvider>);
  const { tracks } = await services.host.search(SOURCE, "");
  await services.studio.loadTrack(1, SOURCE, tracks[0]!);
  await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
  await services.studio.command({ cmd: "deck.seek", deck: 1, to: { frame: 48_000 * 42 } });
  await services.studio.command({ cmd: "deck.tempo", deck: 1, ratio: 1.02 });
  await waitFor(() => expect(services.studio.state.get().decks[1].transport.tempoRatio).toBeCloseTo(1.02));
  return { services, track: tracks[0]! };
}

describe("RestoreDecks", () => {
  it("says what comes back while the engine is away, then puts the decks and the mixer back by themselves, paused", async () => {
    const { services, track } = await playing();
    await services.studio.command({ cmd: "mixer.crossfader", value: -0.6 });
    await waitFor(() => expect(services.studio.state.get().controls["mixer.crossfader"]).toBeCloseTo(-0.6));
    expect(screen.queryByRole("group", { name: "Restore decks" })).toBeNull();
    services.mock.engine.disconnect("Lost the engine.");
    expect(await screen.findByText("Engine away · deck A comes back paused when it returns")).toBeInTheDocument();
    expect(services.studio.state.get().decks[1].stage).toBe("empty");
    services.engine.reconnect();
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.tempoRatio).toBeCloseTo(1.02));
    const deck = services.studio.state.get().decks[1];
    expect(deck.track?.id).toBe(track.id);
    expect(deck.transport.playing).toBe(false);
    expect(deck.transport.positionFrame / deck.transport.sampleRate).toBeCloseTo(42, 0);
    await waitFor(() => expect(services.studio.state.get().controls["mixer.crossfader"]).toBeCloseTo(-0.6));
    await waitFor(() => expect(screen.queryByRole("group", { name: "Restore decks" })).toBeNull());
  });

  it("puts a loop back with the length asked for", async () => {
    const { services } = await playing();
    await services.studio.command({ cmd: "deck.loop.set", deck: 1, beats: 8, enable: false });
    await waitFor(() => expect(services.studio.state.get().controls["deck.1.loop.beats"]).toBeCloseTo(8));
    const before = services.studio.state.get().decks[1].transport.loop!;
    services.mock.engine.disconnect("Lost the engine.");
    services.engine.reconnect();
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.loop).not.toBeNull());
    const after = services.studio.state.get().decks[1].transport.loop!;
    expect(after.active).toBe(false);
    expect(after.startBeat).toBeCloseTo(before.startBeat, 3);
    expect(after.endBeat - after.startBeat).toBeCloseTo(8, 3);
  });

  it("puts the effect units back in their slots with their mix and parameters, switched off", async () => {
    const { services } = await playing();
    for (const command of [
      { cmd: "deck.fx.unit", deck: 1, slot: 2, unit: "echo" }, { cmd: "deck.fx.mix", deck: 1, slot: 2, mix: 0.7 }, { cmd: "deck.fx.on", deck: 1, slot: 2, on: true },
      { cmd: "fx.master.unit", slot: 1, unit: "echo" },
    ] as const) expect(await services.studio.command(command)).toBe(true);
    await waitFor(() => expect(services.studio.state.get().controls["deck.1.fx.2.on"]).toBe(true));
    services.mock.engine.disconnect("Lost the engine.");
    services.engine.reconnect();
    await waitFor(() => expect(services.studio.state.get().fx.decks[1][2].unit).toBe("echo"));
    await waitFor(() => expect(services.studio.state.get().controls["deck.1.fx.2.mix"]).toBeCloseTo(0.7));
    expect(services.studio.state.get().fx.master[1].unit).toBe("echo");
    expect(services.studio.state.get().controls["deck.1.fx.2.on"]).not.toBe(true);
  });

  it("can be declined while the engine is away, and offers nothing when the decks were empty", async () => {
    const { services } = await playing();
    services.mock.engine.disconnect("Lost the engine.");
    await userEvent.setup().click(await screen.findByRole("button", { name: "Do not restore the decks" }));
    expect(screen.queryByRole("group", { name: "Restore decks" })).toBeNull();
    services.engine.reconnect();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(services.studio.state.get().decks[1].stage).toBe("empty");
    services.mock.engine.disconnect("Lost the engine again.");
    services.engine.reconnect();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    expect(screen.queryByRole("group", { name: "Restore decks" })).toBeNull();
  });
});
