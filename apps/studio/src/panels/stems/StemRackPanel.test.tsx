import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { StemRackPanel } from "./StemRackPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function setup(options: { readonly splitMs?: number } = {}) {
  const services = testServices({ splitMs: options.splitMs ?? 0 });
  disposers.push(services.dispose);
  services.commands.start();
  services.studio.start();
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  render(<ServicesProvider services={services}><StemRackPanel /></ServicesProvider>);
  return services;
}

/** Tracks whose stems are not in the cache yet, so loading them splits. */
async function unsplit(services: Awaited<ReturnType<typeof setup>>) {
  const { tracks, stemReady } = await services.host.search("org.mint.source.local-files", "");
  return tracks.filter((track) => !stemReady.has(track.id));
}

async function loadA(services: Awaited<ReturnType<typeof setup>>) {
  const { tracks } = await services.host.search("org.mint.source.local-files", "");
  const track = tracks[0]!;
  await act(async () => { await services.studio.loadTrack(1, "org.mint.source.local-files", track); });
  await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
  return track;
}

const deckA = () => screen.getByRole("region", { name: /^Deck A/ });

describe("stem rack", () => {
  it("shows the model and accelerator, then an empty state per visible deck", async () => {
    await setup();
    expect(await screen.findByText("CUDA")).toBeInTheDocument();
    expect(screen.getByRole("region", { name: /^Deck A:\s*Load a song on deck A$/ })).toHaveAttribute("data-view", "empty");
    expect(screen.getByRole("region", { name: /^Deck B:\s*Load a song on deck B$/ })).toHaveAttribute("data-view", "empty");
  });

  it("shows split progress with its accelerator while a load splits, then a labelled row per stem", async () => {
    const services = await setup({ splitMs: 1200 });
    const [track] = await unsplit(services);
    act(() => void services.studio.loadTrack(1, "org.mint.source.local-files", track!));
    const bar = () => within(deckA()).getByRole("progressbar", { name: "Splitting stems for deck A" });
    await waitFor(() => expect(bar().getAttribute("aria-valuetext")).toMatch(/Splitting · .*CUDA · /));
    // The deck plays its full mix while the split runs, then loads the stems.
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.stems).not.toBeNull(), { timeout: 3000 });
    for (const name of ["Vocals", "Drums", "Bass", "Music"]) {
      expect(within(deckA()).getByRole("slider", { name: `${name} level, deck A` })).toBeInTheDocument();
    }
    expect(within(deckA()).getByText(/^Stems/)).toBeInTheDocument();
  });

  it("kills and solos through the engine, and says which stems are silent", async () => {
    const services = await setup();
    await loadA(services);
    const kill = await within(deckA()).findByRole("button", { name: "Kill Drums, deck A" });
    fireEvent.click(kill);
    await waitFor(() => expect(kill).toHaveAttribute("aria-pressed", "true"));
    expect(within(deckA()).getByText("Killed")).toBeInTheDocument();
    fireEvent.click(within(deckA()).getByRole("button", { name: "Solo Vocals, deck A" }));
    await waitFor(() => expect(within(deckA()).getAllByText("Silent: Vocals solo")).toHaveLength(2));
    expect(services.studio.state.get().controls["deck.1.stem.voice.solo"]).toBe(true);
  });

  it("routes a stem through an effect slot from the row, keeping at least one stem on", async () => {
    const services = await setup();
    await loadA(services);
    await waitFor(() => expect(services.studio.state.get().fx.catalog).not.toBeNull());
    expect(within(deckA()).getByRole("button", { name: "Vocals through deck A slot 1: empty. Choose an effect in Effects first" })).toBeInTheDocument();
    await act(async () => { await services.commands.run("fx.deck.unit", { deck: 1, slot: 1, unit: "echo" }); });
    const vocals = await within(deckA()).findByRole("button", { name: /^Vocals through deck A slot 1: Echo, off/ });
    expect(vocals).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(vocals);
    await waitFor(() => expect(services.studio.state.get().fx.decks[1][1].stems).toEqual(["drums", "bass", "rest"]));
    expect(within(deckA()).getByRole("button", { name: /^Vocals through deck A slot 1/ })).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(within(deckA()).getByRole("button", { name: /^Drums through deck A slot 1/ }));
    await waitFor(() => expect(services.studio.state.get().fx.decks[1][1].stems).toEqual(["bass", "rest"]));
    fireEvent.click(within(deckA()).getByRole("button", { name: /^Bass through deck A slot 1/ }));
    await waitFor(() => expect(services.studio.state.get().fx.decks[1][1].stems).toEqual(["rest"]));
    const last = within(deckA()).getByRole("button", { name: /^Music through deck A slot 1: .*at least one stays on/ });
    expect(last).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(last);
    expect(services.studio.state.get().fx.decks[1][1].stems).toEqual(["rest"]);
  });

  it("gives each stem's effect slots one Tab stop, with arrows between the slots", async () => {
    const services = await setup();
    await loadA(services);
    const bar = within(deckA()).getByRole("toolbar", { name: "Drums effect slots, deck A" });
    const chips = within(bar).getAllByRole("button");
    expect(chips.map((chip) => chip.tabIndex)).toEqual([0, -1, -1, -1]);
    act(() => chips[0]!.focus());
    fireEvent.keyDown(chips[0]!, { key: "ArrowLeft" });
    expect(chips[3]).toHaveFocus();
    expect(chips.map((chip) => chip.tabIndex)).toEqual([-1, -1, -1, 0]);
    fireEvent.keyDown(chips[3]!, { key: "Home" });
    expect(chips[0]).toHaveFocus();
    fireEvent.keyDown(chips[0]!, { key: "ArrowRight" });
    expect(chips[1]).toHaveAccessibleName("Drums through deck A slot 2: empty. Choose an effect in Effects first");
    expect(chips[1]).toHaveFocus();
  });

  it("draws the level as a fader resting on its 0 dB mark", async () => {
    const services = await setup();
    await loadA(services);
    const fader = within(deckA()).getByRole("slider", { name: "Bass level, deck A" });
    expect(fader).toHaveClass("studio-slider-fader");
    expect(fader).toHaveAttribute("aria-valuetext", "Bass, 0.0 dB");
    const unity = fader.parentElement!.querySelector<HTMLElement>(".rack-unity")!;
    const cap = fader.querySelector<HTMLElement>(".studio-slider-cap")!;
    expect(unity.style.left).toBe(cap.style.left);
  });

  it("keeps the full mix when the split fails, names the splitter and its device, and retries the split", async () => {
    const services = await setup();
    services.mock.host.failNextStemJob();
    const [track] = await unsplit(services);
    await act(async () => { await services.studio.loadTrack(1, "org.mint.source.local-files", track!); });
    const alert = await within(deckA()).findByRole("alert");
    expect(alert).toHaveTextContent(/Deck A stems could not be split/);
    expect(alert).toHaveTextContent(/Stem splitter: Ran out of GPU memory .* on NVIDIA/);
    expect(alert).toHaveTextContent(/keeps playing its full mix/);
    fireEvent.click(within(alert).getByRole("button", { name: "Retry split" }));
    fireEvent.click(await within(deckA()).findByRole("button", { name: "Switch to stems" }, { timeout: 3000 }));
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.stems).not.toBeNull());
  });

  it("is unavailable without an installed stem model, and points to Setup", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    services.mock.setup.setDemoState("not_installed");
    render(<ServicesProvider services={services}><StemRackPanel /></ServicesProvider>);
    expect(await screen.findByText("No stem model is installed.")).toBeInTheDocument();
    expect(screen.getByText("Not installed")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open Setup" })).toBeInTheDocument();
  });

  it("plays a mix-only deck as the full mix, splits it, and swaps to stem rows once the deck reloads", async () => {
    const services = await setup({ splitMs: 120 });
    const track = await loadA(services);
    // The engine loads deck A from the mix file (protocol 1.2 `mix`): it plays without stems.
    await act(async () => {
      await services.studio.command({ cmd: "deck.load", deck: 1, track: { plugin_id: "org.mint.source.local-files", track_id: track.id }, mix: { path: "/music/demo.wav", track_hash: "ab".repeat(32) }, prepare: true });
    });
    expect(await within(deckA()).findByText("Playing the full mix")).toBeInTheDocument();
    expect(within(deckA()).getByRole("slider", { name: "Vocals level, deck A" })).toHaveAttribute("aria-disabled", "true");
    expect(within(deckA()).getByRole("button", { name: "Kill Vocals, deck A" })).toBeDisabled();
    fireEvent.click(within(deckA()).getByRole("button", { name: "Split stems" }));
    expect(await within(deckA()).findByText("Playing the full mix while its stems split")).toBeInTheDocument();
    const swap = await within(deckA()).findByRole("button", { name: "Switch to stems" }, { timeout: 3000 });
    fireEvent.click(swap);
    await waitFor(() => expect(within(deckA()).getByRole("button", { name: "Kill Vocals, deck A" })).toBeEnabled(), { timeout: 3000 });
    expect(within(deckA()).queryByText("Playing the full mix")).not.toBeInTheDocument();
  });
});
