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

    const routing = screen.getByRole("toolbar", { name: "Stems Deck A slot 2 processes" });
    for (const stem of ["Vocals", "Drums", "Bass"]) {
      await userEvent.click(within(routing).getByRole("button", { name: `${stem} through Deck A slot 2` }));
    }
    await waitFor(() => expect(services.studio.state.get().fx.decks[1][2].stems).toEqual(["rest"]));
    const music = within(routing).getByRole("button", { name: "Music through Deck A slot 2" });
    expect(music).toHaveAttribute("aria-pressed", "true");
    expect(music).toHaveAttribute("aria-disabled", "true");
    expect(within(routing).getByRole("button", { name: "Vocals through Deck A slot 2" })).toHaveAttribute("aria-pressed", "false");
  });

  it("routing chips and Booth's slot choosers are one Tab stop each, with arrows between them", async () => {
    const services = await setup();
    await choose("Deck A slot 1", "Echo");
    const routing = screen.getByRole("toolbar", { name: "Stems Deck A slot 1 processes" });
    const chips = within(routing).getAllByRole("button");
    expect(chips.map((chip) => chip.tabIndex)).toEqual([0, -1, -1, -1]);
    chips[0]!.focus();
    await userEvent.keyboard("{ArrowRight}");
    expect(chips[1]).toHaveFocus();
    expect(chips.map((chip) => chip.tabIndex)).toEqual([-1, 0, -1, -1]);
    await userEvent.keyboard("{End}");
    expect(chips[3]).toHaveFocus();
    await userEvent.keyboard("{ArrowRight}");
    expect(chips[0]).toHaveFocus();
    services.dispose();
    disposers = [];
    document.body.innerHTML = "";

    await setup({ booth: true });
    const rows = await screen.findByRole("toolbar", { name: /^Slots of deck A/ });
    const choosers = within(rows).getAllByRole("button");
    expect(choosers.filter((one) => one.tabIndex === 0)).toHaveLength(1);
    choosers[0]!.focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(choosers[1]).toHaveFocus();
    await userEvent.keyboard("{ArrowUp}{ArrowUp}");
    expect(choosers[choosers.length - 1]).toHaveFocus();
  });

  it("offers echo out on empty slots and echo-out units, saying why it is off, and never on other units in Studio", async () => {
    const services = await setup();
    const release = screen.getByRole("button", { name: /^Echo out, Deck A slot 1/ });
    expect(release).toHaveAttribute("aria-disabled", "true");
    expect(release).toHaveAttribute("data-hint-disabled", "Load a song on the deck first");
    // Labelled in Studio as in Booth: one slot component in both workspaces.
    expect(release).toHaveTextContent("Echo out");
    await choose("Deck A slot 1", "Flanger");
    expect(screen.queryByRole("button", { name: /^Echo out, Deck A slot 1/ })).not.toBeInTheDocument();
    await choose("Deck A slot 1", "Delay");
    await loadDeckA(services);
    const send = vi.spyOn(services.mock.engine, "send");
    await userEvent.click(screen.getByRole("button", { name: /^Echo out, Deck A slot 1/ }));
    await waitFor(() => expect(send).toHaveBeenCalledWith({ cmd: "deck.fx.release", deck: 1, slot: 1 }));
    expect(send.mock.calls.map(([command]) => command.cmd)).toEqual(["deck.fx.on", "deck.fx.release"]);
  });

  it("echo out on an empty slot loads the first echo-out unit, makes it audible and on, then releases, in one press", async () => {
    const services = await setup();
    await loadDeckA(services);
    const send = vi.spyOn(services.mock.engine, "send");
    const release = screen.getByRole("button", { name: /^Echo out, Deck A slot 2/ });
    expect(release).not.toHaveAttribute("aria-disabled");
    await userEvent.click(release);
    await waitFor(() => expect(send).toHaveBeenCalledWith({ cmd: "deck.fx.release", deck: 1, slot: 2 }));
    expect(send.mock.calls.map(([command]) => command.cmd)).toEqual(["deck.fx.unit", "deck.fx.mix", "deck.fx.on", "deck.fx.release"]);
    expect(send).toHaveBeenCalledWith(expect.objectContaining({ cmd: "deck.fx.unit", deck: 1, slot: 2, unit: "echo" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Deck A slot 2 on" })).toHaveAttribute("aria-pressed", "true"));
  });

  it("after echo out, puts the slot back as it was once the deck plays again or loads another song", async () => {
    const services = await setup();
    await loadDeckA(services);
    const setting = () => {
      const state = services.studio.state.get();
      return { unit: state.fx.decks[1][2].unit, on: state.controls["deck.1.fx.2.on"] === true, mix: Number(state.controls["deck.1.fx.2.mix"] ?? 0) };
    };
    const echoOut = async () => {
      await act(async () => { await services.studio.command({ cmd: "deck.play", deck: 1 }); });
      await userEvent.click(screen.getByRole("button", { name: /^Echo out, Deck A slot 2/ }));
      await waitFor(() => expect(services.studio.state.get().decks[1].transport.playing).toBe(false), { timeout: 3000 });
      expect(setting()).toEqual({ unit: "echo", on: true, mix: 0.5 });
    };
    // Playing again ends the tail: the slot goes back to empty, off and dry.
    await echoOut();
    await act(async () => { await services.studio.command({ cmd: "deck.play", deck: 1 }); });
    await waitFor(() => expect(setting()).toEqual({ unit: null, on: false, mix: 0 }));
    // So does loading the next song, with the Effects panel no longer on screen.
    await echoOut();
    const next = (await services.mock.host.search("org.mint.source.local-files", "")).tracks[1]!;
    await act(() => services.studio.loadTrack(1, "org.mint.source.local-files", next));
    await waitFor(() => expect(setting()).toEqual({ unit: null, on: false, mix: 0 }));
  });

  it("leaves a slot the DJ changed after echo out as they set it", async () => {
    const services = await setup();
    await loadDeckA(services);
    await act(async () => { await services.studio.command({ cmd: "deck.play", deck: 1 }); });
    await userEvent.click(screen.getByRole("button", { name: /^Echo out, Deck A slot 2/ }));
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.playing).toBe(false), { timeout: 3000 });
    await waitFor(() => expect(services.studio.state.get().controls["deck.1.fx.2.mix"]).toBe(0.5));
    await act(async () => { await services.commands.run("fx.deck.mix", { deck: 1, slot: 2, mix: 0.8 }); });
    await act(async () => { await services.studio.command({ cmd: "deck.play", deck: 1 }); });
    await act(() => new Promise((done) => setTimeout(done, 50)));
    expect(services.studio.state.get().fx.decks[1][2].unit).toBe("echo");
    expect(services.studio.state.get().controls["deck.1.fx.2.mix"]).toBeCloseTo(0.8);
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

  it("Booth shows the focused deck's slot choosers and the shown slot as the same card as Studio's, larger", async () => {
    const services = await setup({ booth: true });
    const chips = await screen.findByRole("radiogroup", { name: "Effects of deck" });
    expect(within(chips).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
    const slots = screen.getByRole("toolbar", { name: "Slots of deck A and the master" });
    for (const name of ["Deck A slot 1", "Deck A slot 4", "Master slot 1", "Master slot 2"]) {
      expect(within(slots).getByRole("button", { name: new RegExp(`^Show ${name}: Empty$`) })).toBeInTheDocument();
    }
    const first = screen.getByRole("article", { name: "Deck A slot 1" });
    expect(within(first).getByText("Choose an effect, or press Echo out to load one.")).toBeInTheDocument();
    expect(within(first).getByRole("button", { name: "Deck A slot 1 on" })).toHaveAttribute("data-hint-disabled", "Choose an effect first");
    expect(within(first).getByRole("button", { name: /^Echo out, Deck A slot 1/ })).toHaveAttribute("data-hint-disabled", "Load a song on the deck first");

    await userEvent.click(within(slots).getByRole("button", { name: /^Show Deck A slot 2/ }));
    await choose("Deck A slot 2", "Delay");
    const card = screen.getByRole("article", { name: "Deck A slot 2" });
    const time = within(card).getByRole("group", { name: "Time, Deck A slot 2" });
    expect(within(time).getByRole("status")).toHaveTextContent("1/2 beat · 250 ms");
    await userEvent.click(within(time).getByRole("button", { name: "Time up" }));
    await waitFor(() => expect(within(time).getByRole("status")).toHaveTextContent("3/4 beat · 375 ms"));
    expect(within(card).getByRole("slider", { name: "Feedback, Deck A slot 2" })).toBeInTheDocument();
    expect(within(card).getByRole("slider", { name: "Mix, Deck A slot 2" })).toHaveAttribute("aria-valuetext", "Mix, 50% wet");
    expect(within(slots).getByRole("button", { name: "Show Deck A slot 2: Delay, off" })).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(within(card).getByRole("button", { name: "Deck A slot 2 on" }));
    await waitFor(() => expect(within(slots).getByRole("button", { name: "Show Deck A slot 2: Delay, on, mix 50%" })).toBeInTheDocument());

    await choose("Deck A slot 2", "Flanger");
    expect(within(card).getByRole("button", { name: /^Echo out, Deck A slot 2/ })).toHaveAttribute("data-hint-disabled", "Flanger has no echo out: choose an effect marked with the echo icon");

    within(chips).getByRole("radio", { name: "Deck A" }).focus();
    await userEvent.keyboard("{ArrowRight}");
    expect(within(chips).getByRole("radio", { name: "Deck B" })).toHaveAttribute("aria-checked", "true");
    expect(services.view.get().focusDeck).toBe(2);
    expect(screen.getByRole("button", { name: /^Show Deck B slot 1/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Show Deck A slot 1/ })).not.toBeInTheDocument();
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
    expect(screen.getByRole("article", { name: "Deck A slot 1" })).toBeInTheDocument();

    master(2);
    expect(within(chips).getByRole("radio", { name: "Deck B, master" })).toHaveAttribute("aria-checked", "true");
    await userEvent.click(within(chips).getByRole("radio", { name: "Deck A" }));
    master(1);
    master(2);
    expect(within(chips).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("article", { name: "Deck A slot 1" })).toBeInTheDocument();
  });

  it("Booth stays on the echoed deck when the master passes on: echo out keeps deck A's slot and its tail in view", async () => {
    const services = await setup({ booth: true });
    const chips = await screen.findByRole("radiogroup", { name: "Effects of deck" });
    const master = (deck: 1 | 2) => act(() => services.studio.state.update((state) => ({ ...state, clock: { ...state.clock!, masterDeck: deck } })));
    await waitFor(() => expect(services.studio.state.get().clock).not.toBeNull());
    await loadDeckA(services);
    master(1);
    await userEvent.click(screen.getByRole("button", { name: /^Echo out, Deck A slot 1/ }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Deck A slot 1 on" })).toHaveAttribute("aria-pressed", "true"));
    master(2);
    expect(within(chips).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("article", { name: "Deck A slot 1" })).toBeInTheDocument();
  });

  it("Booth keeps a deck whose slot is on in view when the master moves, even without a press in the strip", async () => {
    const services = await setup({ booth: true });
    const chips = await screen.findByRole("radiogroup", { name: "Effects of deck" });
    const master = (deck: 1 | 2) => act(() => services.studio.state.update((state) => ({ ...state, clock: { ...state.clock!, masterDeck: deck } })));
    await waitFor(() => expect(services.studio.state.get().clock).not.toBeNull());
    master(1);
    act(() => services.studio.state.update((state) => ({ ...state, controls: { ...state.controls, "deck.1.fx.3.on": true } })));
    master(2);
    expect(within(chips).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
    act(() => services.studio.state.update((state) => ({ ...state, controls: { ...state.controls, "deck.1.fx.3.on": false } })));
    master(1);
    master(2);
    expect(within(chips).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
  });
});
