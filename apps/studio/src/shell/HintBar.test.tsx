import { useState } from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AnalysisEvent } from "../bridge/analysis";
import { ServicesProvider } from "../services";
import type { ControlResponse } from "../bridge/control";
import type { StemJobEvent } from "../bridge/host";
import type { LibraryEvent } from "../bridge/library";
import type { DeckError } from "../state/decks";
import { testServices } from "../testServices";
import { describeControl, HintBar } from "./HintBar";
import { BATCH_DONE_MS } from "./useJobs";
import { HintProvider, ShellHints, useHint } from "./hints";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function Speaker() {
  const say = useHint();
  return <button type="button" onClick={() => say("Hold to eject deck A")}>Eject</button>;
}

/** A control whose hint follows its state, as the deck's kill pads and the Booth lock do. */
function Toggle() {
  const [on, setOn] = useState(false);
  return <button type="button" data-hint={`Kill Vocals, deck B: ${on ? "on" : "off"}`} onClick={() => setOn(!on)}><span>Kill</span></button>;
}

function mount(workspace: "studio" | "booth" = "studio", decks: 2 | 4 = 2, before?: (services: ReturnType<typeof testServices>) => void) {
  const services = testServices();
  disposers.push(services.dispose);
  before?.(services);
  services.studio.start();
  render(
    <ServicesProvider services={services}>
      <HintProvider value={new ShellHints()}>
        <button type="button" data-hint="Play or pause deck A" data-command="deck.play_pause" data-command-params={JSON.stringify({ deck: 1 })}>Play</button>
        <Toggle />
        <button type="button" disabled data-hint="Sync deck B" data-hint-disabled="Load a track first">Sync</button>
        <Speaker />
        <HintBar workspace={workspace} decks={decks} />
      </HintProvider>
    </ServicesProvider>,
  );
  return services;
}

describe("HintBar", () => {
  it("describes a control from data-hint, its registry key and why it is disabled", () => {
    const host = document.createElement("div");
    host.innerHTML = `<button data-hint="Play or pause deck A" data-command="deck.play_pause" data-command-params='{"deck":1}'><span>▶</span></button><button disabled data-hint="Sync" data-hint-disabled="Load a track first"></button><button aria-label="Close"></button>`;
    const [play, sync, close] = [...host.querySelectorAll("button")];
    expect(describeControl(play!.firstElementChild, false)).toBe("Play or pause deck A · X");
    expect(describeControl(sync!, false)).toBe("Sync · Load a track first");
    expect(describeControl(close!, false)).toBe("Close");
    expect(describeControl(host, false)).toBeNull();
  });

  it("names the key bound to the control's own deck and pad, and none where no key is bound", () => {
    const host = document.createElement("div");
    const control = (command: string, params: object) => {
      const button = document.createElement("button");
      Object.assign(button.dataset, { hint: "Control", command, commandParams: JSON.stringify(params) });
      host.append(button);
      return describeControl(button, false);
    };
    expect(control("deck.hotcue", { deck: 1, index: 3 })).toBe("Control · 3");
    expect(control("deck.hotcue", { deck: 2, index: 1 })).toBe("Control · 7");
    expect(control("deck.hotcue", { deck: 1, index: 6 })).toBe("Control");
    expect(control("deck.sync.toggle", { deck: 2 })).toBe("Control · .");
    expect(control("deck.play_pause", { deck: 3 })).toBe("Control · Shift X");
    expect(control("deck.play_pause", {})).toBe("Control");
    expect(control("deck.loop.toggle", { deck: 1, beats: 8 })).toBe("Control");
    expect(control("deck.loop.toggle", { deck: 1, beats: 4 })).toBe("Control · V");
    // A param bound when the key fires matches any control.
    expect(control("track.rate", { rating: 3 })).toBe("Control · Ctrl 3");
    // A command whose key has no fixed params.
    expect(control("view.help", {})).toBe("Control · ?");
  });

  it("describes the hovered control again when it changes under a still pointer", async () => {
    mount();
    const bar = screen.getByRole("contentinfo", { name: "Hint bar" });
    const kill = screen.getByText("Kill");
    fireEvent.pointerOver(kill);
    expect(bar).toHaveTextContent("Kill Vocals, deck B: off");
    fireEvent.click(kill);
    await waitFor(() => expect(bar).toHaveTextContent("Kill Vocals, deck B: on"));
    expect(bar).not.toHaveTextContent(": off");
  });

  it("shows the hovered control's hint, and the clock when idle", async () => {
    mount();
    const bar = screen.getByRole("contentinfo", { name: "Hint bar" });
    expect(bar).toHaveTextContent(/Clock/);
    fireEvent.pointerOver(screen.getByRole("button", { name: "Play" }));
    expect(bar).toHaveTextContent("Play or pause deck A · X");
    fireEvent.pointerOver(screen.getByRole("button", { name: "Sync" }));
    expect(bar).toHaveTextContent("Sync deck B · Load a track first");
  });

  it("says what a control asked it to, and carries notifications in the centre", async () => {
    const services = mount();
    fireEvent.click(screen.getByRole("button", { name: "Eject" }));
    expect(screen.getByRole("contentinfo", { name: "Hint bar" })).toHaveTextContent("Hold to eject deck A");
    act(() => services.studio.fail("Library", "The library is read-only."));
    const notice = await screen.findByText("The library is read-only.");
    expect(notice.closest("[aria-live=polite]")).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss notification" }));
    await waitFor(() => expect(screen.queryByText("The library is read-only.")).toBeNull());
  });

  it("announces what the shell says, but not what is under the pointer", () => {
    mount();
    const spoken = () => [...document.querySelectorAll(".visually-hidden[aria-live=polite]")].map((region) => region.textContent).join("");
    fireEvent.pointerOver(screen.getByRole("button", { name: "Play" }));
    expect(spoken()).toBe("");
    fireEvent.click(screen.getByRole("button", { name: "Eject" }));
    expect(spoken()).toBe("Hold to eject deck A");
  });

  it("clears an engine refusal from the centre once the deck it named is fine again", async () => {
    const services = mount();
    const message = "No track is loaded on this deck.";
    const deckError = (error: DeckError | null) => services.studio.state.update((state) => ({
      ...state, notice: error ? { component: "Engine", message } : state.notice,
      decks: { ...state.decks, 1: { ...state.decks[1], error } },
    }));
    act(() => deckError({ code: "deck_empty", message }));
    expect(await screen.findByText(message)).toBeInTheDocument();
    act(() => deckError(null));
    await waitFor(() => expect(screen.queryByText(message)).toBeNull());
    expect(services.studio.state.get().notice).toBeNull();
  });

  it("warns when the window is too small for Booth", () => {
    Object.assign(window, { innerWidth: 1440, innerHeight: 810 });
    mount("booth", 4);
    expect(screen.getByText(/Window too small for Booth: 1440×870 needed/)).toBeInTheDocument();
  });

  it("does not warn in Studio or when Booth fits", () => {
    Object.assign(window, { innerWidth: 1680, innerHeight: 1050 });
    mount("booth", 2);
    expect(screen.queryByText(/Window too small/)).toBeNull();
  });

  it("names a scan by its source's display name and keeps the percentage whole", async () => {
    const listeners: ((event: LibraryEvent) => void)[] = [];
    mount("studio", 2, (services) => {
      const subscribe = services.library.subscribe.bind(services.library);
      services.library.subscribe = (listener) => {
        listeners.push(listener);
        return subscribe(listener);
      };
    });
    const source = "org.mint.source.local-files";
    act(() => listeners.forEach((listener) => listener({ type: "library.job", job: "job-1", kind: "scan", source, state: "running", done: 7, total: 100 })));
    const job = await screen.findByRole("status", { name: "1 job running: Scanning Local files 7%" });
    expect(job).not.toHaveTextContent("org.mint");
    expect(job.querySelector(".hint-job-percent")).toHaveTextContent("7%");
  });

  it("shows a stem split with its stage and fraction until it ends", async () => {
    const listeners: ((event: StemJobEvent) => void)[] = [];
    mount("studio", 2, (services) => {
      services.host.onStemJob = (listener) => {
        listeners.push(listener);
        return () => undefined;
      };
    });
    const send = (event: StemJobEvent) => act(() => listeners.forEach((listener) => listener(event)));
    send({ type: "stems.started", job_id: "j1", track_hash: "h", model_id: "m", provider: "cpu", device: "CPU" });
    send({ type: "stems.progress", job_id: "j1", stage: "split", fraction: 0.42 });
    expect(await screen.findByRole("status", { name: "1 job running: Splitting stems · splitting 42%" })).toBeInTheDocument();
    send({ type: "stems.done", job_id: "j1", track_hash: "h", model_id: "m", cached: false });
    await waitFor(() => expect(screen.queryByRole("status", { name: /job running/ })).toBeNull());
  });

  it("shows an offline render this window started until its answer comes", async () => {
    let finish: (response: ControlResponse) => void = () => undefined;
    const services = mount("studio", 2, (services) => {
      services.control.run = () => new Promise((resolve) => { finish = resolve; });
    });
    let answer: Promise<ControlResponse> | null = null;
    act(() => { answer = services.commands.run("export.track", { track: "t", path: "/tmp/out.wav" }); });
    expect(await screen.findByRole("status", { name: "1 job running: Rendering track" })).toBeInTheDocument();
    await act(async () => {
      finish({ ok: true, command: "export.track", result: null });
      await answer;
    });
    await waitFor(() => expect(screen.queryByRole("status", { name: /job running/ })).toBeNull());
  });

  it("says where a recording went when it stops", async () => {
    const services = mount();
    const progress = (state: "recording" | "stopped") => act(() => services.studio.state.update((now) => ({ ...now, recording: { state, path: "/home/dj/Music/Mint Studio/Recordings/set.wav", frames: 48_000, bytes: 288_000 } })));
    progress("recording");
    progress("stopped");
    expect((await screen.findAllByText("Recording saved: set.wav in /home/dj/Music/Mint Studio/Recordings")).length).toBeGreaterThan(0);
  });

  it("shows the output device with its latency, details in the tooltip", async () => {
    const services = mount();
    await waitFor(() => expect(services.studio.state.get().output).not.toBeNull());
    const output = await screen.findByLabelText(/^Output: /);
    expect(output).toHaveTextContent(/ · \d+\.\d ms/);
    expect(output.getAttribute("title")).toMatch(/kHz · \d+ frames/);
  });
  it("offers Settings when there is no output device, in Studio", async () => {
    const services = mount();
    await waitFor(() => expect(services.studio.state.get().output).not.toBeNull());
    const settings = vi.fn(() => undefined);
    disposers.push(services.commands.provide("settings", settings));
    act(() => services.mock.engine.loseOutputDevice());
    const link = await screen.findByRole("button", { name: "No output device · choose one in Settings" });
    fireEvent.click(link);
    await waitFor(() => expect(settings).toHaveBeenCalled());
  });

  it("shows the analysis job that moved last, counts the songs done, then says the batch finished", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const listeners: ((event: AnalysisEvent) => void)[] = [];
      mount("studio", 2, (services) => {
        const subscribe = services.analysis.subscribe.bind(services.analysis);
        services.analysis.subscribe = (listener) => {
          listeners.push(listener);
          return subscribe(listener);
        };
      });
      const send = (event: AnalysisEvent) => act(() => listeners.forEach((listener) => listener(event)));
      send({ type: "analysis.started", job_id: "a", priority: "batch" });
      send({ type: "analysis.progress", job_id: "a", stage: "grid", fraction: 0.48 });
      send({ type: "analysis.started", job_id: "b", priority: "batch" });
      send({ type: "analysis.progress", job_id: "b", stage: "key", fraction: 0.2 });
      // One batch for both songs: the stage that moved last as words, the fraction from songs done.
      expect(await screen.findByRole("status", { name: "1 job running: Analysing · key · 0 of 2 done 0%" })).toBeInTheDocument();
      send({ type: "analysis.done", job_id: "a", track_hash: "h-a", cached: false, seconds: 1 });
      expect(await screen.findByRole("status", { name: "1 job running: Analysing · key · 1 of 2 done 50%" })).toBeInTheDocument();
      send({ type: "analysis.done", job_id: "b", track_hash: "h-b", cached: false, seconds: 1 });
      expect(await screen.findByRole("status", { name: "Analysed 2 songs" })).toBeInTheDocument();
      act(() => { vi.advanceTimersByTime(BATCH_DONE_MS + 10); });
      await waitFor(() => expect(screen.queryByText("Analysed 2 songs")).toBeNull());
    } finally {
      vi.useRealTimers();
    }
  });

  it("counts a batch this window queued as n of N, and finishes once none is left queued", async () => {
    const listeners: ((event: AnalysisEvent) => void)[] = [];
    const services = mount("studio", 2, (services) => {
      const subscribe = services.analysis.subscribe.bind(services.analysis);
      services.analysis.subscribe = (listener) => {
        listeners.push(listener);
        return subscribe(listener);
      };
    });
    const send = (event: AnalysisEvent) => act(() => listeners.forEach((listener) => listener(event)));
    // As BatchedAnalysis holds a three-song batch: a and b queued behind the running c.
    act(() => services.analysis.queued.set(new Set(["a", "b", "c"])));
    send({ type: "analysis.started", job_id: "c", priority: "batch" });
    send({ type: "analysis.progress", job_id: "c", stage: "grid", fraction: 0.5 });
    expect(await screen.findByRole("status", { name: "1 job running: Analysing · grid · 0 of 3 done 0%" })).toBeInTheDocument();
    act(() => services.analysis.queued.set(new Set(["a", "b"])));
    send({ type: "analysis.done", job_id: "c", track_hash: "h-c", cached: false, seconds: 1 });
    send({ type: "analysis.started", job_id: "a", priority: "batch" });
    send({ type: "analysis.progress", job_id: "a", stage: "key", fraction: 0.1 });
    expect(await screen.findByRole("status", { name: "1 job running: Analysing · key · 1 of 3 done 33%" })).toBeInTheDocument();
    act(() => services.analysis.queued.set(new Set()));
    send({ type: "analysis.failed", job_id: "a", error_code: "decode_failed", message: "Not audio." });
    expect(await screen.findByRole("status", { name: "Analysed 1 song" })).toBeInTheDocument();
  });

  it("keeps a batch's fraction from going backwards as each song's stages restart, and keeps the chip between songs", async () => {
    const listeners: ((event: AnalysisEvent) => void)[] = [];
    const services = mount("studio", 2, (services) => {
      const subscribe = services.analysis.subscribe.bind(services.analysis);
      services.analysis.subscribe = (listener) => {
        listeners.push(listener);
        return subscribe(listener);
      };
    });
    const send = (event: AnalysisEvent) => act(() => listeners.forEach((listener) => listener(event)));
    const bar = () => document.querySelector<HTMLElement>(".hint-job-bar > span");
    const seen: number[] = [];
    const sample = () => {
      const job = screen.getByRole("status", { name: /^1 job running: Analysing/ });
      expect(job).toBeInTheDocument();
      seen.push(Number.parseFloat(bar()!.style.width));
    };
    act(() => services.analysis.queued.set(new Set(["a", "b", "c", "d"])));
    for (const [index, song] of ["a", "b"].entries()) {
      send({ type: "analysis.started", job_id: song, priority: "batch" });
      sample();
      for (const [stage, fraction] of [["decode", 0.9], ["grid", 0.05], ["loudness", 0.6], ["sections", 0.2]] as const) {
        send({ type: "analysis.progress", job_id: song, stage, fraction });
        sample();
        expect(screen.getByRole("status", { name: new RegExp(`· ${stage} · ${index} of 4 done`) })).toBeInTheDocument();
      }
      act(() => services.analysis.queued.update((queued) => new Set([...queued].filter((one) => one !== song))));
      send({ type: "analysis.done", job_id: song, track_hash: `h-${song}`, cached: false, seconds: 1 });
      // Between songs the chip stays, counting the song just done.
      sample();
      expect(screen.getByRole("status", { name: `1 job running: Analysing · sections · ${index + 1} of 4 done ${(index + 1) * 25}%` })).toBeInTheDocument();
    }
    expect(seen).toEqual([...seen].sort((a, b) => a - b));
    expect(seen.at(-1)).toBe(50);
  });
});
