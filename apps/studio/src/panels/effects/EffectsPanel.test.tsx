import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { EngineCommandError } from "../../bridge/engine";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { EffectsPanel } from "./EffectsPanel";

let disposers: (() => void)[] = [];
afterEach(() => {
  disposers.forEach((dispose) => dispose());
  disposers = [];
});

async function setup(options: { readonly booth?: boolean; readonly start?: boolean } = {}) {
  const services = testServices();
  disposers.push(services.dispose);
  if (options.booth) await services.profiles.update({ workspace: "booth" });
  render(<ServicesProvider services={services}><EffectsPanel /></ServicesProvider>);
  if (options.start !== false) {
    services.studio.start();
    await screen.findByRole("article", { name: "Deck A slot 1" }).catch(() => undefined);
  }
  return services;
}

async function loadDeckA(services: Awaited<ReturnType<typeof setup>>) {
  const [track] = (await services.mock.host.search("org.mint.source.local-files", "")).tracks;
  await act(() => services.studio.loadTrack(1, "org.mint.source.local-files", track!));
  await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
}

async function choose(slot: string, unit: string) {
  await userEvent.click(screen.getByRole("button", { name: new RegExp(`^${slot} effect`) }));
  await userEvent.click(within(screen.getByRole("listbox", { name: `Effects for ${slot}` })).getByRole("option", { name: new RegExp(`^${unit}`) }));
}

describe("Effects panel", () => {
  it("is pending while the engine connects, then lists every visible deck's slots and the master slots", async () => {
    const services = await setup({ start: false });
    expect(screen.getByText("Connecting to the engine")).toBeInTheDocument();
    services.studio.start();
    expect(await screen.findByRole("article", { name: "Deck A slot 1" })).toBeInTheDocument();
    for (const name of ["Deck A slot 4", "Deck B slot 4", "Master slot 1", "Master slot 2"]) expect(screen.getByRole("article", { name })).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "Deck C slot 1" })).not.toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: /effect: none$/ })).toHaveLength(10);
  });

  it("shows pending until the catalog arrives and unavailable without the fx_catalog feature", async () => {
    const services = await setup();
    act(() => services.studio.state.update((state) => ({ ...state, fx: { ...state.fx, catalog: null } })));
    expect(screen.getByText("Asking the engine for its effects")).toBeInTheDocument();
    act(() => services.studio.state.update((state) => ({ ...state, features: state.features.filter((one) => one !== "fx_catalog") })));
    expect(screen.getByText("This engine does not support effects")).toBeInTheDocument();
  });

  it("renders a chosen unit's parameters from the catalog, with units, fractions and milliseconds", async () => {
    await setup();
    await choose("Deck A slot 1", "Echo");
    const slot = screen.getByRole("article", { name: "Deck A slot 1" });
    expect(within(slot).getByRole("button", { name: "Deck A slot 1 effect: Echo" })).toBeInTheDocument();
    const time = within(slot).getByRole("radiogroup", { name: "Time, Deck A slot 1" });
    expect(within(time).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["1/8", "1/4", "1/2", "3/4", "1", "2"]);
    expect(within(time).getByRole("radio", { checked: true })).toHaveTextContent("1/2");
    expect(within(slot).getByText("1/2 beat · 250 ms")).toBeInTheDocument();
    expect(within(slot).getByRole("slider", { name: "Feedback, Deck A slot 1" })).toHaveAttribute("aria-valuetext", "Feedback, 50 percent");
    expect(within(slot).getByRole("slider", { name: "Mix, Deck A slot 1" })).toHaveAttribute("aria-valuetext", "Mix, 50% wet");

    await userEvent.click(within(time).getByRole("radio", { name: /^1\/4 beat/ }));
    await waitFor(() => expect(within(time).getByRole("radio", { checked: true })).toHaveTextContent("1/4"));
    await userEvent.keyboard("{ArrowRight}");
    await waitFor(() => expect(within(time).getByRole("radio", { checked: true })).toHaveTextContent("1/2"));
  });

  it("switches a slot on, routes stems, and keeps at least one stem on", async () => {
    const services = await setup();
    const on = screen.getByRole("button", { name: "Deck A slot 2 on" });
    expect(on).toHaveAttribute("aria-disabled", "true");
    await choose("Deck A slot 2", "Flanger");
    await userEvent.click(on);
    await waitFor(() => expect(on).toHaveAttribute("aria-pressed", "true"));
    expect(on).toHaveTextContent("On");

    const routing = screen.getByRole("group", { name: "Stems Deck A slot 2 processes" });
    for (const stem of ["Vocals", "Drums", "Bass"]) {
      await userEvent.click(within(routing).getByRole("button", { name: `${stem} through Deck A slot 2` }));
    }
    await waitFor(() => expect(services.studio.state.get().fx.decks[1][2].stems).toEqual(["rest"]));
    const music = within(routing).getByRole("button", { name: "Music through Deck A slot 2" });
    expect(music).toHaveAttribute("aria-pressed", "true");
    expect(music).toHaveAttribute("aria-disabled", "true");
    expect(within(routing).getByRole("button", { name: "Vocals through Deck A slot 2" })).toHaveAttribute("aria-pressed", "false");
  });

  it("offers echo out only for release units, enabled while the slot is on and the deck has a song", async () => {
    const services = await setup();
    await choose("Deck A slot 1", "Flanger");
    expect(screen.queryByRole("button", { name: /^Echo out, Deck A slot 1/ })).not.toBeInTheDocument();
    await choose("Deck A slot 1", "Echo");
    const release = screen.getByRole("button", { name: /^Echo out, Deck A slot 1/ });
    expect(release).toHaveAttribute("aria-disabled", "true");
    await loadDeckA(services);
    await userEvent.click(screen.getByRole("button", { name: "Deck A slot 1 on" }));
    await waitFor(() => expect(release).not.toHaveAttribute("aria-disabled"));
    const send = vi.spyOn(services.mock.engine, "send");
    await userEvent.click(release);
    expect(send).toHaveBeenCalledWith({ cmd: "deck.fx.release", deck: 1, slot: 1 });
  });

  it("shows a refused command on the slot's line and a unit the catalog lacks as unavailable", async () => {
    const services = await setup();
    vi.spyOn(services.mock.engine, "send").mockRejectedValueOnce(new EngineCommandError("invalid_value", "There is no effect \"echo\".", 2));
    await choose("Deck B slot 3", "Echo");
    const slot = screen.getByRole("article", { name: "Deck B slot 3" });
    expect(await within(slot).findByText("There is no effect \"echo\".")).toBeInTheDocument();
    expect(within(slot).getByRole("button", { name: "Deck B slot 3 effect: none" })).toBeInTheDocument();

    await choose("Deck B slot 3", "Gate");
    await waitFor(() => expect(within(slot).queryByText("There is no effect \"echo\".")).not.toBeInTheDocument());
    act(() => services.studio.state.update((state) => ({ ...state, fx: { ...state.fx, master: { ...state.fx.master, 2: { unit: "plugin-shimmer" } } } })));
    const master = screen.getByRole("article", { name: "Master slot 2" });
    expect(within(master).getByText(/has no “plugin-shimmer”/)).toBeInTheDocument();
    await userEvent.click(within(master).getByRole("button", { name: "Clear slot" }));
    await waitFor(() => expect(within(master).getByRole("button", { name: "Master slot 2 effect: none" })).toBeInTheDocument());
  });

  it("keeps an effect audible: a chosen unit starts at 50 % mix and On brings a dry slot back to 50 %", async () => {
    const services = await setup();
    const send = vi.spyOn(services.mock.engine, "send");
    await choose("Deck A slot 2", "Flanger");
    const mix = screen.getByRole("slider", { name: "Mix, Deck A slot 2" });
    await waitFor(() => expect(mix).toHaveAttribute("aria-valuetext", "Mix, 50% wet"));
    mix.focus();
    await userEvent.keyboard("{Home}");
    await waitFor(() => expect(mix).toHaveAttribute("aria-valuetext", "Mix, 0% wet"));
    send.mockClear();
    await userEvent.click(screen.getByRole("button", { name: "Deck A slot 2 on" }));
    await waitFor(() => expect(mix).toHaveAttribute("aria-valuetext", "Mix, 50% wet"));
    expect(send.mock.calls.map(([command]) => command.cmd)).toEqual(["deck.fx.mix", "deck.fx.on"]);
  });

  it("marks units with echo out by an icon whose name says so", async () => {
    await setup();
    await userEvent.click(screen.getByRole("button", { name: "Deck A slot 1 effect: none" }));
    const list = screen.getByRole("listbox", { name: "Effects for Deck A slot 1" });
    expect(within(list).getByRole("option", { name: "Echo, has echo out" })).toBeInTheDocument();
    expect(within(list).getByRole("option", { name: "Flanger" })).toBeInTheDocument();
    expect(within(list).queryByText("Echo out")).not.toBeInTheDocument();
  });

  it("closes the unit picker with Escape and returns focus to its button", async () => {
    await setup();
    const button = screen.getByRole("button", { name: "Deck A slot 3 effect: none" });
    await userEvent.click(button);
    expect(screen.getByRole("listbox", { name: "Effects for Deck A slot 3" })).toBeInTheDocument();
    await userEvent.keyboard("{ArrowDown}{ArrowDown}");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(button).toHaveFocus();
    await userEvent.click(button);
    await userEvent.keyboard("{ArrowDown}{Enter}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Deck A slot 3 effect: Echo" })).toBeInTheDocument());
  });

  it("Booth shows the focused deck's slots and the master slots, with the shown slot's parameters", async () => {
    const services = await setup({ booth: true });
    const chips = await screen.findByRole("radiogroup", { name: "Effects of deck" });
    expect(within(chips).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
    for (const name of ["Deck A slot 1", "Deck A slot 4", "Master slot 1", "Master slot 2"]) expect(screen.getByRole("group", { name })).toBeInTheDocument();
    await choose("Deck A slot 2", "Delay");
    await userEvent.click(screen.getByRole("button", { name: "Show parameters of Deck A slot 2" }));
    const detail = screen.getByRole("region", { name: "Deck A slot 2 parameters" });
    const time = within(detail).getByRole("group", { name: "Time, Deck A slot 2" });
    expect(within(time).getByRole("status")).toHaveTextContent("1/2 beat · 250 ms");
    await userEvent.click(within(time).getByRole("button", { name: "Time up" }));
    await waitFor(() => expect(within(time).getByRole("status")).toHaveTextContent("3/4 beat · 375 ms"));
    expect(within(detail).getByRole("button", { name: /^Echo out, Deck A slot 2/ })).toHaveAttribute("aria-disabled", "true");
    expect(within(detail).getByRole("slider", { name: "Feedback, Deck A slot 2" })).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Mix, Deck A slot 2" })).toHaveAttribute("aria-valuetext", "Mix, 50% wet");

    within(chips).getByRole("radio", { name: "Deck A" }).focus();
    await userEvent.keyboard("{ArrowRight}");
    expect(within(chips).getByRole("radio", { name: "Deck B" })).toHaveAttribute("aria-checked", "true");
    expect(services.view.get().focusDeck).toBe(2);
    expect(screen.getByRole("group", { name: "Deck B slot 1" })).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Deck A slot 1" })).not.toBeInTheDocument();
  });

  it("Booth follows the master deck until a chip is chosen, and focusing or loading another deck never moves it", async () => {
    const services = await setup({ booth: true });
    const chips = await screen.findByRole("radiogroup", { name: "Effects of deck" });
    const master = (deck: 1 | 2) => act(() => services.studio.state.update((state) => ({ ...state, clock: { ...state.clock!, masterDeck: deck } })));
    await waitFor(() => expect(services.studio.state.get().clock).not.toBeNull());
    await loadDeckA(services);
    master(1);
    act(() => services.view.update((view) => ({ ...view, focusDeck: 2 })));
    expect(within(chips).getByRole("radio", { name: "Deck A, master" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("group", { name: "Deck A slot 1" })).toBeInTheDocument();

    master(2);
    expect(within(chips).getByRole("radio", { name: "Deck B, master" })).toHaveAttribute("aria-checked", "true");
    await userEvent.click(within(chips).getByRole("radio", { name: "Deck A" }));
    master(1);
    master(2);
    expect(within(chips).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("group", { name: "Deck A slot 1" })).toBeInTheDocument();
  });
});
