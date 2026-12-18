import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../services";
import type { LibraryEvent } from "../bridge/library";
import type { DeckError } from "../state/decks";
import { testServices } from "../testServices";
import { describeControl, HintBar } from "./HintBar";
import { HintProvider, ShellHints, useHint } from "./hints";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function Speaker() {
  const say = useHint();
  return <button type="button" onClick={() => say("Hold to eject deck A")}>Eject</button>;
}

function mount(workspace: "studio" | "booth" = "studio", decks: 2 | 4 = 2, before?: (services: ReturnType<typeof testServices>) => void) {
  const services = testServices();
  disposers.push(services.dispose);
  before?.(services);
  services.studio.start();
  render(
    <ServicesProvider services={services}>
      <HintProvider value={new ShellHints()}>
        <button type="button" data-hint="Play or pause deck A" data-command="deck.play_pause">Play</button>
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
    host.innerHTML = `<button data-hint="Play or pause deck A" data-command="deck.play_pause"><span>▶</span></button><button disabled data-hint="Sync" data-hint-disabled="Load a track first"></button><button aria-label="Close"></button>`;
    const [play, sync, close] = [...host.querySelectorAll("button")];
    expect(describeControl(play!.firstElementChild, false)).toBe("Play or pause deck A · X");
    expect(describeControl(sync!, false)).toBe("Sync · Load a track first");
    expect(describeControl(close!, false)).toBe("Close");
    expect(describeControl(host, false)).toBeNull();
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

  it("shows the output device with its latency, details in the tooltip", async () => {
    const services = mount();
    await waitFor(() => expect(services.studio.state.get().output).not.toBeNull());
    const output = await screen.findByLabelText(/^Output: /);
    expect(output).toHaveTextContent(/ · \d+\.\d ms/);
    expect(output.getAttribute("title")).toMatch(/kHz · \d+ frames/);
  });
});
