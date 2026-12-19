import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../services";
import type { AppWindow } from "../shell/appWindow";
import type { StudioState } from "../state/studio";
import { editorStore } from "../panels/editor/session";
import { testServices } from "../testServices";
import { Workspace } from "./Workspace";

let disposers: (() => void)[] = [];
// Sheets load their code on first open; load it before the clock starts, as a second open in the app would find it.
beforeAll(async () => { await Promise.all([import("../panels/settings/SettingsPanel")]); });
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });
// jsdom lays nothing out: the docks get the room a 1680 × 1050 window gives them, so default layouts are the desk's.
beforeAll(() => {
  for (const [property, size] of [["clientWidth", 1680 - 8], ["clientHeight", 1050 - 80]] as const) {
    Object.defineProperty(HTMLElement.prototype, property, { configurable: true, get(this: HTMLElement) { return this.classList.contains("dock-frame") ? size : 0; } });
  }
});
afterAll(() => {
  Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
});

function fakeWindow() {
  let guard: (() => boolean) | null = null;
  const appWindow: AppWindow = {
    quit: vi.fn(async () => undefined),
    zoom: vi.fn(async () => undefined),
    onCloseRequested: (mayClose) => {
      guard = mayClose;
      return () => { guard = null; };
    },
  };
  return { appWindow, close: () => guard?.() ?? true };
}

async function mount() {
  const services = testServices();
  disposers.push(services.dispose);
  await services.profiles.init();
  services.studio.start();
  services.commands.start();
  const window = fakeWindow();
  render(<ServicesProvider services={services}><Workspace appWindow={window.appWindow} /></ServicesProvider>);
  await screen.findAllByRole("region", { name: "Mixer" });
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  const sent: string[] = [];
  const send = services.engine.send.bind(services.engine);
  services.engine.send = (command) => {
    sent.push(command.cmd);
    return send(command);
  };
  return { services, sent, window };
}

const withDeck = (state: StudioState, deck: 1 | 3, change: { playing?: boolean; loaded?: boolean }): StudioState => ({
  ...state,
  decks: {
    ...state.decks,
    [deck]: {
      ...state.decks[deck], stage: change.loaded ? "ready" : state.decks[deck].stage,
      track: change.loaded ? { id: "t", title: "Fictional Song", artist: "Test Cards" } as StudioState["decks"][1]["track"] : state.decks[deck].track,
      transport: { ...state.decks[deck].transport, playing: change.playing ?? state.decks[deck].transport.playing },
    },
  },
});

describe("Workspace", () => {
  it("lays out the default panels with the top bar and the hint bar", async () => {
    await mount();
    expect(screen.getAllByRole("region", { name: "Deck A" }).length).toBeGreaterThan(0);
    expect(screen.getAllByRole("region", { name: "Library" }).length).toBeGreaterThan(0);
    expect(screen.getByRole("group", { name: "Master clock" })).toBeInTheDocument();
    expect(screen.getByRole("contentinfo", { name: "Hint bar" })).toBeInTheDocument();
  });

  it("switches workspace and deck count without a word to the engine", async () => {
    const { services, sent } = await mount();
    const user = userEvent.setup();
    await user.click(screen.getByRole("radio", { name: "4 decks" }));
    await waitFor(() => expect(screen.getAllByRole("region", { name: "Deck C" }).length).toBeGreaterThan(0));
    await user.click(screen.getByRole("radio", { name: "Booth" }));
    await waitFor(() => expect(screen.getByRole("radio", { name: "Booth" })).toHaveAttribute("aria-checked", "true"));
    expect(services.profiles.state.get().settings).toMatchObject({ workspace: "booth", decks: 4 });
    expect(screen.queryAllByRole("region", { name: "Stem rack" })).toHaveLength(0);
    await user.keyboard("{Control>}b{/Control}");
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("studio"));
    expect(sent).toEqual([]);
  });

  it("keeps a layout per workspace and deck count", async () => {
    const { services } = await mount();
    const user = userEvent.setup();
    await user.click(screen.getByRole("radio", { name: "Booth" }));
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("booth"));
    await user.click(screen.getByRole("radio", { name: "Studio" }));
    await waitFor(() => expect(services.profiles.layout("booth-2")).not.toBeNull());
    expect(services.profiles.layout("studio-2")).not.toBeNull();
    expect(services.profiles.layout("studio-4")).toBeNull();
  });

  it("closes Studio sheets on the switch to Booth and keeps them closed", async () => {
    const { services } = await mount();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await waitFor(() => expect(screen.getAllByRole("region", { name: "Settings" }).length).toBeGreaterThan(0));
    await user.click(screen.getByRole("radio", { name: "Booth" }));
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("booth"));
    // The gear stays where it was, disabled, and says why.
    const gear = screen.getByRole("button", { name: "Settings" });
    expect(gear).toHaveAttribute("aria-disabled", "true");
    await user.click(gear);
    expect(screen.queryAllByRole("region", { name: "Settings" })).toHaveLength(0);
    expect(screen.getByRole("contentinfo", { name: "Hint bar" })).toHaveTextContent("Settings open in Studio");
    await user.click(screen.getByRole("radio", { name: "Studio" }));
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("studio"));
    expect(screen.queryAllByRole("region", { name: "Settings" })).toHaveLength(0);
  });

  it("names Booth's dimmer levels in percent and groups deck count and dimmer under one button", async () => {
    const { services } = await mount();
    const user = userEvent.setup();
    await user.click(screen.getByRole("radio", { name: "Booth" }));
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("booth"));
    const inline = screen.getByRole("radiogroup", { name: "Dimmer" });
    expect(within(inline).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["100 %", "70 %", "45 %"]);
    const menu = screen.getByRole("button", { name: "Decks 2, dimmer 100 %" });
    await user.click(menu);
    const group = screen.getByRole("group", { name: "Deck count and dimmer" });
    await waitFor(() => expect(within(group).getByRole("radio", { name: "2 decks" })).toHaveFocus());
    // A choice is one shot: the popover closes rather than staying over deck B's header, and focus goes back to its button.
    await user.click(within(group).getByRole("radio", { name: "70 %" }));
    await waitFor(() => expect(services.profiles.state.get().settings.dim).toBe(70));
    expect(screen.queryByRole("group", { name: "Deck count and dimmer" })).toBeNull();
    expect(screen.getByRole("button", { name: "Decks 2, dimmer 70 %" })).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Decks 2, dimmer 70 %" }));
    await user.click(within(screen.getByRole("group", { name: "Deck count and dimmer" })).getByRole("radio", { name: "4 decks" }));
    await waitFor(() => expect(services.profiles.state.get().settings.decks).toBe(4));
    expect(screen.queryByRole("group", { name: "Deck count and dimmer" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Decks 4, dimmer 70 %" }));
    await user.click(within(screen.getByRole("group", { name: "Deck count and dimmer" })).getByRole("radio", { name: "2 decks" }));
    await waitFor(() => expect(services.profiles.state.get().settings.decks).toBe(2));
    expect(screen.queryByRole("group", { name: "Deck count and dimmer" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Decks 2, dimmer 70 %" }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("group", { name: "Deck count and dimmer" })).toBeNull();
    expect(screen.getByRole("button", { name: "Decks 2, dimmer 70 %" })).toHaveFocus();
    // Tab past its last control closes it rather than leaving it open over the desk.
    await user.click(screen.getByRole("button", { name: "Decks 2, dimmer 70 %" }));
    await waitFor(() => expect(within(screen.getByRole("group", { name: "Deck count and dimmer" })).getByRole("radio", { name: "2 decks" })).toHaveFocus());
    await user.tab();
    await user.tab();
    expect(screen.queryByRole("group", { name: "Deck count and dimmer" })).toBeNull();
  });

  it("opens the command palette with its registry key; help is never a dialog", async () => {
    const { services } = await mount();
    const user = userEvent.setup();
    const help = screen.getByRole("button", { name: "Keyboard shortcuts" });
    help.focus();
    await user.keyboard("{Control>}k{/Control}");
    expect(await screen.findByRole("combobox", { name: "Search commands" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("combobox", { name: "Search commands" })).toBeNull();
    expect(help).toHaveFocus();
    await user.click(help);
    expect(screen.getByRole("region", { name: "Keyboard shortcuts" })).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.keyboard("{Escape}");
    await act(() => services.profiles.update({ workspace: "booth" }));
    await user.click(screen.getByRole("button", { name: "Keyboard shortcuts" }));
    expect(screen.getByRole("region", { name: /Keyboard shortcuts · Booth/ })).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("quits at once when nothing is audible, and asks for a hold while music plays", async () => {
    const { services, window } = await mount();
    await act(() => services.commands.run("app.quit"));
    expect(window.appWindow.quit).toHaveBeenCalledTimes(1);
    act(() => services.studio.state.update((state) => withDeck(state, 1, { playing: true })));
    expect(window.close()).toBe(false);
    const hold = await screen.findByRole("button", { name: "Hold to quit" });
    expect(screen.getByText("Music is playing")).toBeInTheDocument();
    fireEvent.pointerDown(hold, { button: 0, pointerId: 1 });
    await new Promise((resolve) => setTimeout(resolve, 900));
    expect(window.appWindow.quit).toHaveBeenCalledTimes(2);
  });

  it("refuses two decks while deck C plays and asks for a hold while it is only loaded", async () => {
    const { services } = await mount();
    const user = userEvent.setup();
    await user.click(screen.getByRole("radio", { name: "4 decks" }));
    await waitFor(() => expect(services.profiles.state.get().settings.decks).toBe(4));
    act(() => services.studio.state.update((state) => withDeck(state, 3, { loaded: true, playing: true })));
    const response = await services.commands.run("view.decks", { count: 2 });
    expect(response).toMatchObject({ ok: false, error: { domain: "app", domain_code: "decks_playing" } });
    act(() => services.studio.state.update((state) => withDeck(state, 3, { playing: false })));
    const two = screen.getByRole("radio", { name: "2 decks" });
    expect(two).toHaveAttribute("aria-description", "Hold to confirm");
    await user.click(two);
    expect(services.profiles.state.get().settings.decks).toBe(4);
    fireEvent.pointerDown(two, { button: 0, pointerId: 1 });
    await new Promise((resolve) => setTimeout(resolve, 900));
    await waitFor(() => expect(services.profiles.state.get().settings.decks).toBe(2));
    expect(await screen.findByRole("button", { name: /Fictional Song/ })).toBeInTheDocument();
  });

  it("moves focus on a keyboard switch: Booth to deck A, Studio to the library search", async () => {
    const { services } = await mount();
    const user = userEvent.setup();
    screen.getByRole("radio", { name: "Studio" }).focus();
    await user.keyboard("{ArrowRight}");
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("booth"));
    await waitFor(() => expect(document.activeElement?.closest("[aria-label='Deck A']")).not.toBeNull());
    screen.getByRole("radio", { name: "Booth" }).focus();
    await user.keyboard("{ArrowLeft}");
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("studio"));
    await waitFor(() => expect(document.activeElement).toHaveAttribute("type", "search"));
  });

  it("keeps both workspaces built: a switch hides the other dock's panels instead of rebuilding them", async () => {
    const { services } = await mount();
    const user = userEvent.setup();
    // In the dock a panel's body is a named group: the dock's group is the one region with that name (no landmark said twice).
    const library = screen.getByRole("group", { name: "Library" });
    expect(library).toHaveAttribute("data-panel-body");
    expect(screen.getAllByRole("region", { name: "Library" }).filter((region) => region.contains(library))).toHaveLength(1);
    expect(library.closest("[data-dock]")).toHaveAttribute("data-dock", "studio");
    await user.click(screen.getByRole("radio", { name: "Booth" }));
    await waitFor(() => expect(services.profiles.state.get().settings.workspace).toBe("booth"));
    // The Studio library is out of reach (in the parked dock) but still the same element.
    expect(library.isConnected).toBe(true);
    expect(library.closest("[data-dock]")).toHaveAttribute("data-parked");
    expect(screen.queryAllByRole("group", { name: "Library" })).not.toContain(library);
    await user.click(screen.getByRole("radio", { name: "Studio" }));
    await waitFor(() => expect(screen.getAllByRole("group", { name: "Library" })).toContain(library));
    expect(library.closest("[data-dock]")).not.toHaveAttribute("data-parked");
  });

  it("brings the track editor forward for view.editor, pointed at the track, though it was not on screen", async () => {
    const { services } = await mount();
    const entry = await services.library.tracksEnsure({ plugin_id: "org.mint.source.local-files", track: { id: "edit-me", title: "Fictional Edit", artist: "Nobody" } });
    const editorShown = () => screen.queryAllByRole("group", { name: "Track editor" }).some((body) => body.hasAttribute("data-panel-body"));
    expect(editorShown()).toBe(false);
    const response = await act(async () => services.commands.run("view.editor", { track: entry.uid }));
    expect(response.ok).toBe(true);
    expect(editorStore(services.studio).get().target).toEqual({ kind: "track", track: entry.uid });
    await waitFor(() => expect(editorShown()).toBe(true));
  });

  it("maximises a Studio tab's group on a double-click on its tab, and puts the layout back on another", async () => {
    await mount();
    const user = userEvent.setup();
    const studio = document.querySelector<HTMLElement>('[data-dock="studio"]')!;
    const tab = [...studio.querySelectorAll<HTMLElement>(".dv-tab")].find((one) => one.textContent?.trim() === "Set")!;
    const mixer = within(studio).getByRole("group", { name: "Mixer" });
    const hidden = (element: Element) => element.closest(".dv-view:not(.visible)") !== null;
    expect(hidden(mixer)).toBe(false);
    await user.dblClick(tab);
    await waitFor(() => expect(hidden(mixer)).toBe(true));
    expect(within(studio).getByRole("group", { name: "Set" })).toBeInTheDocument();
    await user.dblClick(tab);
    await waitFor(() => expect(hidden(mixer)).toBe(false));
  });

  it("marks the panels already open in the Panels menu", async () => {
    await mount();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Panels" }));
    const menu = await screen.findByRole("menu", { name: "Panels" });
    // Open panels are checked items; a sheet is named by its title alone ("Sheets" is a heading, not part of the name).
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Library" })).toHaveAttribute("aria-checked", "true");
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Settings" })).toHaveAttribute("aria-checked", "false");
    await waitFor(() => expect(within(menu).getByRole("menuitemcheckbox", { name: "Waveforms" })).toHaveFocus());
    expect(within(menu).getByRole("menuitem", { name: "Reset layout" })).toBeInTheDocument();
    // Tab leaves the menu and closes it.
    await user.tab();
    expect(screen.queryByRole("menu", { name: "Panels" })).toBeNull();
  });
});
