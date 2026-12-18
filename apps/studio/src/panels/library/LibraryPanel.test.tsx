import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { createMockBridges } from "../../bridge";
import type { DeckId } from "../../bridge/engine";
import { MockEngine } from "../../bridge/mockEngine";
import { LIBRARY_TRACKS_MIME } from "../../components/libraryDrag";
import { TRACK_MIME } from "../../components/trackDrag";
import { ServicesProvider, type Services } from "../../services";
import { createServices } from "../../services.factory";
import { HintProvider, ShellHints } from "../../shell/hints";
import { ThemeController } from "../../theme/themeController";
import { memoryDocuments } from "../../testServices";
import { ProfileController } from "../../workspace/profiles";
import { LibraryPanel } from "./LibraryPanel";
import { panel } from "./index";

const LOCAL = "org.mint.source.local-files";
let disposers: (() => void)[] = [];
afterEach(() => {
  disposers.forEach((dispose) => dispose());
  disposers = [];
});

/** Services over the demo collection (2,000 fictional tracks), answering at once. */
function demoServices(): Services & { hints: ShellHints } {
  const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
  const bridges = createMockBridges({ latencyMs: 0, demo: true, engine });
  const documents = memoryDocuments();
  const theme = new ThemeController(documents, document.documentElement, { matches: false, addEventListener: () => undefined, removeEventListener: () => undefined });
  const services = createServices({ bridges, documents, theme, profiles: new ProfileController(documents) });
  services.studio.start();
  disposers.push(() => { services.commands.stop(); services.studio.stop(); engine.dispose(); });
  return Object.assign(services, { hints: new ShellHints() });
}

async function show(services: Services & { hints: ShellHints }) {
  render(<ServicesProvider services={services}><HintProvider value={services.hints}><LibraryPanel /></HintProvider></ServicesProvider>);
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  const grid = await screen.findByRole("grid", { name: "Tracks in All tracks" });
  await waitFor(() => expect(dataRows(grid).length).toBeGreaterThan(3));
  return grid;
}

const dataRows = (grid: HTMLElement) => within(grid).queryAllByRole("row").filter((row) => row.getAttribute("aria-selected") !== null);
const titleOf = (row: HTMLElement) => row.querySelector("[data-col=title] .lib-title")!.textContent!;
const deckTitle = (services: Services, deck: DeckId) => services.studio.state.get().decks[deck].track?.title;

async function playDeck(services: Services, deck: DeckId) {
  await waitFor(() => expect(services.studio.state.get().decks[deck].stage).toBe("ready"));
  await act(async () => { await services.studio.command({ cmd: "deck.play", deck }); });
  await waitFor(() => expect(services.studio.state.get().decks[deck].transport.playing).toBe(true));
}

describe("library panel", () => {
  it("is discovered as the main panel of both workspaces", () => {
    expect(panel).toMatchObject({ id: "library", title: "Library", workspaces: ["studio", "booth"] });
    expect(panel.placement?.studio).toMatchObject({ region: "main", active: true });
  });

  it("loads with Enter onto the free deck and with Shift+arrows onto the left or right deck", async () => {
    const services = demoServices();
    const grid = await show(services);
    const rows = dataRows(grid);
    fireEvent.click(rows[1]!);
    fireEvent.keyDown(grid, { key: "Enter" });
    await waitFor(() => expect(deckTitle(services, 1)).toBe(titleOf(rows[1]!)));
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: "ArrowRight", shiftKey: true });
    await waitFor(() => expect(deckTitle(services, 2)).toBe(titleOf(rows[2]!)));
  });

  it("asks for a hold before loading over a playing deck; letting go early says so", async () => {
    const services = demoServices();
    const grid = await show(services);
    const rows = dataRows(grid);
    fireEvent.click(rows[1]!);
    fireEvent.keyDown(grid, { key: "ArrowLeft", shiftKey: true });
    await playDeck(services, 1);
    fireEvent.click(rows[3]!);
    fireEvent.keyDown(grid, { key: "ArrowLeft", shiftKey: true });
    fireEvent.keyUp(grid, { key: "ArrowLeft", shiftKey: true });
    expect(services.hints.spoken.get()?.text).toBe("Hold to load onto deck A");
    expect(deckTitle(services, 1)).toBe(titleOf(rows[1]!));
    fireEvent.keyDown(grid, { key: "ArrowLeft", shiftKey: true });
    await waitFor(() => expect(deckTitle(services, 1)).toBe(titleOf(rows[3]!)), { timeout: 2000 });
  });

  it("drags the selection as library tracks and the row as a track a deck can load", async () => {
    const services = demoServices();
    const grid = await show(services);
    const rows = dataRows(grid);
    fireEvent.click(rows[0]!);
    fireEvent.click(rows[2]!, { ctrlKey: true });
    const data: Record<string, string> = {};
    fireEvent.dragStart(rows[2]!, { dataTransfer: { setData: (type: string, value: string) => { data[type] = value; }, effectAllowed: "none" } });
    expect(JSON.parse(data[LIBRARY_TRACKS_MIME]!).tracks).toHaveLength(2);
    expect(JSON.parse(data[TRACK_MIME]!)).toMatchObject({ pluginId: LOCAL, track: { title: titleOf(rows[2]!) } });
  });

  it("rates inline and cycles a tag filter through any, all, none and off", async () => {
    const services = demoServices();
    const grid = await show(services);
    const title = titleOf(dataRows(grid)[0]!);
    const user = userEvent.setup();
    await user.click(within(grid).getAllByRole("button", { name: `Rate ${title} 3 stars` })[0]!);
    await waitFor(() => expect(within(grid).getAllByRole("group", { name: `Rating of ${title}: 3 of 5` }).length).toBeGreaterThan(0));
    const filters = screen.getByRole("toolbar", { name: "Filters" });
    const chip = within(filters).getAllByRole("button", { name: /^Genre: .*, off$/ })[0]!;
    const name = chip.getAttribute("aria-label")!.replace(/, off$/, "");
    await user.click(chip);
    expect(chip).toHaveAccessibleName(new RegExp(`^${name}, filter `));
    await user.click(chip);
    await user.click(chip);
    await user.click(chip);
    expect(chip).toHaveAccessibleName(`${name}, off`);
  });

  it("tells an empty crate, an unmatched search, a source that is off and one that needs a sign-in apart", async () => {
    const services = demoServices();
    await show(services);
    const user = userEvent.setup();
    await user.click(screen.getByRole("treeitem", { name: /^Ideas/ }));
    expect(await screen.findByText("This crate is empty")).toBeInTheDocument();
    await user.click(screen.getByRole("treeitem", { name: /^All tracks/ }));
    await user.type(screen.getByRole("searchbox"), "zzqqxx-nothing");
    expect(await screen.findByText("No results")).toBeInTheDocument();
    await user.click(screen.getByRole("treeitem", { name: /^Mint/ }));
    expect(await screen.findByText("Sign in to Mint")).toBeInTheDocument();
    await act(async () => { await services.host.setPluginEnabled(LOCAL, false); });
    await user.click(screen.getByRole("treeitem", { name: /^Local files/ }));
    expect(await screen.findByText("Local files is off")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Turn on Local files" }));
    expect(await screen.findByRole("grid", { name: "Tracks in Local files" })).toBeInTheDocument();
  });

  it("edits a smart crate's rules with a live count", async () => {
    const services = demoServices();
    await show(services);
    const user = userEvent.setup();
    await user.click(screen.getByRole("treeitem", { name: /^Smart crates/ }));
    const smart = await screen.findByRole("treeitem", { name: /^Five stars/ });
    fireEvent.contextMenu(smart);
    await user.click(await screen.findByRole("menuitem", { name: "Edit rules" }));
    const form = await screen.findByRole("form", { name: "Rules of Five stars" });
    expect(await within(form).findByText(/^\d[\d,]* tracks? match/)).toBeInTheDocument();
    await user.click(within(form).getByRole("button", { name: "Add rule" }));
    expect(within(form).getAllByRole("group", { name: /^Rule \d/ }).length).toBeGreaterThanOrEqual(2);
  });

  it("suggests what plays well next only once the master deck has an analysed track", async () => {
    const services = demoServices();
    const grid = await show(services);
    const rail = screen.getByRole("complementary", { name: "Plays well next" });
    expect(within(rail).getByText("Load a track to get suggestions")).toBeInTheDocument();
    const rows = dataRows(grid);
    const analysed = rows.find((row) => row.querySelector("[data-col=key] .lib-key")?.textContent && !row.querySelector("[data-col=bpm]")!.textContent!.includes("?"));
    fireEvent.click(analysed!);
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(await within(rail).findByRole("list", { name: `Plays well after ${titleOf(analysed!)}` }, { timeout: 3000 })).toBeInTheDocument();
    expect(within(rail).getAllByRole("button", { name: /^Load .* to deck B$/ }).length).toBeGreaterThan(0);
  });
});
