import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { describeControl, HintBar } from "./HintBar";
import { HintProvider, ShellHints, useHint } from "./hints";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function Speaker() {
  const say = useHint();
  return <button type="button" onClick={() => say("Hold to eject deck A")}>Eject</button>;
}

function mount(workspace: "studio" | "booth" = "studio", decks: 2 | 4 = 2) {
  const services = testServices();
  disposers.push(services.dispose);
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

  it("warns when the window is too small for Booth", () => {
    Object.assign(window, { innerWidth: 1680, innerHeight: 1050 });
    mount("booth", 4);
    expect(screen.getByText(/Window too small for Booth: 1920×1080 needed/)).toBeInTheDocument();
  });

  it("does not warn in Studio or when Booth fits", () => {
    Object.assign(window, { innerWidth: 1680, innerHeight: 1050 });
    mount("booth", 2);
    expect(screen.queryByText(/Window too small/)).toBeNull();
  });
});
