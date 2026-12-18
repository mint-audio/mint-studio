import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import type { StudioState } from "../../state/studio";
import { testServices } from "../../testServices";
import { EditorPanel } from "./EditorPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function setup() {
  const services = testServices({ splitMs: 0 });
  disposers.push(services.dispose);
  services.studio.start();
  services.commands.start();
  render(<ServicesProvider services={services}><EditorPanel /></ServicesProvider>);
  return services;
}

const until = (services: ReturnType<typeof setup>, done: (state: StudioState) => boolean) =>
  waitFor(() => expect(done(services.studio.state.get())).toBe(true));

async function loadDeckA(services: ReturnType<typeof setup>) {
  await until(services, (state) => state.connection === "connected");
  const [track] = (await services.host.search("org.mint.source.local-files", "")).tracks;
  await act(() => services.studio.loadTrack(1, "org.mint.source.local-files", track!));
  await until(services, (state) => state.decks[1].stage === "ready" && state.decks[1].trackUid !== null);
  return screen.findByRole("listbox", { name: /Edit regions/ });
}

describe("track editor", () => {
  it("is empty until a deck has a song, then shows the track as one region", async () => {
    const services = setup();
    expect(await screen.findByText("Load a track on a deck to edit it")).toBeInTheDocument();
    const strip = await loadDeckA(services);
    const regions = within(strip).getAllByRole("option");
    expect(regions).toHaveLength(1);
    expect(regions[0]).toHaveAccessibleName(/^Region 1 of 1, bars 1 to \d+/);
    expect(screen.getByRole("slider", { name: "Source bars" })).toHaveAttribute("aria-valuetext", expect.stringMatching(/^Bar 1 of \d+$/));
    expect(screen.getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
  });

  it("splits and duplicates from the keyboard, applies to the silent deck, and undoes", async () => {
    const services = setup();
    const strip = await loadDeckA(services);
    const user = userEvent.setup();
    strip.focus();
    for (let at = 0; at < 4; at += 1) await user.keyboard("{ArrowRight}");
    await user.keyboard("{Control>}x{/Control}");
    expect(within(strip).getAllByRole("option")).toHaveLength(2);
    expect(screen.getByText(/^Split at timeline bar 5; 2 regions/)).toHaveAttribute("role", "status");
    await until(services, (state) => state.decks[1].transport.edit !== null);
    const before = services.studio.state.get().decks[1].transport.edit!.timelineBeats;

    await user.keyboard("{Shift>}{ArrowRight}{ArrowRight}{/Shift}{Control>}d{/Control}");
    const regions = within(strip).getAllByRole("option");
    expect(regions).toHaveLength(4);
    expect(regions[2]).toHaveAccessibleName(/^Region 3 of 4, bars 5 to 6, 2 bars/);
    expect(regions[2]).toHaveAttribute("aria-selected", "true");
    await until(services, (state) => state.decks[1].transport.edit?.timelineBeats === before + 8);

    await user.keyboard("{Control>}z{/Control}");
    expect(within(strip).getAllByRole("option")).toHaveLength(2);
    await user.click(screen.getByRole("button", { name: "Redo" }));
    expect(within(strip).getAllByRole("option")).toHaveLength(4);
  });

  it("refuses an operation that would break the edit and says why", async () => {
    const services = setup();
    const strip = await loadDeckA(services);
    const user = userEvent.setup();
    strip.focus();
    await user.keyboard("{Alt>}{ArrowLeft}{/Alt}");
    expect(screen.getByText("This region is already first.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Split" }));
    expect(screen.getByText(/region boundary/)).toBeInTheDocument();
  });

  it("saves a named version, switches back to Original and reopens it", async () => {
    const services = setup();
    const strip = await loadDeckA(services);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Extend intro by 8 bars" }));
    expect(within(strip).getAllByRole("option").length).toBeGreaterThan(1);
    await user.click(screen.getByRole("button", { name: "Save as…" }));
    const name = screen.getByRole("textbox", { name: "Save as" });
    await user.clear(name);
    await user.type(name, "Long intro{Enter}");
    const version = await screen.findByRole("combobox", { name: "Version" });
    await waitFor(() => expect(version).toHaveDisplayValue("Long intro"));
    const uid = services.studio.state.get().decks[1].trackUid!;
    expect((await services.library.editsList(uid)).edit_lists.map((one) => one.name)).toEqual(["Long intro"]);
    expect(screen.getByRole("button", { name: "Render to file…" })).toBeEnabled();

    await user.selectOptions(version, "Original (no edits)");
    expect(within(strip).getAllByRole("option")).toHaveLength(1);
    await user.selectOptions(version, "Long intro");
    expect(within(strip).getAllByRole("option").length).toBeGreaterThan(1);
  });

  it("cuts the bars selected on the source ruler, not the region still selected on the strip", async () => {
    const services = setup();
    const strip = await loadDeckA(services);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Extend intro by 8 bars" }));
    const count = within(strip).getAllByRole("option").length;
    expect(within(strip).getAllByRole("option")[1]).toHaveAttribute("aria-selected", "true");
    const ruler = screen.getByRole("slider", { name: "Source bars" });
    ruler.focus();
    await user.keyboard("{Control>}{ArrowRight}{ArrowRight}{Shift>}{ArrowRight}{/Shift}{/Control}");
    expect(ruler).toHaveAttribute("aria-valuetext", expect.stringMatching(/bars 9 to 12 selected$/));
    expect(within(strip).getAllByRole("option")[1]).toHaveAttribute("aria-selected", "false");
    const cut = screen.getByRole("button", { name: "Cut" });
    expect(cut).toHaveAccessibleDescription("Source bars 9–12 (timeline bars 17–20)");
    expect(cut).toHaveAttribute("title", "Cut source bars 9–12 (timeline bars 17–20) (Ctrl+X)");
    await user.keyboard("{Control>}x{/Control}");
    expect(screen.getByText(/^Removed source bars 9 to 12 \(timeline bars 17 to 20\);/)).toHaveAttribute("role", "status");
    const regions = within(strip).getAllByRole("option");
    expect(regions).toHaveLength(count);
    expect(regions[0]).toHaveAccessibleName(/^Region 1 of 3, bars 1 to 8, 8 bars/);
    expect(regions[1]).toHaveAccessibleName(/^Region 2 of 3, bars 1 to 8, 8 bars/);
    expect(regions[2]).toHaveAccessibleName(/^Region 3 of 3, bars 13 to /);
  });

  it("selects the suggested name, warns when the version changes nothing, and names the edit on the deck", async () => {
    const services = setup();
    const strip = await loadDeckA(services);
    const user = userEvent.setup();
    strip.focus();
    for (let at = 0; at < 4; at += 1) await user.keyboard("{ArrowRight}");
    await user.click(screen.getByRole("button", { name: "Split" }));
    await user.click(screen.getByRole("button", { name: "Save as…" }));
    const name = screen.getByRole("textbox", { name: "Save as" });
    expect(name).toHaveValue("Edit");
    expect(name).toHaveFocus();
    expect([name as HTMLInputElement].map((field) => [field.selectionStart, field.selectionEnd])).toEqual([[0, 4]]);
    expect(name).toHaveAccessibleDescription("This version has no changes");
    await user.keyboard("Split only{Enter}");
    expect(await screen.findByText(/^Saved as Split only\. It has no changes/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Extend outro by 8 bars" }));
    await user.click(screen.getByRole("button", { name: "Save as…" }));
    expect(screen.getByRole("textbox", { name: "Save as" })).not.toHaveAccessibleDescription();
    await user.keyboard("Long outro{Enter}");
    await until(services, (state) => state.decks[1].edit?.name === "Long outro");
    expect(services.studio.state.get().decks[1].transport.edit).not.toBeNull();
  });

  it("stages edits while the deck is audible instead of changing what plays", async () => {
    const services = setup();
    const strip = await loadDeckA(services);
    const user = userEvent.setup();
    await act(async () => { await services.commands.run("deck.play", { deck: 1 }); });
    await until(services, (state) => state.decks[1].transport.playing);
    strip.focus();
    await user.keyboard("{ArrowRight}{ArrowRight}{Control>}x{/Control}");
    expect(await screen.findByText("Staged, not playing")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Apply to deck A" })).toHaveAccessibleDescription("Hold to confirm");
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(services.studio.state.get().decks[1].transport.edit).toBeNull();
  });

  it("renders the saved version through the registry's export command", async () => {
    const services = setup();
    await loadDeckA(services);
    const user = userEvent.setup();
    const run = vi.spyOn(services.control, "run");
    await user.click(screen.getByRole("button", { name: "Extend outro by 8 bars" }));
    expect(screen.getByRole("button", { name: "Render to file…" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Save as…" }));
    await user.clear(screen.getByRole("textbox", { name: "Save as" }));
    await user.type(screen.getByRole("textbox", { name: "Save as" }), "Outro x2{Enter}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Render to file…" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "Render to file…" }));
    const uid = services.studio.state.get().decks[1].trackUid!;
    const [version] = (await services.library.editsList(uid)).edit_lists;
    await waitFor(() => expect(run).toHaveBeenCalledWith({
      command: "export.track", params: { track: uid, edit: version!.uid, path: expect.stringMatching(/\(Outro x2\)\.wav$/) },
    }));
    expect(await screen.findByText(/^Render failed/)).toBeInTheDocument();
  });

  it("opens a library track from view.editor and says it cannot be edited without a grid", async () => {
    const services = setup();
    const entry = await services.library.tracksEnsure({ plugin_id: "org.mint.source.local-files", track: { id: "no-grid", title: "Fictional Gridless", artist: "Nobody" } });
    await screen.findByText("Load a track on a deck to edit it");
    await act(async () => { await services.commands.run("view.editor", { track: entry.uid }); });
    expect(await screen.findByText("Set a grid first")).toBeInTheDocument();
  });

  it("names the failing library when a track cannot be opened, with Retry", async () => {
    const services = setup();
    await screen.findByText("Load a track on a deck to edit it");
    await act(async () => { await services.commands.run("view.editor", { track: "01J0000000000000000000ZZZZ" }); });
    expect(await screen.findByRole("alert")).toHaveTextContent(/Library could not open the track/);
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
  });
});
