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
  it("offers the decks back after the engine drops, and loads them paused where they were", async () => {
    const { services, track } = await playing();
    expect(screen.queryByRole("button", { name: "Restore decks" })).toBeNull();
    services.mock.engine.disconnect("Lost the engine.");
    expect(await screen.findByText("Engine away · deck A will be offered back")).toBeInTheDocument();
    expect(services.studio.state.get().decks[1].stage).toBe("empty");
    services.engine.reconnect();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    await userEvent.setup().click(await screen.findByRole("button", { name: "Restore decks" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.tempoRatio).toBeCloseTo(1.02));
    const deck = services.studio.state.get().decks[1];
    expect(deck.track?.id).toBe(track.id);
    expect(deck.transport.playing).toBe(false);
    expect(deck.transport.positionFrame / deck.transport.sampleRate).toBeCloseTo(42, 0);
    await waitFor(() => expect(screen.queryByRole("group", { name: "Restore decks" })).toBeNull());
  });

  it("can be dismissed, and offers nothing when the decks were empty", async () => {
    const { services } = await playing();
    services.mock.engine.disconnect("Lost the engine.");
    services.engine.reconnect();
    await userEvent.setup().click(await screen.findByRole("button", { name: "Do not restore the decks" }));
    expect(screen.queryByRole("group", { name: "Restore decks" })).toBeNull();
    services.mock.engine.disconnect("Lost the engine again.");
    services.engine.reconnect();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    expect(screen.queryByRole("group", { name: "Restore decks" })).toBeNull();
  });
});
