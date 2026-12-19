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
import type { PluginInfo } from "../../bridge/host";
import { LibraryPanel } from "./LibraryPanel";
import { lifecycleWords } from "./SourceTree";
import { hasAccount } from "./useLibraryData";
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
    // The live region ends on what happened, not on the "Loading…" said when the load started.
    await waitFor(() => expect(services.studio.state.get().announcement).toMatch(/^Deck A loaded /));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(services.studio.state.get().announcement).not.toMatch(/^Loading /);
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
    // While the key is held the target deck shows the hold too (view.loadHold); letting go clears it.
    expect(services.view.get().loadHold).toBe(1);
    fireEvent.keyUp(grid, { key: "ArrowLeft", shiftKey: true });
    expect(services.view.get().loadHold).toBeNull();
    expect(services.hints.spoken.get()?.text).toBe("Hold to load onto deck A");
    expect(deckTitle(services, 1)).toBe(titleOf(rows[1]!));
    fireEvent.keyDown(grid, { key: "ArrowLeft", shiftKey: true });
    await waitFor(() => expect(deckTitle(services, 1)).toBe(titleOf(rows[3]!)), { timeout: 2000 });
    expect(services.view.get().loadHold).toBeNull();
  });

  it("publishes the cursor row as the selection while nothing is selected, so the palette's track commands act on it", async () => {
    const services = demoServices();
    await show(services);
    await waitFor(() => expect(services.view.get().selection.tracks).toHaveLength(1));
    const first = services.view.get().selection.tracks[0]!;
    const { tracks: [track] } = await services.library.tracksGet([first]);
    expect(track!.meta.title).toBe(titleOf(dataRows(screen.getByRole("grid", { name: "Tracks in All tracks" }))[0]!));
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
    expect(within(form).queryByText(/keeps the saved rules until you save/)).not.toBeInTheDocument();
    await user.click(within(form).getByRole("button", { name: "Add rule" }));
    expect(within(form).getAllByRole("group", { name: /^Rule \d/ }).length).toBeGreaterThanOrEqual(2);
    // The draft is counted; the list under it still shows the saved rules, and says so.
    expect(within(form).getByRole("status")).toHaveTextContent(/the list below keeps the saved rules until you save/);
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
  it("never offers a track on a deck or played this session, and with both decks paused loads onto the deck that is not the outgoing one", async () => {
    const services = demoServices();
    const grid = await show(services);
    const rail = screen.getByRole("complementary", { name: "Plays well next" });
    await userEvent.setup().type(screen.getByRole("searchbox"), "has:analysis bpm:118-130");
    await waitFor(() => expect(dataRows(grid).every((row) => row.querySelector("[data-col=key] .lib-key"))).toBe(true));
    fireEvent.click(dataRows(grid)[0]!);
    fireEvent.keyDown(grid, { key: "Enter" });
    await within(rail).findByRole("list", { name: /^Plays well after / }, { timeout: 3000 });
    // The first suggestion goes on deck B, paused: deck A is the outgoing one and must not be offered as the target.
    const first = (await within(rail).findAllByRole("button", { name: /^Load .* to deck B$/ }))[0]!;
    const firstTitle = /^Load (.*) to deck B$/.exec(first.getAttribute("aria-label")!)![1]!;
    fireEvent.click(first);
    await waitFor(() => expect(deckTitle(services, 2)).toBe(firstTitle));
    await waitFor(() => {
      const loads = within(rail).getAllByRole("button", { name: /^Load .* to deck [A-D]$/ });
      expect(loads.length).toBeGreaterThan(0);
      expect(loads.every((button) => / to deck B$/.test(button.getAttribute("aria-label")!))).toBe(true);
      expect(loads.map((button) => button.getAttribute("aria-label"))).not.toContain(`Load ${firstTitle} to deck B`);
      expect(loads.map((button) => button.getAttribute("aria-label"))).not.toContain(`Load ${deckTitle(services, 1)} to deck B`);
    });
    // A play this session, counted or not, leaves the track out too.
    const second = /^Load (.*) to deck B$/.exec(within(rail).getAllByRole("button", { name: /^Load .* to deck B$/ })[0]!.getAttribute("aria-label")!)![1]!;
    const page = await services.library.tracksQuery({ text: second, limit: 5 });
    const uid = page.tracks.find((track) => track.meta.title === second)!.uid;
    await act(async () => { await services.library.historyRecordPlay({ track: uid, deck: 2, started_at: new Date().toISOString(), played_ms: 4000, ended: false }); });
    await waitFor(() => expect(within(rail).queryByRole("button", { name: `Load ${second} to deck B` })).toBeNull());
    expect(within(rail).getAllByRole("listitem").length).toBe(10);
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

  it("uses the kit's menu and popover: submenus by keyboard, hold to remove, focus back on Escape and Tab out of a filter", async () => {
    const services = demoServices();
    const grid = await show(services);
    const user = userEvent.setup();
    grid.focus();
    fireEvent.keyDown(grid, { key: "F10", shiftKey: true });
    const menu = await screen.findByRole("menu");
    const rate = within(menu).getByRole("menuitem", { name: "Rate" });
    expect(rate).toHaveAttribute("aria-haspopup", "menu");
    expect(within(menu).getByRole("menuitem", { name: /^Remove from library/ })).toHaveAccessibleName(/Hold/);
    await waitFor(() => expect(menu.querySelector("[role=menuitem]")).toHaveFocus());
    rate.focus();
    await user.keyboard("{ArrowRight}");
    const ratings = await screen.findByRole("menu", { name: "Rate" });
    await waitFor(() => expect(within(ratings).getByRole("menuitem", { name: /^No rating/ })).toHaveFocus());
    expect(within(ratings).getByRole("menuitem", { name: /^4 stars/ })).toHaveAccessibleName(/Ctrl\+4/);
    await user.keyboard("{ArrowLeft}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Rate" })).not.toBeInTheDocument());
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
    expect(grid).toHaveFocus();
    // Tab past the last key of a facet popover closes it and moves on, never leaving focus on the page body.
    const trigger = screen.getByRole("button", { name: "Key filter: any" });
    await user.click(trigger);
    await screen.findByRole("listbox", { name: "Keys" });
    await user.tab();
    await waitFor(() => expect(screen.queryByRole("listbox", { name: "Keys" })).not.toBeInTheDocument());
    expect(document.activeElement).not.toBe(document.body);
    expect(document.activeElement).not.toBe(trigger);
  });
  it("gives the keys back to the grid from the search: Esc on an empty search, and Enter on the first result, which a second Enter loads", async () => {
    const services = demoServices();
    const grid = await show(services);
    const user = userEvent.setup();
    const box = screen.getByRole("searchbox");
    await user.click(box);
    await user.type(box, "hidden");
    await user.keyboard("{Escape}");
    expect(box).toHaveValue("");
    expect(box).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(grid).toHaveFocus();
    // A deck key pressed now is not typed into the search.
    await user.keyboard("x");
    expect(box).toHaveValue("");
    await user.click(box);
    await user.type(box, "no:analysis{Enter}");
    await waitFor(() => expect(screen.getByText(/^[\d,]+ tracks?$/)).not.toHaveTextContent("2,000 tracks"));
    const results = await screen.findByRole("grid", { name: "Tracks in All tracks" });
    await waitFor(() => expect(results).toHaveFocus());
    const first = dataRows(results)[0]!;
    expect(first).toHaveAttribute("data-active");
    fireEvent.keyDown(results, { key: "Enter" });
    await waitFor(() => expect(deckTitle(services, 1)).toBe(titleOf(first)));
  });
  it("keeps the tag picker open while tags are added, a new one included", async () => {
    const services = demoServices();
    const grid = await show(services);
    const user = userEvent.setup();
    const row = dataRows(grid)[0]!;
    await user.click(within(row).getByRole("button", { name: /^Tags of / }));
    const picker = await screen.findByRole("group", { name: "Tags" });
    // Categories read as the DJ's tags, never as the file's Genre column.
    for (const option of within(within(picker).getByRole("combobox", { name: "Category of the new tag" })).getAllByRole("option")) expect(option).toHaveTextContent(/tags$/i);
    await user.type(within(picker).getByRole("textbox", { name: "New tag name" }), "Warm-up pick{Enter}");
    await waitFor(() => expect(within(screen.getByRole("group", { name: "Tags" })).getByRole("checkbox", { name: "Warm-up pick" })).toBeChecked());
    const other = within(screen.getByRole("group", { name: "Tags" })).getAllByRole("checkbox").find((box) => !(box as HTMLInputElement).checked)!;
    await user.click(other);
    await waitFor(() => expect(other).toBeChecked());
    expect(screen.getByRole("group", { name: "Tags" })).toBeInTheDocument();
  });
  it("picks a track colour as one of a set of radios, No colour included, like the cue colour", async () => {
    const services = demoServices();
    const grid = await show(services);
    const user = userEvent.setup();
    const cell = dataRows(grid)[0]!.querySelector<HTMLElement>("[data-col=colour] button")!;
    await user.click(cell);
    const colours = await screen.findByRole("radiogroup", { name: "Colours" });
    expect(within(colours).getByRole("radio", { name: "No colour" })).toBeInTheDocument();
    expect(within(colours).getAllByRole("radio").filter((one) => one.getAttribute("aria-checked") === "true")).toHaveLength(1);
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
    // Add to the set queues the song for the set's lineup, so the Set tab need not be open beside the library.
    await user.click(within(send).getByRole("menuitem", { name: "Add to the set" }));
    await waitFor(() => expect(services.studio.state.get().queue.map((item) => item.track.title)).toEqual([titleOf(rows[3]!)]));
    fireEvent.keyDown(grid, { key: "Enter", ctrlKey: true });
    await user.click(within(await screen.findByRole("menu", { name: "Send to" })).getByRole("menuitem", { name: "Add to crate" }));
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
    // The rail's scrolling list is a named group, so the stop a browser gives a scroller is announced.
    expect(within(screen.getByRole("complementary", { name: "Plays well next" })).getByRole("group", { name: "Suggestions" })).toBeInTheDocument();
    const user = userEvent.setup();
    // The filter line folds into the toolbar: the fit toggles stay, the facet and tag chips wait behind Filters.
    expect(screen.queryByRole("toolbar", { name: "Filters" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Key fits deck/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Filters" }));
    const filters = await screen.findByRole("group", { name: "Filters" });
    // The popover is portalled out of the Booth root, so its chips carry the large (44 px) variant themselves.
    expect(filters.querySelector(".lib-tagbar-wrap")).toHaveAttribute("data-large");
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

describe("source tree words", () => {
  const plugin = (auth: PluginInfo["auth"]): PluginInfo => ({
    id: "p", version: "1", name: "P", description: "", extensionPoints: ["source"], permissions: { network: [], folders: [], keychain: [] }, lifecycle: "ready", ...(auth ? { auth } : {}),
  });
  it("says ready for a folder or no-auth source that the host calls signed out, and signed out only for a source with an account", () => {
    const out = { state: "signed-out" } as const;
    expect(lifecycleWords(plugin({ kind: "folder", multiple: true }), out)).toBe("ready");
    expect(lifecycleWords(plugin({ kind: "none" }), out)).toBe("ready");
    expect(lifecycleWords(plugin({ kind: "oidc-pkce" }), out)).toBe("signed out");
    expect(lifecycleWords(plugin({ kind: "token" }), { state: "expired" })).toBe("sign-in expired");
    expect(hasAccount(plugin({ kind: "folder" }))).toBe(false);
  });
});
