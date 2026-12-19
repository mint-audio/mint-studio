import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AnalysisError, type AnalysisEvent } from "../../bridge/analysis";
import type { DeckId } from "../../bridge/engine";
import { mockMixWaveformV2, mockStemsWaveformV2 } from "../../bridge/mockWaveform";
import { parseWaveformV2 } from "../../bridge/waveformV2";
import { ServicesProvider } from "../../services";
import { HintProvider, ShellHints } from "../../shell/hints";
import { testServices } from "../../testServices";
import { preferencesFor } from "../settings/preferences";
import { WaveformsPanel, type WaveformsParams } from "./WaveformsPanel";

/** The frame loop watches visibility through IntersectionObserver; this one lets a test hide and show elements. */
const observer = vi.hoisted(() => {
  const state: { notify: ((entries: { target: Element; isIntersecting: boolean }[]) => void) | null } = { notify: null };
  class FakeObserver {
    constructor(callback: (entries: { target: Element; isIntersecting: boolean }[]) => void) {
      state.notify = callback;
    }
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  }
  (globalThis as { IntersectionObserver?: unknown }).IntersectionObserver = FakeObserver;
  return state;
});

const LOCAL = "org.mint.source.local-files";
let disposers: (() => void)[] = [];
/** How often each canvas was drawn (a draw sizes the canvas and takes its context). */
let draws = new Map<HTMLCanvasElement, number>();

beforeEach(() => {
  draws = new Map();
  const noop = () => undefined;
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (this: HTMLCanvasElement) {
    draws.set(this, (draws.get(this) ?? 0) + 1);
    const canvas = this;
    return new Proxy({}, {
      get: (_target, key) => (key === "canvas" ? canvas : key === "measureText" ? () => ({ width: 24 }) : noop),
      set: () => true,
    }) as never;
  });
});

afterEach(() => {
  disposers.forEach((dispose) => dispose());
  disposers = [];
  vi.restoreAllMocks();
});

function setup() {
  const services = testServices({ splitMs: 0 });
  disposers.push(services.dispose);
  services.studio.start();
  return services;
}

type Services = ReturnType<typeof setup>;

/** Loads a local song on `deck` (the deck's number picks the song), with its mix (and optionally stems) waveform analysed. */
async function load(services: Services, deck: DeckId, { waveform = true, stems = false } = {}) {
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  const track = (await services.mock.host.search(LOCAL, "")).tracks[deck - 1]!;
  const prepared = await services.mock.host.prepareTrack(LOCAL, track, `test-${deck}`);
  const shape = { hash: prepared.stems.track_hash, seconds: 240, bpm: 124, firstBeat: 0.2 };
  if (waveform) services.mock.analysis.putWaveform(shape.hash, parseWaveformV2(mockMixWaveformV2(shape)));
  if (stems) services.mock.analysis.putWaveform(shape.hash, parseWaveformV2(mockStemsWaveformV2(shape)), prepared.stems.model_id);
  await services.studio.loadTrack(deck, LOCAL, track);
  await waitFor(() => expect(services.studio.state.get().decks[deck].stage).toBe("ready"));
  return track;
}

const hints = new ShellHints();

function show(services: Services, props: { params?: WaveformsParams; api?: { updateParameters: (params: WaveformsParams) => void } } = {}) {
  return render(<ServicesProvider services={services}><HintProvider value={hints}><WaveformsPanel {...(props as object)} /></HintProvider></ServicesProvider>);
}

const frames = (count: number) => act(async () => {
  for (let at = 0; at < count; at += 1) await new Promise((done) => requestAnimationFrame(() => done(undefined)));
});

describe("Waveforms panel", () => {
  it("shows one lane per visible deck: A B, then A B C D", async () => {
    const services = setup();
    show(services);
    expect(await screen.findByRole("group", { name: "Deck A lane" })).toBeInTheDocument();
    expect(screen.getAllByRole("group", { name: /^Deck . lane$/ }).map((lane) => lane.getAttribute("aria-label"))).toEqual(["Deck A lane", "Deck B lane"]);
    await act(() => services.profiles.update({ decks: 4 }));
    expect(screen.getAllByRole("group", { name: /^Deck . lane$/ }).map((lane) => lane.getAttribute("aria-label"))).toEqual(["Deck A lane", "Deck B lane", "Deck C lane", "Deck D lane"]);
  });

  it("an empty deck's lane says so once, as a drop target (the deck panel says how to load), and is not a Tab stop", async () => {
    const services = setup();
    show(services);
    const lane = await screen.findByRole("group", { name: "Deck B lane" });
    expect(within(lane).getByText("Deck B is empty")).toBeInTheDocument();
    expect(within(lane).getByText("Drop a song here.")).toBeInTheDocument();
    expect(within(lane).queryByText(/press Enter/)).toBeNull();
    const slider = within(lane).getByRole("slider");
    expect(slider).toHaveAttribute("aria-valuetext", "No song loaded");
    expect(slider).toHaveAttribute("tabindex", "-1");
    expect(slider).not.toHaveAccessibleDescription();
  });

  it("keeps an equal lane per deck, loaded or not, so nothing moves when a deck loads (Studio)", async () => {
    const services = setup();
    const { container } = show(services);
    await screen.findByRole("group", { name: "Deck A lane" });
    const lanes = container.querySelector<HTMLElement>(".wave-lanes")!;
    const equal = "minmax(0, 1fr) var(--wave-overview) minmax(0, 1fr) var(--wave-overview)";
    expect(lanes.style.gridTemplateRows).toBe(equal);
    await load(services, 1);
    expect(lanes.style.gridTemplateRows).toBe(equal);
    await load(services, 2);
    act(() => screen.getByRole("slider", { name: /^Deck A waveform/ }).focus());
    expect(lanes.style.gridTemplateRows).toBe(equal);
  });

  it("does not redraw an idle lane: the engine's idle deck.state changes nothing it draws", async () => {
    const services = setup();
    await load(services, 1);
    const { container } = show(services);
    await screen.findByRole("slider", { name: /^Deck A waveform/ });
    await waitFor(() => expect(screen.getByRole("group", { name: "Deck A lane" }).querySelector(".wave-status")).toBeNull());
    await frames(4);
    const canvases = [...container.querySelectorAll<HTMLCanvasElement>('.wave-lane[data-deck="1"] canvas')];
    expect(canvases).toHaveLength(2);
    const before = canvases.map((canvas) => draws.get(canvas) ?? 0);
    expect(before.every((count) => count > 0)).toBe(true);
    // An idle deck.state (10 Hz on a loaded, stopped deck) is a new slot and transport with the same values.
    for (let at = 0; at < 5; at += 1) {
      act(() => services.studio.state.update((state) => ({ ...state, decks: { ...state.decks, 1: { ...state.decks[1], transport: { ...state.decks[1].transport } } } })));
      await frames(2);
    }
    expect(canvases.map((canvas) => draws.get(canvas) ?? 0)).toEqual(before);
    // A change it draws (a hot cue) redraws both.
    await act(async () => { await services.studio.command({ cmd: "deck.hotcue.set", deck: 1, index: 1, position: { ms: 5000 } }); });
    await frames(3);
    canvases.forEach((canvas, at) => expect(draws.get(canvas)).toBeGreaterThan(before[at]!));
  });

  it("Focus lane gives the focused deck the row and shrinks the others to strips (Studio)", async () => {
    const services = setup();
    await load(services, 1);
    await load(services, 2);
    const updateParameters = vi.fn();
    const { container } = show(services, { api: { updateParameters } });
    const user = userEvent.setup();
    const toggle = await screen.findByRole("button", { name: "Focus lane" });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    await user.click(toggle);
    expect(updateParameters).toHaveBeenLastCalledWith({ focusLane: true });
    const lanes = container.querySelector<HTMLElement>(".wave-lanes")!;
    expect(lanes.style.gridTemplateRows).toBe("minmax(0, 1fr) var(--wave-overview) 32px");
    // Focusing deck B's lane moves the focus lane to B, and keeps DOM focus on the lane.
    const b = screen.getByRole("slider", { name: /^Deck B waveform/ });
    act(() => b.focus());
    expect(b).toHaveFocus();
    expect(services.view.get().focusDeck).toBe(2);
    expect(lanes.style.gridTemplateRows).toBe("32px minmax(0, 1fr) var(--wave-overview)");
  });

  it("reaches every loaded lane and the toolbar (one stop, arrows inside) by Tab", async () => {
    const services = setup();
    await load(services, 1);
    await load(services, 2);
    show(services);
    const user = userEvent.setup();
    act(() => screen.getByRole("button", { name: /^Deck A lane colours/ }).focus());
    await user.tab();
    expect(screen.getByRole("slider", { name: /^Deck A waveform/ })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: /^Deck B lane colours/ })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("slider", { name: /^Deck B waveform/ })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Zoom in" })).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("button", { name: "Zoom out" })).toHaveFocus();
    await user.keyboard("{End}");
    expect(screen.getByRole("button", { name: "Parallel lanes" })).toHaveFocus();
    await user.tab({ shift: true });
    expect(screen.getByRole("slider", { name: /^Deck B waveform/ })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Parallel lanes" })).toHaveFocus();
  });

  it("keeps a waveform still being analysed pending, even when another job's waveform event comes first", async () => {
    const services = setup();
    const submit = vi.spyOn(services.mock.analysis, "submit").mockResolvedValue(undefined);
    const emit = (event: AnalysisEvent) => (services.mock.analysis as unknown as { emit(event: AnalysisEvent): void }).emit(event);
    await load(services, 1, { waveform: false });
    show(services);
    expect(await screen.findByText("Reading the waveform")).toBeInTheDocument();
    await waitFor(() => expect(submit).toHaveBeenCalled());
    const job = submit.mock.calls[0]![0].job_id;
    const hash = services.studio.state.get().decks[1].transport.stems!.track_hash;
    act(() => emit({ type: "analysis.progress", job_id: job, stage: "decode", fraction: 0.05 }));
    expect(await screen.findByText("Analysing the waveform 33%")).toBeInTheDocument();
    // The deck's own job writes first; the file is not readable yet: still pending, never "failed".
    act(() => emit({ type: "analysis.waveform", job_id: "deck-1-other", track_hash: hash }));
    await act(() => new Promise((done) => setTimeout(done, 20)));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Deck A lane" }).querySelector('.wave-status[data-state="pending"]')).not.toBeNull();
    services.mock.analysis.putWaveform(hash, parseWaveformV2(mockMixWaveformV2({ hash, seconds: 240, bpm: 124, firstBeat: 0.2 })));
    act(() => emit({ type: "analysis.done", job_id: job, track_hash: hash, cached: false, seconds: 1 }));
    await waitFor(() => expect(screen.getByRole("group", { name: "Deck A lane" }).querySelector(".wave-status")).toBeNull());
  });

  it("describes a loaded lane's position and next cue for screen readers, and draws it", async () => {
    const services = setup();
    const track = await load(services, 1);
    show(services);
    const slider = await screen.findByRole("slider", { name: `Deck A waveform, ${track.title}` });
    await frames(3);
    expect(slider.getAttribute("aria-valuetext")).toMatch(/^bar \d+ of \d+, 0:00 of \d+:\d\d, /);
    const lane = screen.getByRole("group", { name: "Deck A lane" });
    expect(slider).toHaveAccessibleDescription(/^Drag to scrub, drag a cue flag to move it\. Left and Right jump 4 beats/);
    expect(within(lane).getByRole("button", { name: /colours: Three-band/ })).toHaveTextContent("3-band");
    expect(within(lane).queryByText("No grid")).not.toBeInTheDocument();
    expect(draws.get(lane.querySelector<HTMLCanvasElement>(".wave-canvas")!)).toBeGreaterThan(0);
  });

  it("the Booth dimmer lowers the waveform body but draws the playhead at full strength", async () => {
    const services = setup();
    await services.profiles.update({ workspace: "booth" });
    await load(services, 1);
    const { container } = show(services);
    await screen.findByRole("slider", { name: /^Deck A waveform/ });
    await waitFor(() => expect(screen.getByRole("group", { name: "Deck A lane" }).querySelector(".wave-status")).toBeNull());
    await frames(3);
    const canvas = container.querySelector<HTMLCanvasElement>('.wave-lane[data-deck="1"] .wave-overview')!;
    const drawn: { readonly call: string; readonly alpha: number }[] = [];
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(function (this: HTMLCanvasElement) {
      const target = this;
      let alpha = 1;
      return new Proxy({}, {
        get: (_target, key) => {
          if (key === "canvas") return target;
          if (key === "globalAlpha") return alpha;
          if (key === "measureText") return () => ({ width: 24 });
          return (...args: unknown[]) => { if (target === canvas && typeof key === "string") drawn.push({ call: key, alpha }); return args.length < 0 ? null : undefined; };
        },
        set: (_target, key, value) => { if (key === "globalAlpha") alpha = value as number; return true; },
      }) as never;
    });
    // The workspace sets the property on its root; the lane reads what reaches its canvas.
    container.querySelector<HTMLElement>('.wave-lane[data-deck="1"] .wave-canvas')!.style.setProperty("--studio-dim", "0.45");
    await act(() => services.profiles.update({ dim: 45 }));
    await frames(4);
    const body = drawn.filter((one) => one.call === "drawImage" || one.call === "putImageData");
    expect(body.length).toBeGreaterThan(0);
    expect(body.every((one) => one.alpha === 0.45)).toBe(true);
    // The playhead, cue marks and the played shade are drawn over the body at full strength.
    expect(drawn.filter((one) => one.call === "fillRect").at(-1)?.alpha).toBe(1);
  });

  it("shows a phase meter on a deck playing against the master, and none on the master or a paused pair", async () => {
    const services = setup();
    await load(services, 1);
    await load(services, 2);
    const { container } = show(services);
    await screen.findByRole("slider", { name: /^Deck B waveform/ });
    await frames(3);
    const meter = (deck: number) => container.querySelector<HTMLElement>(`.wave-lane[data-deck="${deck}"] .wave-phase`)!;
    expect(meter(2).hidden).toBe(true);
    await act(async () => {
      await services.studio.command({ cmd: "deck.play", deck: 1 });
      await services.studio.command({ cmd: "deck.play", deck: 2 });
    });
    await waitFor(() => expect(services.studio.state.get().decks[2].transport.playing).toBe(true));
    await frames(4);
    expect(meter(2).hidden).toBe(false);
    expect(meter(2).title).toMatch(/master$/);
    expect(meter(2).style.getPropertyValue("--phase")).toMatch(/^-?0\.\d\d$/);
    // The offset is also a figure in the lane, readable at arm's length.
    expect(meter(2).querySelector(".wave-phase-value")?.textContent).toMatch(/^(0|[+−]\d{1,2}) %$/);
    expect(meter(1).hidden).toBe(true);
  });

  it("jumps by beats from the keyboard and zooms with plus and minus", async () => {
    const services = setup();
    await load(services, 1);
    show(services);
    const run = vi.spyOn(services.commands, "run");
    const slider = await screen.findByRole("slider", { name: /^Deck A waveform/ });
    const user = userEvent.setup();
    slider.focus();
    await user.keyboard("{ArrowRight}");
    await user.keyboard("{Shift>}{ArrowLeft}{/Shift}");
    await user.keyboard("{Alt>}{ArrowRight}{/Alt}");
    expect(run.mock.calls.filter(([id]) => id === "deck.beat_jump").map(([, params]) => params)).toEqual([
      { deck: 1, beats: 4 }, { deck: 1, beats: -16 }, { deck: 1, beats: 1 },
    ]);
    const before = services.view.get().zoomBeats[1];
    await user.keyboard("+");
    expect(services.view.get().zoomBeats[1]).toBeLessThan(before);
    await user.keyboard("-");
    await user.keyboard("-");
    expect(services.view.get().zoomBeats[1]).toBeGreaterThan(before);
    expect(screen.getByRole("toolbar", { name: "Waveform view" })).toHaveTextContent(/beats/);
  });

  it("changes a lane's colour mode from its menu and saves it with the layout; stems need a split", async () => {
    const services = setup();
    await load(services, 1);
    const updateParameters = vi.fn();
    show(services, { api: { updateParameters } });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Deck A lane colours: Three-band (automatic)" }));
    const menu = screen.getByRole("menu", { name: "Deck A lane colours" });
    expect(within(menu).getByRole("menuitemradio", { name: /Stems/ })).toHaveAttribute("aria-disabled", "true");
    expect(within(menu).getByText("No stems waveform yet")).toBeInTheDocument();
    await user.keyboard("{ArrowDown}{Enter}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Deck A lane colours: Mono" })).toHaveFocus();
    expect(updateParameters).toHaveBeenLastCalledWith({ colours: { 1: "mono" } });
    expect(screen.getByRole("button", { name: "Deck A lane colours: Mono" })).toHaveTextContent("Mono");
  });

  it("uses stems once they exist, and keeps a saved choice", async () => {
    const services = setup();
    await load(services, 1, { stems: true });
    await load(services, 2, { stems: true });
    show(services, { params: { colours: { 2: "three-band" } } });
    expect(await screen.findByRole("button", { name: "Deck A lane colours: Stems (automatic)" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Deck B lane colours: Three-band" })).toBeInTheDocument();
  });

  it("draws a lane without its own choice in the profile's default colour mode", async () => {
    const services = setup();
    await load(services, 1);
    await preferencesFor(services).update((preferences) => ({ ...preferences, waveformColour: "mono" }));
    show(services, { params: { colours: { 2: "three-band" } } });
    expect(await screen.findByRole("button", { name: "Deck A lane colours: Mono" })).toBeInTheDocument();
  });

  it("switches between stacked and parallel lanes in Studio", async () => {
    const services = setup();
    const updateParameters = vi.fn();
    const { container } = show(services, { api: { updateParameters } });
    const toggle = await screen.findByRole("button", { name: "Parallel lanes" });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    await userEvent.setup().click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    expect(container.querySelector(".wave-body")).toHaveAttribute("data-layout", "parallel");
    expect(updateParameters).toHaveBeenLastCalledWith({ layout: "parallel" });
  });

  it("Booth zooms in bars with 44 px steps and has no layout toggle or cue handles", async () => {
    const services = setup();
    await act(() => services.profiles.update({ workspace: "booth" }));
    show(services);
    const toolbar = await screen.findByRole("toolbar", { name: "Waveform view" });
    expect(toolbar).toHaveTextContent("4 bars");
    expect(screen.queryByRole("button", { name: "Parallel lanes" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Zoom in" })).toBeDisabled();
    await userEvent.setup().click(screen.getByRole("button", { name: "Zoom out" }));
    expect(toolbar).toHaveTextContent("8 bars");
    expect(services.view.get().zoomBeats[1]).toBe(32);
  });

  it("Booth reserves equal lanes, each with its overview, whether or not a deck is loaded, so loading moves nothing", async () => {
    const services = setup();
    await act(() => services.profiles.update({ workspace: "booth", decks: 4 }));
    const { container } = show(services);
    await screen.findByRole("group", { name: "Deck D lane" });
    const lanes = container.querySelector<HTMLElement>(".wave-lanes")!;
    const equal = Array.from({ length: 4 }, () => "minmax(0, 1fr) var(--wave-overview)").join(" ");
    expect(lanes.style.gridTemplateRows).toBe(equal);
    expect(container.querySelector('.wave-lane[data-deck="3"] .wave-overview')).not.toHaveAttribute("hidden");
    await load(services, 3);
    await screen.findByRole("slider", { name: /^Deck C waveform/ });
    expect(lanes.style.gridTemplateRows).toBe(equal);
  });

  it("names a failed waveform by its code, keeps the lane usable and retries", async () => {
    const services = setup();
    // The load's own analysis wrote no waveform here, so asking for it fails.
    await load(services, 1, { waveform: false });
    show(services);
    expect(await screen.findByText("Waveform failed (invalid_input)")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("The beat grid still works.");
    expect(screen.getByRole("slider", { name: /^Deck A waveform/ })).not.toHaveAttribute("aria-disabled", "true");
    const hash = services.studio.state.get().decks[1].transport.stems!.track_hash;
    services.mock.analysis.putWaveform(hash, parseWaveformV2(mockMixWaveformV2({ hash, seconds: 240, bpm: 124, firstBeat: 0.2 })));
    await userEvent.setup().click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByText("Waveform failed (invalid_input)")).not.toBeInTheDocument());
  });

  it("offers Retry in the lane menu too, for lanes too short for the button, and opens the menu outside the panel", async () => {
    const services = setup();
    await load(services, 1, { waveform: false });
    const { container } = show(services);
    expect(await screen.findByText("Retry the waveform from the lane menu")).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /^Deck A lane colours/ }));
    const menu = screen.getByRole("menu", { name: "Deck A lane colours" });
    expect(container.contains(menu)).toBe(false);
    const hash = services.studio.state.get().decks[1].transport.stems!.track_hash;
    services.mock.analysis.putWaveform(hash, parseWaveformV2(mockMixWaveformV2({ hash, seconds: 240, bpm: 124, firstBeat: 0.2 })));
    await user.keyboard("{End}");
    expect(within(menu).getByRole("menuitem", { name: "Retry the waveform" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("Waveform failed (decode_failed)")).not.toBeInTheDocument());
  });

  it("says the waveform is unavailable when analysis is turned off", async () => {
    const services = setup();
    vi.spyOn(services.mock.analysis, "submit").mockRejectedValue(new AnalysisError("queue_closed", "The analysis queue is closed."));
    await load(services, 1, { waveform: false });
    show(services);
    expect(await screen.findByText("No waveform")).toBeInTheDocument();
    expect(screen.getByText("Analysis is turned off, so there is no waveform to draw.")).toBeInTheDocument();
  });

  it("refuses an overview seek on a playing deck with a hint, and seeks a paused one", async () => {
    const services = setup();
    await load(services, 1);
    const { container } = show(services);
    const run = vi.spyOn(services.commands, "run");
    const overview = container.querySelector<HTMLCanvasElement>('.wave-lane[data-deck="1"] .wave-overview')!;
    vi.spyOn(overview, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, width: 400, height: 30, right: 400, bottom: 30, x: 0, y: 0, toJSON: () => ({}) });
    await waitFor(() => expect(overview).toHaveAttribute("data-seekable", "true"));
    act(() => { overview.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, clientX: 100 })); });
    const duration = services.studio.state.get().decks[1].transport;
    expect(run).toHaveBeenCalledWith("deck.seek", { deck: 1, to: { ms: Math.round((duration.durationFrames / duration.sampleRate) * 250) } });
    await act(() => services.studio.command({ cmd: "deck.play", deck: 1 }));
    await waitFor(() => expect(overview).not.toHaveAttribute("data-seekable"));
    run.mockClear();
    act(() => { overview.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, clientX: 100 })); });
    expect(run).not.toHaveBeenCalled();
    expect(hints.spoken.get()?.text).toBe("Deck A is playing: seek it with the deck's controls, so a stray click never jumps the music");
  });

  it("Booth's overview never seeks, and a click on it says how to move the deck instead", async () => {
    const services = setup();
    await services.profiles.update({ workspace: "booth" });
    await load(services, 1);
    const { container } = show(services);
    await screen.findByRole("slider", { name: /^Deck A waveform/ });
    const run = vi.spyOn(services.commands, "run");
    const overview = container.querySelector<HTMLCanvasElement>('.wave-lane[data-deck="1"] .wave-overview')!;
    expect(overview).not.toHaveAttribute("data-seekable");
    act(() => { overview.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, clientX: 100 })); });
    expect(run).not.toHaveBeenCalled();
    expect(hints.spoken.get()?.text).toMatch(/^Booth's overview only shows deck A's song/);
  });

  it("scrubs by dragging the lane, and moves a hot cue by dragging its flag (Studio)", async () => {
    const services = setup();
    await load(services, 1);
    await act(() => services.studio.setHotcue(1, 1));
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1000);
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(60);
    HTMLElement.prototype.setPointerCapture = () => undefined;
    show(services);
    const slider = await screen.findByRole("slider", { name: /^Deck A waveform/ });
    vi.spyOn(slider, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, width: 1000, height: 60, right: 1000, bottom: 60, x: 0, y: 0, toJSON: () => ({}) });
    await frames(2);
    const run = vi.spyOn(services.commands, "run");
    const pointer = (type: string, x: number, y: number) => act(() => { slider.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, buttons: 1, clientX: x, clientY: y, pointerId: 1 })); });
    // The cue sits at the playhead (40 % across): its flag is at the top there.
    pointer("pointerdown", 405, 6);
    pointer("pointermove", 505, 6);
    pointer("pointerup", 505, 6);
    const moved = run.mock.calls.find(([id]) => id === "deck.hotcue.set");
    expect(moved?.[1]).toMatchObject({ deck: 1, index: 1 });
    expect((moved?.[1] as { position: { ms: number } }).position.ms).toBeGreaterThan(0);
    run.mockClear();
    // Dragging the waveform left moves the music forward.
    pointer("pointerdown", 300, 40);
    pointer("pointermove", 200, 40);
    pointer("pointerup", 200, 40);
    const seeks = run.mock.calls.filter(([id]) => id === "deck.seek").map(([, params]) => (params as { to: { ms: number } }).to.ms);
    expect(seeks.length).toBeGreaterThan(0);
    expect(seeks.at(-1)).toBeGreaterThan(0);
    expect(run.mock.calls.some(([id]) => id === "deck.hotcue.set")).toBe(false);
  });

  it("draws a lane only while it is on screen", async () => {
    const services = setup();
    await load(services, 1);
    const { container } = show(services);
    await act(() => services.studio.command({ cmd: "deck.play", deck: 1 }));
    const canvas = container.querySelector<HTMLCanvasElement>('.wave-lane[data-deck="1"] .wave-canvas')!;
    const count = () => draws.get(canvas) ?? 0;
    await frames(6);
    const shown = count();
    expect(shown).toBeGreaterThan(0);
    act(() => observer.notify!([{ target: canvas, isIntersecting: false }]));
    const hidden = count();
    await frames(6);
    expect(count()).toBe(hidden);
    act(() => observer.notify!([{ target: canvas, isIntersecting: true }]));
    await frames(6);
    expect(count()).toBeGreaterThan(hidden);
  });
});
