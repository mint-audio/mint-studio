import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AnalysisError } from "../../bridge/analysis";
import type { DeckId } from "../../bridge/engine";
import { mockMixWaveformV2, mockStemsWaveformV2 } from "../../bridge/mockWaveform";
import { parseWaveformV2 } from "../../bridge/waveformV2";
import { ServicesProvider } from "../../services";
import { HintProvider, ShellHints } from "../../shell/hints";
import { testServices } from "../../testServices";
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

  it("an empty deck's lane says so and how to load", async () => {
    const services = setup();
    show(services);
    const lane = await screen.findByRole("group", { name: "Deck B lane" });
    expect(within(lane).getByText("Deck B is empty")).toBeInTheDocument();
    expect(within(lane).getByText("Drop a song here or load one from the library")).toBeInTheDocument();
    expect(within(lane).getByRole("slider")).toHaveAttribute("aria-valuetext", "No song loaded");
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
    expect(within(menu).getByText("Split stems first")).toBeInTheDocument();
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

  it("names a failed analysis by its code, keeps the lane usable and retries", async () => {
    const services = setup();
    await load(services, 1, { waveform: false });
    show(services);
    expect(await screen.findByText("Waveform failed (decode_failed)")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("The beat grid still works.");
    expect(screen.getByRole("slider", { name: /^Deck A waveform/ })).not.toHaveAttribute("aria-disabled", "true");
    const hash = services.studio.state.get().decks[1].transport.stems!.track_hash;
    services.mock.analysis.putWaveform(hash, parseWaveformV2(mockMixWaveformV2({ hash, seconds: 240, bpm: 124, firstBeat: 0.2 })));
    await userEvent.setup().click(screen.getByRole("button", { name: "Retry" }));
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
