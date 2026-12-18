import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { WorkspaceContext, type WorkspaceActions } from "../../workspace/WorkspaceContext";
import { setupFlowFor } from "../setup/flow";
import { preferencesFor } from "./preferences";
import { SettingsPanel } from "./SettingsPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function renderSettings() {
  const services = testServices();
  services.studio.start();
  services.commands.start();
  disposers.push(() => { setupFlowFor(services).dispose(); services.dispose(); });
  const actions: WorkspaceActions = {
    openPanel: vi.fn(), resetLayout: vi.fn(), saveProfile: vi.fn(async () => undefined), switchProfile: vi.fn(async () => undefined),
    deleteProfile: vi.fn(async () => undefined), setWorkspace: vi.fn(), setDecks: vi.fn(), setBoothLocked: vi.fn(), setDim: vi.fn(),
  };
  render(
    <ServicesProvider services={services}>
      <WorkspaceContext.Provider value={actions}><SettingsPanel /></WorkspaceContext.Provider>
    </ServicesProvider>,
  );
  return { services, actions, user: userEvent.setup() };
}

describe("Settings", () => {
  it("lists its sections as vertical tabs that the arrow keys move through", async () => {
    const { user } = renderSettings();
    const list = screen.getByRole("tablist", { name: "Settings sections" });
    expect(within(list).getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Audio", "Decks", "Keyboard", "Controllers", "Library", "Stems", "Appearance", "About", "Demo controls"]);
    expect(screen.getByRole("heading", { name: "Audio" })).toBeInTheDocument();
    within(list).getByRole("tab", { name: "Audio" }).focus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("heading", { name: "Decks and playing" })).toBeInTheDocument();
    expect(within(list).getByRole("tab", { name: "Decks" })).toHaveFocus();
  });

  it("shows the output the engine reports and sends the chosen device as a registry command", async () => {
    const { user, services } = renderSettings();
    expect(await screen.findByText("Playing through")).toBeInTheDocument();
    const run = vi.spyOn(services.commands, "run");
    await user.click(await screen.findByRole("button", { name: "Use this output" }));
    expect(run).toHaveBeenCalledWith("app.output.configure", expect.objectContaining({ master: expect.objectContaining({ device_id: expect.any(String) }), cue: null }));
  });

  it("switches the deck count through the workspace and keeps playing preferences per profile", async () => {
    const { user, actions, services } = renderSettings();
    await user.click(screen.getByRole("tab", { name: "Decks" }));
    await user.click(screen.getByRole("radio", { name: "4 decks" }));
    expect(actions.setDecks).toHaveBeenCalledWith(4);
    await user.click(within(screen.getByRole("radiogroup", { name: "Pad launch quantize" })).getByRole("radio", { name: "4 bars" }));
    await user.click(within(screen.getByRole("radiogroup", { name: "Auto-gain" })).getByRole("radio", { name: "Off" }));
    expect(screen.getByRole("slider", { name: "Loudness target" })).toHaveAttribute("aria-disabled", "true");
    const stored = await services.documents.read("settings", "prefs-Default");
    expect(JSON.parse(stored!)).toMatchObject({ quantize: { launch: "4bars" }, auto_gain: { on: false } });
  });

  it("rebinds a key by pressing it, and asks before taking a key another command has", async () => {
    const { user, services } = renderSettings();
    await user.click(screen.getByRole("tab", { name: "Keyboard" }));
    await user.type(screen.getByRole("searchbox"), "play / pause deck a");
    await user.click(screen.getByRole("button", { name: /^Play \/ pause · Deck A: X\. Change$/ }));
    const listening = screen.getByRole("button", { name: /Press the new key/ });
    expect(listening).toHaveFocus();
    await user.keyboard("{Tab}");
    expect(screen.getByRole("alert")).toHaveTextContent("Tab moves focus between controls, so it cannot be a shortcut.");
    expect(listening).toHaveFocus();
    await user.keyboard("{Control>}k{/Control}");
    const conflict = screen.getByRole("alert");
    expect(conflict).toHaveTextContent("Ctrl K already runs Command palette");
    await user.click(within(conflict).getByRole("button", { name: "Use it here, unbind there" }));
    expect(screen.getByRole("button", { name: /^Play \/ pause · Deck A: Ctrl K\. Change$/ })).toBeInTheDocument();
    const keys = preferencesFor(services).state.get().preferences.keys;
    expect(keys["deck.play_pause#0"]).toMatchObject({ code: "KeyK", mods: ["primary"] });
    expect(Object.entries(keys).find(([id]) => id.startsWith("view.palette#"))?.[1]).toBeNull();
    await user.click(screen.getByRole("button", { name: "Reset the key of Play / pause · Deck A" }));
    expect(screen.getByRole("button", { name: /^Play \/ pause · Deck A: X\. Change$/ })).toBeInTheDocument();
  });

  it("cancels listening with Escape and keeps the key", async () => {
    const { user } = renderSettings();
    await user.click(screen.getByRole("tab", { name: "Keyboard" }));
    await user.type(screen.getByRole("searchbox"), "play / pause deck b");
    await user.click(screen.getByRole("button", { name: "Play / pause · Deck B: ,. Change" }));
    expect(screen.getByRole("button", { name: /Press the new key/ })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("button", { name: /Press the new key/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Play / pause · Deck B: ,. Change" })).toBeInTheDocument();
  });

  it("pins a controller to a mapping", async () => {
    const { user, services } = renderSettings();
    const pin = vi.spyOn(services.host.hardware, "pin");
    await user.click(screen.getByRole("tab", { name: "Controllers" }));
    const card = (await screen.findByText("Mock Controller 1")).closest("li")!;
    await user.selectOptions(within(card).getByRole("combobox", { name: "Mapping" }), "org.mint.mapping.generic-2ch");
    expect(pin).toHaveBeenCalledWith("Mock Controller 1", "org.mint.mapping.generic-2ch");
    expect(await within(card).findByText("Pinned")).toBeInTheDocument();
  });

  it("learns a control: waits for the device, picks the target from the catalog, then binds it", async () => {
    const { user, services } = renderSettings();
    const hardware = services.host.hardware;
    const base = await hardware.snapshot();
    let learning = false;
    let heard = false;
    vi.spyOn(hardware, "snapshot").mockImplementation(async () => ({
      ...base, devices: [{ device: 7, port: "Mock Controller 1", mapping: "org.mint.mapping.generic-2ch", hasOutput: false }],
      learning: learning ? [7] : [], captured: heard ? [{ device: 7, on: "cc:1:22" }] : [],
    }));
    vi.spyOn(hardware, "learnStart").mockImplementation(async () => { learning = true; });
    const assign = vi.spyOn(hardware, "learnAssign").mockResolvedValue("mappings/generic-2ch-user.json");
    await user.click(screen.getByRole("tab", { name: "Controllers" }));
    await user.click(await screen.findByRole("button", { name: "Learn a control…" }));
    expect(await screen.findByText("Move a control on the device…")).toBeInTheDocument();
    const bind = screen.getByRole("button", { name: "Bind" });
    expect(bind).toBeDisabled();
    const search = screen.getByRole("combobox", { name: "Control to bind" });
    await user.type(search, "stem kill");
    await user.keyboard("{Enter}");
    await user.selectOptions(screen.getByRole("combobox", { name: "Deck" }), "2");
    await user.selectOptions(screen.getByRole("combobox", { name: "Stem" }), "drums");
    expect(screen.getByText("deck.2.stem.drums.kill")).toBeInTheDocument();
    heard = true;
    await user.click(screen.getByRole("tab", { name: "Audio" }));
    await user.click(screen.getByRole("tab", { name: "Controllers" }));
    expect(await screen.findByText("cc:1:22")).toBeInTheDocument();
    await user.type(screen.getByRole("combobox", { name: "Control to bind" }), "crossfader curve{Enter}");
    await user.click(screen.getByRole("button", { name: "Bind" }));
    expect(assign).toHaveBeenCalledWith(7, "org.mint.mapping.generic-2ch", "mixer.crossfader.curve", false);
    expect(await screen.findByText("Saved to mappings/generic-2ch-user.json.")).toBeInTheDocument();
  });

  it("lists installed models and runtimes, accelerators, and opens stem setup", async () => {
    const { user, services } = renderSettings();
    const run = vi.spyOn(services.commands, "run");
    await user.click(screen.getByRole("tab", { name: "Stems" }));
    const table = await screen.findByRole("table", { name: "Models and runtimes" });
    expect(within(table).getByText("HT-Demucs (4 stems)")).toBeInTheDocument();
    expect(await screen.findByRole("list", { name: "Accelerators" })).toHaveTextContent("CUDA");
    await user.click(screen.getByRole("button", { name: "Open stem setup…" }));
    expect(run).toHaveBeenCalledWith("view.panel.open", { panel: "setup" });
    expect(setupFlowFor(services).state.get().progress.current).toBe("stems");
  });

  it("chooses a theme, the Booth dimmer and motion", async () => {
    const { user, services, actions } = renderSettings();
    await user.click(screen.getByRole("tab", { name: "Appearance" }));
    const themes = screen.getByRole("radiogroup", { name: "Theme" });
    const other = within(themes).getAllByRole("radio").find((radio) => radio.getAttribute("aria-checked") === "false")!;
    await user.click(other);
    expect(other).toHaveAttribute("aria-checked", "true");
    expect(services.theme.state.get().active).toBe(other.querySelector(".settings-theme-name")!.textContent);
    await user.click(screen.getByRole("radio", { name: "45 %" }));
    expect(actions.setDim).toHaveBeenCalledWith(45);
    await user.click(within(screen.getByRole("radiogroup", { name: "Motion" })).getByRole("radio", { name: "Reduce" }));
    expect(services.theme.state.get().motion).toBe("reduce");
  });

  it("says versions come from the desktop app in a browser, and lists the connections", async () => {
    const { user } = renderSettings();
    await user.click(screen.getByRole("tab", { name: "About" }));
    expect(await screen.findByText("Versions come from the desktop app")).toBeInTheDocument();
    expect(screen.getByText("Plugin host")).toBeInTheDocument();
  });
});
