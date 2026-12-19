import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockEngine } from "../../bridge/mockEngine";
import { MockHost } from "../../bridge/mockHost";
import { createMockBridges } from "../../bridge";
import { analysisResultOf, demoCatalog } from "../../bridge/mock/catalog";
import { ServicesProvider, type Services } from "../../services";
import { createServices } from "../../services.factory";
import { ThemeController } from "../../theme/themeController";
import { memoryDocuments, testServices } from "../../testServices";
import { HintProvider, ShellHints } from "../../shell/hints";
import { ProfileController } from "../../workspace/profiles";
import { MixerMeter } from "./MixerMeter";
import { mixerPages } from "./mixerModel";
import { MixerPanel } from "./MixerPanel";
import { panel } from "./index";

const LOCAL = "org.mint.source.local-files";

let disposers: (() => void)[] = [];
afterEach(() => {
  disposers.forEach((dispose) => dispose());
  disposers = [];
  mixerPages.set({ studio: "eq", booth: "eq" });
});

function setup() {
  const services = testServices();
  disposers.push(services.dispose);
  return services;
}

function show(services: Services) {
  return render(<ServicesProvider services={services}><MixerPanel /></ServicesProvider>);
}

async function connected() {
  const services = setup();
  services.studio.start();
  const view = show(services);
  await screen.findByRole("button", { name: /^Mixer page: / });
  return Object.assign(services, { view });
}

/** Chooses a mixer page from the page menu below the strips. */
async function choosePage(title: string | RegExp) {
  await userEvent.click(screen.getByRole("button", { name: /^Mixer page: / }));
  await userEvent.click(await screen.findByRole("menuitemradio", { name: title }));
}

async function loadDeck(services: Services, deck: 1 | 2) {
  const { tracks } = await services.host.search(LOCAL, "");
  await act(async () => { await services.studio.loadTrack(deck, LOCAL, tracks[deck]!); });
  await waitFor(() => expect(services.studio.state.get().decks[deck].stage).toBe("ready"));
}

const frames = (count: number) => act(async () => {
  for (let at = 0; at < count; at += 1) await new Promise((done) => requestAnimationFrame(() => done(undefined)));
});

describe("mixer meter", () => {
  it("touches the page only when a figure changes, so a steady or silent meter writes nothing", async () => {
    const services = setup();
    const { container } = render(<ServicesProvider services={services}><MixerMeter pick={(frame) => frame?.master} /></ServicesProvider>);
    const frame = (peak: [number, number]) => ({ master: peak, cue: [0, 0] as [number, number], decks: {}, rows: {} });
    act(() => services.studio.meter.set(frame([0.5, 0.25])));
    await frames(3);
    const bar = container.querySelector<HTMLElement>(".mx-meter-bar")!;
    expect(bar.style.clipPath).toMatch(/^inset\(/);
    const changes: MutationRecord[] = [];
    const observer = new MutationObserver((records) => changes.push(...records));
    observer.observe(container, { attributes: true, subtree: true, childList: true, characterData: true });
    await frames(6);
    await act(async () => { await Promise.resolve(); });
    expect(changes).toHaveLength(0);
    act(() => services.studio.meter.set(frame([1.2, 0.25])));
    await frames(2);
    await act(async () => { await Promise.resolve(); });
    observer.disconnect();
    expect(changes.length).toBeGreaterThan(0);
    expect(container.querySelector(".mx-clip")).toHaveAttribute("data-on", "true");
  });
});

describe("mixer panel", () => {
  it("is discovered as the mixer of both workspaces, between decks A and B", () => {
    expect(panel).toMatchObject({ id: "mixer", workspaces: ["studio", "booth"] });
    expect(panel.placement?.studio).toMatchObject({ region: "decks", order: 30 });
  });

  it("pending while connecting, failed with Retry when the engine drops, unavailable without an output", async () => {
    const services = setup();
    show(services);
    expect(screen.getByText("Connecting to the engine")).toBeInTheDocument();
    services.studio.start();
    await screen.findByRole("button", { name: /^Mixer page: / });
    act(() => services.mock.engine.disconnect("pulled the cable"));
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("Audio engine disconnected")).toBeInTheDocument();
    expect(within(alert).getByText("pulled the cable")).toBeInTheDocument();
    await userEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: /^Mixer page: / })).toBeInTheDocument();
  });

  it("says why it is silent when the engine has no output device", async () => {
    const documents = memoryDocuments();
    const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0, withoutDevice: true });
    const bridges = createMockBridges({ latencyMs: 0, engine, host: new MockHost({ latencyMs: 0, splitMs: 0 }) });
    const theme = new ThemeController(documents, document.documentElement, { matches: false, addEventListener: () => undefined, removeEventListener: () => undefined });
    const services = createServices({ bridges, documents, theme, profiles: new ProfileController(documents) });
    disposers.push(() => { services.commands.stop(); services.studio.stop(); engine.dispose(); });
    const settings = vi.fn();
    disposers.push(services.commands.provide("settings", settings));
    services.studio.start();
    show(services);
    const notice = (await screen.findByText("No output device.")).closest<HTMLElement>("[role=status]")!;
    expect(notice).toHaveTextContent("No output device. Nothing is heard; the mixer still sets every level.");
    // The strips stay usable: every level still goes to the engine.
    const fader = screen.getByRole("slider", { name: "Channel fader, deck A" });
    expect(fader).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Crossfader" })).toBeInTheDocument();
    await userEvent.click(within(notice).getByRole("button", { name: "Open audio settings" }));
    expect(settings).toHaveBeenCalledOnce();
  });

  it("shows two strips A B, or four in the order C A B D; strips of empty decks are visible but disabled", async () => {
    const services = await connected();
    const strips = () => screen.getAllByRole("region", { name: /^Channel / }).map((strip) => strip.getAttribute("aria-label"));
    expect(strips()).toEqual(["Channel A (no song)", "Channel B (no song)"]);
    await act(async () => { await services.profiles.update({ decks: 4 }); });
    expect(strips()).toEqual(["Channel C (no song)", "Channel A (no song)", "Channel B (no song)", "Channel D (no song)"]);
    expect(screen.getByRole("slider", { name: "Channel fader, deck C" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Kill high, deck C" })).toBeDisabled();
  });

  it("moves the channel fader by 1% per arrow, 10% with Shift and 0.1% with Alt (coarse steps land back on the 1% grid), and says each value the engine answers", async () => {
    const services = await connected();
    await loadDeck(services, 1);
    const fader = screen.getByRole("slider", { name: "Channel fader, deck A" });
    expect(fader).not.toHaveAttribute("aria-disabled");
    fader.focus();
    await userEvent.keyboard("{ArrowDown}");
    await waitFor(() => expect(fader).toHaveAttribute("aria-valuetext", "Channel A, 99%"));
    await userEvent.keyboard("{Alt>}{ArrowDown}{/Alt}");
    await waitFor(() => expect(fader).toHaveAttribute("aria-valuetext", "Channel A, 98.9%"));
    await userEvent.keyboard("{Shift>}{ArrowDown}{/Shift}");
    await waitFor(() => expect(fader).toHaveAttribute("aria-valuetext", "Channel A, 89%"));
    await userEvent.keyboard("{PageDown}");
    await waitFor(() => expect(fader).toHaveAttribute("aria-valuetext", "Channel A, 79%"));
    expect(Number(fader.getAttribute("aria-valuenow"))).toBeCloseTo(0.79);
  });

  it("shows EQ, kills, filter, the channel fader and the cue together on the default page", async () => {
    const services = await connected();
    await loadDeck(services, 1);
    const strip = screen.getByRole("region", { name: "Channel A" });
    for (const name of ["Trim, deck A", "EQ high, deck A", "EQ mid, deck A", "EQ low, deck A", "Filter, deck A", "Channel fader, deck A"]) {
      expect(within(strip).getByRole("slider", { name })).toBeInTheDocument();
    }
    for (const name of ["Kill high, deck A", "Kill mid, deck A", "Kill low, deck A", "Headphone cue, deck A"]) {
      expect(within(strip).getByRole("button", { name })).toBeInTheDocument();
    }
    // Each knob is named beside it; the crossfader assign sits under the fader, deck A on side A as the engine starts it.
    expect(within(strip).getByText("Hi", { selector: ".mx-caption > *" })).toBeInTheDocument();
    const assign = within(strip).getByRole("group", { name: "Crossfader assign, deck A" });
    expect(within(assign).getByRole("button", { name: "Crossfader side A, deck A" })).toHaveAttribute("aria-pressed", "true");
  });

  it("kills a band with a labelled toggle and marks the knob killed", async () => {
    const services = await connected();
    await loadDeck(services, 1);
    const kill = screen.getByRole("button", { name: "Kill low, deck A" });
    expect(kill).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(kill);
    await waitFor(() => expect(kill).toHaveAttribute("aria-pressed", "true"));
    expect(screen.getByRole("slider", { name: "EQ low, deck A" })).toHaveAttribute("aria-valuetext", "Low, killed");
  });

  it("pages swap what the strips show from the page menu, and the page survives a remount", async () => {
    const services = await connected();
    await loadDeck(services, 1);
    const menuButton = screen.getByRole("button", { name: "Mixer page: Trim, EQ, kills and filter" });
    await userEvent.click(menuButton);
    const menu = await screen.findByRole("menu");
    expect(within(menu).getByRole("menuitemradio", { name: "Trim, EQ, kills and filter" })).toHaveAttribute("aria-checked", "true");
    await userEvent.click(within(menu).getByRole("menuitemradio", { name: "Trim and gain" }));
    expect(screen.getByRole("slider", { name: "Gain, deck A" })).toBeInTheDocument();
    expect(screen.queryByRole("slider", { name: "EQ high, deck A" })).toBeNull();
    expect(screen.getByRole("button", { name: "Mixer page: Trim and gain" })).toHaveFocus();
    // The keyboard opens the menu on its first item and Enter chooses.
    await userEvent.keyboard("{ArrowDown}");
    await userEvent.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    expect(screen.getByRole("group", { name: "Effect sends, deck A" })).toBeInTheDocument();
    // The channel fader and cue stay on every strip page.
    expect(screen.getByRole("slider", { name: "Channel fader, deck A" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Headphone cue, deck A" })).toBeInTheDocument();
    await choosePage("Stem levels and kills");
    expect(screen.getByRole("button", { name: "Kill Vocals, deck A" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Kill Music, deck A" })).toBeInTheDocument();
    services.view.unmount();
    show(services);
    expect(await screen.findByRole("button", { name: "Mixer page: Stem levels and kills" })).toBeInTheDocument();
  });

  it("trim shows the auto-gain from loudness analysis and returns to it", async () => {
    const services = await connected();
    await loadDeck(services, 1);
    // Analyse the song, then load it again: the load applies the auto-gain to the profile's target (−10 LUFS) from the loudness analysis.
    const hash = services.studio.state.get().decks[1].transport.stems!.track_hash;
    const analysed = analysisResultOf(demoCatalog()[0]!, "2026-01-02T00:00:00Z");
    services.mock.analysis.putResult({ ...analysed, track_hash: hash, loudness: { ...analysed.loudness, integrated_lufs: -6.8, true_peak_db: -1, gain_db: -3.2 } });
    await loadDeck(services, 1);
    expect(services.studio.state.get().decks[1].analysis?.loudness.gain_db).toBe(-3.2);
    await choosePage("Trim and gain");
    const autoButton = screen.getByRole("button", { name: "Auto-gain, deck A" });
    await waitFor(() => expect(autoButton).toHaveAttribute("aria-pressed", "true"));
    const trim = screen.getByRole("slider", { name: "Trim, deck A" });
    trim.focus();
    await userEvent.keyboard("{Shift>}{ArrowUp}{/Shift}");
    await waitFor(() => expect(autoButton).toHaveAttribute("aria-pressed", "false"));
    expect(trim.getAttribute("aria-valuetext")).not.toContain("auto-gain");
    await userEvent.click(autoButton);
    await waitFor(() => expect(autoButton).toHaveAttribute("aria-pressed", "true"));
    expect(trim).toHaveAttribute("aria-valuetext", "Trim, −3.2 dB, auto-gain");
  });

  it("assigns a deck to a crossfader side from A, Thru and B under its fader; pressing the lit side puts it back through", async () => {
    const services = await connected();
    await loadDeck(services, 2);
    const group = screen.getByRole("group", { name: "Crossfader assign, deck B" });
    const sideB = within(group).getByRole("button", { name: "Crossfader side B, deck B" });
    const through = within(group).getByRole("button", { name: "Through, not on the crossfader, deck B" });
    // Deck B starts on side B; pressing the lit side puts it through.
    expect(sideB).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(sideB);
    await waitFor(() => expect(through).toHaveAttribute("aria-pressed", "true"));
    expect(services.studio.state.get().controls["deck.2.xfade"]).toBe("center");
    await userEvent.click(within(group).getByRole("button", { name: "Crossfader side A, deck B" }));
    await waitFor(() => expect(services.studio.state.get().controls["deck.2.xfade"]).toBe("left"));
    expect(sideB).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(within(group).getByRole("button", { name: "Crossfader side A, deck B" }));
    await waitFor(() => expect(services.studio.state.get().controls["deck.2.xfade"]).toBe("center"));
    await userEvent.click(sideB);
    await waitFor(() => expect(services.studio.state.get().controls["deck.2.xfade"]).toBe("right"));
    expect(through).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(through);
    await waitFor(() => expect(through).toHaveAttribute("aria-pressed", "true"));
  });

  it("says when no loaded deck is on the crossfader, so a move that changes nothing is never silent", async () => {
    const services = setup();
    services.studio.start();
    const hints = new ShellHints();
    render(<ServicesProvider services={services}><HintProvider value={hints}><MixerPanel /></HintProvider></ServicesProvider>);
    await screen.findByRole("button", { name: /^Mixer page: / });
    const crossfader = screen.getByRole("slider", { name: "Crossfader" });
    const group = screen.getByRole("group", { name: "Crossfader" });
    // No song loaded: nothing to fade, nothing to warn about.
    expect(group).not.toHaveAttribute("data-unassigned");
    await loadDeck(services, 1);
    await loadDeck(services, 2);
    // The engine starts A left and B right: the crossfader works.
    expect(group).not.toHaveAttribute("data-unassigned");
    await act(async () => {
      await services.studio.command({ cmd: "mixer.deck.xfade", deck: 1, side: "center" });
      await services.studio.command({ cmd: "mixer.deck.xfade", deck: 2, side: "center" });
    });
    await waitFor(() => expect(group).toHaveAttribute("data-unassigned"));
    expect(group.getAttribute("data-hint")).toMatch(/^No deck is on the crossfader/);
    // A move from anywhere (here the engine, as a key or a mapping would) says so in the hint bar.
    await act(async () => { await services.studio.command({ cmd: "mixer.crossfader", value: 0.5 }); });
    await waitFor(() => expect(hints.spoken.get()?.text).toMatch(/^No deck is on the crossfader/));
    expect(crossfader.getAttribute("aria-valuetext")).toMatch(/No deck is on the crossfader$/);
    // One loaded deck on a side: the crossfader works, and says nothing more.
    await userEvent.click(within(screen.getByRole("group", { name: "Crossfader assign, deck A" })).getByRole("button", { name: "Crossfader side A, deck A" }));
    await waitFor(() => expect(group).not.toHaveAttribute("data-unassigned"));
    expect(crossfader).toHaveAttribute("aria-valuetext", "Crossfader 50% toward side B");
  });

  it("an empty effect slot says where to choose a unit; a filled one sends the deck through it", async () => {
    const services = await connected();
    await loadDeck(services, 1);
    await choosePage("Effect sends");
    expect(screen.getByRole("button", { name: "Effect 1, empty, deck A" })).toBeDisabled();
    await act(async () => { await services.studio.command({ cmd: "fx.catalog.query" }); });
    const unit = services.studio.state.get().fx.catalog![0]!;
    await act(async () => { await services.studio.run({ cmd: "deck.fx.unit", deck: 1, slot: 1, unit: unit.id }); });
    const send = screen.getByRole("button", { name: `Effect 1 (${unit.name}), deck A` });
    await userEvent.click(send);
    await waitFor(() => expect(send).toHaveAttribute("aria-pressed", "true"));
  });

  it("routes a deck to the headphones and moves the crossfader; the curve is on the master page", async () => {
    const services = await connected();
    await loadDeck(services, 1);
    const pfl = screen.getByRole("button", { name: "Headphone cue, deck A" });
    await userEvent.click(pfl);
    await waitFor(() => expect(pfl).toHaveAttribute("aria-pressed", "true"));
    const crossfader = screen.getByRole("slider", { name: "Crossfader" });
    crossfader.focus();
    await userEvent.keyboard("{Shift>}{ArrowRight}{/Shift}");
    await waitFor(() => expect(crossfader).toHaveAttribute("aria-valuetext", "Crossfader 10% toward side B"));
    await choosePage(/^Master, headphones/);
    expect(screen.getByRole("slider", { name: "Crossfader" })).toBeInTheDocument();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Crossfader curve" }), "Cut curve");
    await waitFor(() => expect(services.studio.state.get().controls["mixer.crossfader.curve"]).toBe("cut"));
  });

  it("the pads page is a sub-mixer of the eight rows: level, filter, mute and cue", async () => {
    const services = await connected();
    await choosePage("Pad grid rows");
    expect(screen.getAllByRole("region", { name: /^Pad row \d/ })).toHaveLength(8);
    const mute = screen.getByRole("button", { name: "Mute row 3" });
    await userEvent.click(mute);
    await waitFor(() => expect(mute).toHaveAttribute("aria-pressed", "true"));
    const cue = screen.getByRole("button", { name: "Headphone cue, row 3" });
    await userEvent.click(cue);
    await waitFor(() => expect(cue).toHaveAttribute("aria-pressed", "true"));
    const filter = screen.getByRole("slider", { name: "Row 3 filter" });
    filter.focus();
    await userEvent.keyboard("{Shift>}{ArrowLeft}{/Shift}");
    await waitFor(() => expect(filter).toHaveAttribute("aria-valuetext", "Row 3, Low-pass 10%"));
    expect(services.studio.state.get().controls["row.3.filter"]).toBeCloseTo(-0.1);
  });

  it("the master page holds the master and headphone levels, the master effects and the recorder", async () => {
    const services = await connected();
    await choosePage(/^Master, headphones/);
    expect(screen.getByRole("slider", { name: "Master level" })).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Headphone mix, cue to master" })).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Headphone level" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Master effect 1, empty" })).toBeDisabled();
    const record = screen.getByRole("button", { name: "Record the master" });
    await userEvent.click(record);
    expect(await screen.findByRole("button", { name: "Stop recording" })).toHaveAttribute("aria-pressed", "true");
    await waitFor(() => expect(services.studio.state.get().recording?.state).toBe("recording"));
    expect(await screen.findByRole("status", { name: /^Recording \d+:\d\d$/ })).toBeInTheDocument();
  });

  it("Booth keeps its own page", async () => {
    const services = await connected();
    await choosePage("Pad grid rows");
    await act(async () => { await services.profiles.update({ workspace: "booth" }); });
    expect(screen.getByRole("button", { name: "Mixer page: Trim, EQ, kills and filter" })).toBeInTheDocument();
    await act(async () => { await services.profiles.update({ workspace: "studio" }); });
    expect(screen.getByRole("button", { name: "Mixer page: Pad grid rows" })).toBeInTheDocument();
  });

  it("in Booth with four decks every strip keeps its trim, all three EQ bands with their kills, the filter, its cue, its fader and its crossfader assign", async () => {
    const services = await connected();
    await act(async () => { await services.profiles.update({ workspace: "booth", decks: 4 }); });
    const strips = await screen.findAllByRole("region", { name: /^Channel [A-D]/ });
    expect(strips.map((strip) => strip.getAttribute("aria-label")?.slice(8, 9))).toEqual(["C", "A", "B", "D"]);
    for (const strip of strips) {
      const letter = strip.getAttribute("aria-label")!.slice(8, 9);
      const inStrip = within(strip);
      for (const band of ["high", "mid", "low"]) {
        expect(inStrip.getByRole("slider", { name: `EQ ${band}, deck ${letter}` })).toBeInTheDocument();
        expect(inStrip.getByRole("button", { name: `Kill ${band}, deck ${letter}` })).toBeInTheDocument();
      }
      expect(inStrip.getByRole("slider", { name: `Filter, deck ${letter}` })).toBeInTheDocument();
      expect(inStrip.getByRole("button", { name: `Headphone cue, deck ${letter}` })).toBeInTheDocument();
      expect(inStrip.getByRole("slider", { name: `Channel fader, deck ${letter}` })).toBeInTheDocument();
      expect(inStrip.getByRole("slider", { name: `Trim, deck ${letter}` })).toBeInTheDocument();
      expect(inStrip.getByRole("group", { name: `Crossfader assign, deck ${letter}` })).toBeInTheDocument();
    }
  });
});
