import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../services";
import type { ClockInfo } from "../state/clock";
import { testServices } from "../testServices";
import { ClockDisplay } from "./ClockDisplay";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function mount() {
  const services = testServices();
  disposers.push(services.dispose);
  await services.profiles.init();
  services.studio.start();
  // A clock following no deck: it runs free.
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  act(() => services.studio.state.update((state) => ({ ...state, clock: { ...(state.clock ?? FREE), source: "deck" as const, masterDeck: null, pinned: false } })));
  render(<ServicesProvider services={services}><ClockDisplay /></ServicesProvider>);
  return services;
}

const FREE: ClockInfo = { bpm: 120, beat: 0, bar: 0, barBeat: 0, beatsPerBar: 4, source: "deck", masterDeck: null, pinned: false, epoch: 0 };

describe("ClockDisplay", () => {
  it("parks a free-running clock in Studio while nothing plays, and counts again once a deck plays", async () => {
    const services = await mount();
    const group = screen.getByRole("group", { name: "Master clock" });
    expect(group).toHaveTextContent("Stopped");
    expect(group.querySelector(".clock-bar")).toHaveTextContent("–.–");
    act(() => services.studio.state.update((state) => ({ ...state, decks: { ...state.decks, 1: { ...state.decks[1], transport: { ...state.decks[1].transport, playing: true } } } })));
    expect(group).toHaveTextContent("Free running");
  });

  it("keeps a free-running clock counting in Booth, where pads launch on it", async () => {
    const services = await mount();
    await act(async () => services.profiles.update({ workspace: "booth" }));
    expect(screen.getByRole("group", { name: "Master clock" })).toHaveTextContent("Free running");
  });
});
