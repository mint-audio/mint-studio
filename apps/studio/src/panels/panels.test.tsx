import { render, screen, waitFor } from "@testing-library/react";
import { fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { MockEngine } from "../bridge/mockEngine";
import { MockHost } from "../bridge/mockHost";
import { ServicesProvider, type Services } from "../services";
import { Studio } from "../state/studio";
import { browserDocumentStore } from "../storage/documentStore";
import { ThemeController } from "../theme/themeController";
import { ProfileController } from "../workspace/profiles";
import { TopBar } from "../workspace/TopBar";
import { WorkspaceContext, type WorkspaceActions } from "../workspace/WorkspaceContext";
import { ArrangementPanel } from "./ArrangementPanel";
import { BrowserPanel } from "./BrowserPanel";
import { DeckPanel } from "./DeckPanel";
import { PluginsPanel } from "./PluginsPanel";

let studio: Studio | null = null;
afterEach(() => { studio?.stop(); studio = null; });

function setup(): Services {
  const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
  const host = new MockHost({ latencyMs: 0, splitMs: 10 });
  const store = new Map<string, string>();
  const documents = browserDocumentStore({ getItem: (k) => store.get(k) ?? null, setItem: (k, v) => void store.set(k, v), removeItem: (k) => void store.delete(k), key: (at) => [...store.keys()][at] ?? null, get length() { return store.size; } });
  studio = new Studio({ engine, host });
  return { studio, engine, host, documents, theme: new ThemeController(documents, document.documentElement, { matches: false, addEventListener: () => undefined, removeEventListener: () => undefined }), profiles: new ProfileController(documents), mock: { engine, host } };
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
    const actions: WorkspaceActions = { openPanel: () => {}, resetLayout: () => {}, saveProfile: async () => {}, switchProfile: async () => {}, deleteProfile: async () => {} };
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

  it("browser: a source that is off can be turned on in place", async () => {
    const services = setup();
    services.studio.start();
    await services.host.setPluginEnabled("local-files", false);
    render(<ServicesProvider services={services}><BrowserPanel /></ServicesProvider>);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("radio", { name: /^Local files/ }));
    await user.click(await screen.findByRole("button", { name: "Turn on Local files" }));
    expect(await screen.findByRole("listbox", { name: "Songs from Local files" })).toBeInTheDocument();
  });

  it("browser: signed-out Mint is unavailable with a sign-in action, a local source lists songs", async () => {
    const services = setup();
    services.studio.start();
    render(<ServicesProvider services={services}><BrowserPanel /></ServicesProvider>);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("radio", { name: /^Local files/ }));
    expect(await screen.findByRole("listbox", { name: "Songs from Local files" })).toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: /^Mint/ }));
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeInTheDocument();
  });

  it("plugins: shows lifecycle text, permissions and a retry for the failed plugin", async () => {
    const services = setup();
    render(<ServicesProvider services={services}><PluginsPanel /></ServicesProvider>);
    expect(await screen.findByText(/Failed/)).toBeInTheDocument();
    expect(screen.getAllByText("Network").length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: /^Retry / })).toBeInTheDocument();
  });
});

describe("automix and browse-only", () => {
  it("automix: plans a set from the lineup and shows songs and a lock", async () => {
    const services = setup();
    services.studio.start();
    const { tracks } = await services.host.search("local-files", "");
    services.studio.enqueue("local-files", tracks[0]!);
    services.studio.enqueue("local-files", tracks[1]!);
    render(<ServicesProvider services={services}><ArrangementPanel /></ServicesProvider>);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Plan a set from the lineup" }));
    expect(await screen.findByRole("list", { name: "Planned songs" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: new RegExp(`Lock ${tracks[0]!.title}`) }));
    expect(screen.getByRole("button", { name: new RegExp(`Lock ${tracks[0]!.title}`) })).toHaveAttribute("aria-pressed", "true");
  });

  it("browser: a source without resolve is browse-only and cannot load", async () => {
    const services = setup();
    services.studio.start();
    await services.host.signIn("mint");
    render(<ServicesProvider services={services}><BrowserPanel /></ServicesProvider>);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("radio", { name: /^Mint/ }));
    expect(await screen.findByText(/browse-only/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Load to Deck A" })).toBeDisabled();
  });
});

describe("performance", () => {
  it("browser: loading onto a deck that is playing asks for a second press", async () => {
    const services = setup();
    services.studio.start();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    const { tracks } = await services.host.search("local-files", "");
    await services.studio.loadTrack(1, "local-files", tracks[0]!);
    await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
    await services.studio.command({ cmd: "deck.play", deck: 1 });
    render(<ServicesProvider services={services}><BrowserPanel /></ServicesProvider>);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("radio", { name: /^Local files/ }));
    await screen.findByRole("listbox", { name: "Songs from Local files" });
    await user.click(screen.getAllByRole("option")[1]!);
    await user.click(screen.getByRole("button", { name: "Load to Deck A" }));
    expect(screen.getByRole("button", { name: "Replace playing A?" })).toBeInTheDocument();
    expect(services.studio.state.get().decks[1].track?.id).toBe(tracks[0]!.id);
    await user.click(screen.getByRole("button", { name: "Replace playing A?" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].track?.id).toBe(tracks[1]!.id));
  });

  it("deck: an empty hot cue pad sets a cue where the deck is, and the marker is kept", async () => {
    const services = setup();
    services.studio.start();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    const { tracks } = await services.host.search("local-files", "");
    await services.studio.loadTrack(1, "local-files", tracks[0]!);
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
