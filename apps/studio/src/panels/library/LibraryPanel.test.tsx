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
  services.commands.start();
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
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("grid", { name: "Tracks in All tracks" })).toBeInTheDocument();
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
    await user.click(await screen.findByRole("menuitem", { name: "Edit smart crate rules" }));
    const form = await screen.findByRole("form", { name: "Rules of Five stars" });
    expect(await within(form).findByText(/^\d[\d,]* tracks? match/)).toBeInTheDocument();
    await user.click(within(form).getByRole("button", { name: "Add rule" }));
    expect(within(form).getAllByRole("group", { name: /^Rule \d/ }).length).toBeGreaterThanOrEqual(2);
  });

  it("names tree rows once, and focuses a new smart crate's row to name it in place", async () => {
    const services = demoServices();
    await show(services);
    const tree = screen.getByRole("tree", { name: "Sources and crates" });
    // A folder counts its crates, not their overlapping tracks; every top row of the tree is level 1, with no unowned groups.
    expect(within(tree).getByRole("treeitem", { name: /^Gigs, folder, \d+ crates?$/ })).toHaveAttribute("aria-level", "1");
    expect(within(tree).getByRole("treeitem", { name: /^Mint, source, signed out$/ })).toHaveAttribute("aria-level", "1");
    expect(within(tree).getByRole("treeitem", { name: /^All tracks/ })).toHaveAttribute("aria-level", "1");
    expect(within(tree).getByRole("treeitem", { name: /^Favourites, crate/ })).toHaveAttribute("aria-level", "1");
    expect(within(tree).queryAllByRole("group")).toHaveLength(0);
    await userEvent.setup().click(screen.getByRole("button", { name: /Smart/ }));
    const name = await within(tree).findByRole("textbox", { name: "Rename New smart crate" });
    expect(name).toHaveFocus();
    expect(tree.getAttribute("aria-activedescendant")).toBe(name.closest("[role=treeitem]")!.id);
  });

  it("suggests what plays well next only once the master deck has an analysed track", async () => {
    const services = demoServices();
    const grid = await show(services);
    const rail = screen.getByRole("complementary", { name: "Plays well next" });
    expect(within(rail).getByText("Load a track to get suggestions")).toBeInTheDocument();
    await userEvent.setup().type(screen.getByRole("searchbox"), "has:analysis bpm:118-130");
    await waitFor(() => expect(dataRows(grid).every((row) => row.querySelector("[data-col=key] .lib-key"))).toBe(true));
    const analysed = dataRows(grid)[0]!;
    fireEvent.click(analysed);
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(await within(rail).findByRole("list", { name: `Plays well after ${titleOf(analysed)}` }, { timeout: 3000 })).toBeInTheDocument();
    expect(within(rail).getAllByRole("button", { name: /^Load .* to deck B$/ }).length).toBeGreaterThan(0);
    // With both decks playing the rail still loads, onto the deck that is not the outgoing one, as a hold.
    fireEvent.click(dataRows(grid)[1]!);
    fireEvent.keyDown(grid, { key: "ArrowRight", shiftKey: true });
    await playDeck(services, 1);
    await playDeck(services, 2);
    await waitFor(() => {
      const loads = within(rail).getAllByRole("button", { name: /^Load .* to deck B$/ });
      expect(loads[0]).toBeEnabled();
      expect(loads[0]).toHaveAttribute("aria-description", "Hold to confirm");
    });
  });
  it("filters by a key facet with its count and clears every filter with one press", async () => {
    const services = demoServices();
    await show(services);
    const user = userEvent.setup();
    const count = screen.getByText(/^[\d,]+ tracks$/);
    expect(count).toHaveTextContent("2,000 tracks");
    await user.click(screen.getByRole("button", { name: "Key filter: any" }));
    const keys = await screen.findByRole("listbox", { name: "Keys" });
    const first = within(keys).getAllByRole("option")[0]!;
    // Focus starts on the first key; the arrows move through the wheel and Space chooses.
    expect(first).toHaveFocus();
    const expected = first.getAttribute("aria-label")!.match(/, ([\d,]+) tracks$/)![1]!;
    await user.keyboard("{ArrowRight}{ArrowLeft} ");
    expect(first).toHaveAttribute("aria-selected", "true");
    await waitFor(() => expect(count).toHaveTextContent(`${expected} tracks`));
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Clear 1 filter" }));
    await waitFor(() => expect(count).toHaveTextContent("2,000 tracks"));
  });

  it("runs batch actions on a multi-selection from the footer", async () => {
    const services = demoServices();
    const grid = await show(services);
    const user = userEvent.setup();
    await user.type(screen.getByRole("searchbox"), "no:analysis");
    const count = screen.getByText(/^[\d,]+ tracks?$/);
    await waitFor(() => expect(count).not.toHaveTextContent("2,000 tracks"));
    const rows = dataRows(grid);
    expect(rows[0]!.querySelector("[data-col=status]")).toHaveTextContent("Not analysed");
    fireEvent.click(rows[0]!);
    fireEvent.click(rows[2]!, { shiftKey: true });
    const bar = await screen.findByRole("group", { name: "3 selected" });
    await user.click(within(bar).getByRole("button", { name: "Analyse" }));
    // The rows update in place (the list never jumps under the pointer): the three now read as analysed.
    const status = () => dataRows(grid).slice(0, 4).map((row) => row.querySelector("[data-col=status] .visually-hidden")!.textContent);
    await waitFor(() => expect(status()).toEqual(["Analysed, no stems", "Analysed, no stems", "Analysed, no stems", "Not analysed"]));
    fireEvent.keyDown(grid, { key: "Escape" });
    expect(screen.queryByRole("group", { name: /selected$/ })).not.toBeInTheDocument();
  });

  it("searches the clip store by name", async () => {
    const services = demoServices();
    await show(services);
    const user = userEvent.setup();
    await user.click(screen.getByRole("treeitem", { name: /^Clips/ }));
    const clips = await screen.findByRole("listbox", { name: "Clips" });
    const all = within(clips).getAllByRole("option").length;
    await user.type(screen.getByRole("searchbox"), "kick");
    await waitFor(() => expect(within(screen.getByRole("listbox", { name: "Clips" })).getAllByRole("option").length).toBeLessThan(all));
    for (const option of within(screen.getByRole("listbox", { name: "Clips" })).getAllByRole("option")) expect(option.textContent!.toLowerCase()).toContain("kick");
  });
  it("adds rows to a crate by dropping them on it, and by Send to… from the keyboard", async () => {
    const services = demoServices();
    const grid = await show(services);
    const ideas = () => screen.getByRole("treeitem", { name: /^Ideas/ });
    expect(ideas()).toHaveAccessibleName(/0 tracks/);
    const rows = dataRows(grid);
    fireEvent.click(rows[0]!);
    fireEvent.click(rows[1]!, { ctrlKey: true });
    const data: Record<string, string> = {};
    const transfer = { setData: (type: string, value: string) => { data[type] = value; }, getData: (type: string) => data[type] ?? "", get types() { return Object.keys(data); }, effectAllowed: "none", dropEffect: "none" };
    fireEvent.dragStart(rows[1]!, { dataTransfer: transfer });
    fireEvent.dragOver(ideas(), { dataTransfer: transfer });
    fireEvent.drop(ideas(), { dataTransfer: transfer });
    await waitFor(() => expect(ideas()).toHaveAccessibleName(/2 tracks/));
    fireEvent.click(rows[3]!);
    fireEvent.keyDown(grid, { key: "Enter", ctrlKey: true });
    const user = userEvent.setup();
    const send = await screen.findByRole("menu", { name: "Send to" });
    expect(within(send).getByRole("menuitem", { name: /Load track to deck A/ })).toBeInTheDocument();
    expect(within(send).getByRole("menuitem", { name: /Pad grid/ })).toBeInTheDocument();
    await user.click(within(send).getByRole("menuitem", { name: "Add to crate" }));
    await user.click(within(await screen.findByRole("menu", { name: "Add to crate" })).getByRole("menuitem", { name: /^Ideas/ }));
    await waitFor(() => expect(ideas()).toHaveAccessibleName(/3 tracks/));
  });
  it("is slim in Booth: fixed columns, a crate picker instead of the tree, large load buttons and no tree editing", async () => {
    const services = demoServices();
    await act(async () => { await services.profiles.update({ workspace: "booth" }); });
    const grid = await show(services);
    expect(screen.queryByRole("navigation", { name: "Library tree" })).not.toBeInTheDocument();
    const headers = within(grid).getAllByRole("columnheader").map((header) => header.textContent);
    expect(headers).toEqual(["Art, stems and analysis", "Title", "BPM", "Key", "Time", "Rating", "Load"]);
    expect(within(grid).queryByRole("button", { name: /^Tags of/ })).not.toBeInTheDocument();
    expect(within(grid).getAllByRole("button", { name: /^Rating of .*\. Change$/ }).length).toBeGreaterThan(0);
    expect(screen.getByRole("complementary", { name: "Plays well next" })).toBeInTheDocument();
    const user = userEvent.setup();
    // The filter line folds into the toolbar: the fit toggles stay, the facet and tag chips wait behind Filters.
    expect(screen.queryByRole("toolbar", { name: "Filters" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Key fits deck/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Filters" }));
    const filters = await screen.findByRole("group", { name: "Filters" });
    await user.click(within(filters).getAllByRole("button", { name: /^Genre: .*, off$/ })[0]!);
    expect(screen.getByRole("button", { name: "Filters, 1 on" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: /^Suggestion options/ }));
    expect(await screen.findByRole("group", { name: "Suggestion options" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: /^All tracks/ }));
    const picker = await screen.findByRole("group", { name: "Choose a source or crate" });
    fireEvent.contextMenu(within(picker).getByRole("treeitem", { name: /^Favourites/ }));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    await user.click(within(picker).getByRole("treeitem", { name: /^Favourites/ }));
    expect(await screen.findByRole("grid", { name: "Tracks in Favourites" })).toBeInTheDocument();
  });
});
