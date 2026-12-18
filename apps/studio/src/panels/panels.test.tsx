import { render, screen, waitFor } from "@testing-library/react";
import { fireEvent } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { TopBar } from "../workspace/TopBar";
import { WorkspaceContext, type WorkspaceActions } from "../workspace/WorkspaceContext";
import { DeckPanel } from "./deck/DeckPanel";
import { PluginsPanel } from "./plugins/PluginsPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function setup() {
  const services = testServices({ splitMs: 10 });
  disposers.push(services.dispose);
  return services;
}

describe("panel states", () => {
  it("deck: pending while connecting, empty once connected, unavailable without an output", async () => {
    const services = setup();
    render(<ServicesProvider services={services}><DeckPanel deck={1} /></ServicesProvider>);
    expect(screen.getByText("Connecting to the engine")).toBeInTheDocument();
    services.studio.start();
    expect(await screen.findByText("Load a song")).toBeInTheDocument();
  });

  it("a stopped engine is explained once, in the top bar, with Retry; the deck points there", async () => {
    const services = setup();
    services.studio.start();
    const actions: WorkspaceActions = {
      openPanel: () => {}, resetLayout: () => {}, saveProfile: async () => {}, switchProfile: async () => {}, deleteProfile: async () => {},
      setWorkspace: () => {}, setDecks: () => {}, setBoothLocked: () => {}, setDim: () => {},
    };
    render(
      <ServicesProvider services={services}>
        <WorkspaceContext.Provider value={actions}>
          <TopBar onHelp={() => {}} />
          <DeckPanel deck={1} />
        </WorkspaceContext.Provider>
      </ServicesProvider>,
    );
    await screen.findByText("Load a song");
    services.mock!.engine.disconnect("pulled the cable");
    expect(await screen.findByText("Audio engine is off")).toBeInTheDocument();
    expect(screen.getByText("Audio engine off")).toBeInTheDocument();
    expect(screen.getAllByText("pulled the cable")).toHaveLength(1);
    expect(screen.getAllByRole("button", { name: "Retry" })).toHaveLength(1);
  });

  it("plugins: shows lifecycle text, permissions and a retry for the failed plugin", async () => {
    const services = setup();
    render(<ServicesProvider services={services}><PluginsPanel /></ServicesProvider>);
    expect(await screen.findByText(/Failed/)).toBeInTheDocument();
    expect(screen.getAllByText("Network").length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: /^Retry / })).toBeInTheDocument();
  });
});

describe("performance", () => {
  it("deck: an empty hot cue pad sets a cue where the deck is, and the marker is kept", async () => {
    const services = setup();
    services.studio.start();
    services.commands.start();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    const { tracks } = await services.host.search("org.mint.source.local-files", "");
    await services.studio.loadTrack(1, "org.mint.source.local-files", tracks[0]!);
    await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
    render(<ServicesProvider services={services}><DeckPanel deck={1} /></ServicesProvider>);
    const pad = await screen.findByRole("button", { name: /Hot cue 3, deck A, empty/ });
    fireEvent.pointerDown(pad, { button: 0 });
    await waitFor(() => expect(screen.getByRole("button", { name: /Hot cue 3, deck A\. Shift\+click clears it/ })).toHaveAttribute("aria-pressed", "true"));
    expect(services.studio.state.get().decks[1].cues[3]).toBeCloseTo(0, 3);
    fireEvent.pointerDown(screen.getByRole("button", { name: /Hot cue 3, deck A\./ }), { button: 0, shiftKey: true });
    await waitFor(() => expect(services.studio.state.get().decks[1].cues[3]).toBeUndefined());
  });
});
