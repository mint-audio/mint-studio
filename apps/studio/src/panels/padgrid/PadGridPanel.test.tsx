import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../../services";
import { HintProvider, ShellHints } from "../../shell/hints";
import { testServices } from "../../testServices";
import { CLIP_MIME } from "./clipDrag";
import { PadGridPanel } from "./PadGridPanel";
import { setupFlowFor } from "../setup/flow";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

const SOURCE = "org.mint.source.local-files";

async function setup(workspace: "studio" | "booth" = "studio", options: { readonly start?: boolean } = {}) {
  const services = testServices();
  disposers.push(services.dispose);
  await services.profiles.update({ workspace });
  const hints = new ShellHints();
  if (options.start !== false) {
    services.studio.start();
    services.commands.start();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    await waitFor(() => expect(services.studio.state.get().features).toContain("pad_grid"));
  }
  render(<ServicesProvider services={services}><HintProvider value={hints}><PadGridPanel /></HintProvider></ServicesProvider>);
  return { services, hints, user: userEvent.setup() };
}

const pad = (row: number, column: number) => screen.getByRole("gridcell", { name: new RegExp(`^Row ${row}, column ${column},`) });

async function importClip(services: Awaited<ReturnType<typeof setup>>["services"], name: string, beats = 4) {
  return services.library.clipsImport({ path: `/clips/${name}.wav`, name, bpm: 120, beats });
}

describe("pad grid panel", () => {
  it("waits for the engine, then shows 64 empty pads and says what to do", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    render(<ServicesProvider services={services}><PadGridPanel /></ServicesProvider>);
    expect(screen.getByText("Connecting to the engine")).toBeInTheDocument();
    services.studio.start();
    expect(await screen.findByText(/All 64 pads are empty/)).toBeInTheDocument();
    const grid = screen.getByRole("grid", { name: "Pad grid" });
    expect(within(grid).getAllByRole("gridcell", { name: /, empty$/ })).toHaveLength(64);
    expect(within(grid).getAllByRole("button", { name: /^Launch column \d$/ })).toHaveLength(8);
    expect(within(grid).getAllByRole("rowheader")).toHaveLength(8);
  });

  it("loads a clip from the drawer with the keyboard and launches it with Space: queued, then playing", async () => {
    const { services, user } = await setup();
    await importClip(services, "Kick loop");
    await user.click(screen.getByRole("radio", { name: "Off" }));
    await user.click(screen.getByRole("button", { name: "Clip browser" }));
    const list = await screen.findByRole("listbox", { name: "Clips" });
    list.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(pad(1, 1)).toHaveAccessibleName("Row 1, column 1, Kick loop, loop, loaded"));
    pad(1, 1).focus();
    fireEvent.keyDown(pad(1, 1), { key: " ", code: "Space" });
    fireEvent.keyUp(pad(1, 1), { key: " ", code: "Space" });
    await waitFor(() => expect(pad(1, 1).getAttribute("data-look")).toMatch(/queued|playing/));
    await waitFor(() => expect(pad(1, 1)).toHaveAttribute("data-look", "playing"));
    expect(pad(1, 1).getAttribute("aria-label")).toMatch(/^Row 1, column 1, Kick loop, loop, playing/);
    await user.click(screen.getByRole("button", { name: "Stop row 1" }));
    await waitFor(() => expect(pad(1, 1)).toHaveAttribute("data-look", "loaded"));
  });

  it("moves with arrows, Home/End and Ctrl+Home/End, keeping one tab stop", async () => {
    await setup();
    const first = pad(1, 1);
    expect(first).toHaveAttribute("tabindex", "0");
    first.focus();
    fireEvent.keyDown(first, { key: "ArrowRight" });
    expect(pad(1, 2)).toHaveFocus();
    expect(pad(1, 2)).toHaveAttribute("tabindex", "0");
    expect(first).toHaveAttribute("tabindex", "-1");
    fireEvent.keyDown(pad(1, 2), { key: "End", ctrlKey: true });
    expect(pad(8, 8)).toHaveFocus();
    fireEvent.keyDown(pad(8, 8), { key: "Home" });
    expect(pad(8, 1)).toHaveFocus();
    fireEvent.keyDown(pad(8, 1), { key: "ArrowLeft" });
    expect(screen.getByRole("slider", { name: "Row 8 level" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "Home", ctrlKey: true });
    expect(pad(1, 1)).toHaveFocus();
    fireEvent.keyDown(pad(1, 1), { key: "ArrowUp" });
    expect(screen.getByRole("button", { name: "Launch column 1" })).toHaveFocus();
    expect(screen.getAllByRole("gridcell").filter((cell) => cell.getAttribute("tabindex") === "0")).toHaveLength(0);
  });

  it("keeps arrows on the grid at the row level until Enter hands them to it; Enter or Esc gives them back", async () => {
    const { services } = await setup();
    pad(2, 1).focus();
    fireEvent.keyDown(pad(2, 1), { key: "ArrowLeft" });
    const level = screen.getByRole("slider", { name: "Row 2 level" });
    expect(level).toHaveFocus();
    fireEvent.keyDown(level, { key: "ArrowLeft" });
    expect(screen.getByRole("button", { name: "Cue row 2" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
    expect(level).toHaveFocus();
    fireEvent.keyDown(level, { key: "Enter" });
    fireEvent.keyDown(level, { key: "ArrowUp" });
    await waitFor(() => expect(Number(services.studio.state.get().controls["row.2.gain"])).toBeCloseTo(1.05));
    fireEvent.keyDown(level, { key: "ArrowLeft" });
    expect(level).toHaveFocus();
    fireEvent.keyDown(level, { key: "Escape" });
    fireEvent.keyDown(level, { key: "ArrowRight" });
    expect(pad(2, 1)).toHaveFocus();
  });

  it("says the grid is empty once, in the middle of its quiet pads, and lets presses through", async () => {
    await setup("booth");
    const note = screen.getByRole("status");
    expect(note).toHaveTextContent("All 64 pads are empty. Drop a clip or capture from a deck.");
    expect(screen.getByRole("grid", { name: "Pad grid" })).not.toContainElement(note);
    expect(within(screen.getByRole("grid", { name: "Pad grid" })).getAllByRole("columnheader").slice(0, 3).map((head) => head.textContent)).toEqual(["Row controls: stop", "Mute", "Headphone cue"]);
    await userEvent.setup().click(screen.getByRole("button", { name: "Capture from a deck" }));
    expect(screen.queryByText(/All 64 pads are empty/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop all pads" })).toBeVisible();
  });

  it("drops a library clip on a pad, refuses a track with a hint, and waits for a hold before replacing a loaded pad", async () => {
    const { services, hints } = await setup();
    const kick = await importClip(services, "Kick loop");
    const snare = await importClip(services, "Snare roll");
    const drop = (row: number, column: number, data: Record<string, string>) =>
      fireEvent.drop(pad(row, column), { dataTransfer: { getData: (type: string) => data[type] ?? "", types: Object.keys(data) } });
    drop(2, 3, { [CLIP_MIME]: kick.uid });
    await waitFor(() => expect(pad(2, 3)).toHaveAccessibleName(/Kick loop, loop, loaded$/));
    drop(2, 4, { "application/x-mint-studio-track": "{}" });
    expect(hints.spoken.get()?.text).toBe("Load it on a deck and capture, or drop a clip");
    drop(2, 3, { [CLIP_MIME]: snare.uid });
    expect(pad(2, 3)).toHaveAttribute("data-staged", "true");
    expect(pad(2, 3)).toHaveAccessibleDescription("Hold to replace");
    expect(hints.spoken.get()?.text).toMatch(/^Hold row 2, column 3 to replace/);
    fireEvent.keyDown(pad(2, 3), { key: "Escape" });
    expect(pad(2, 3)).not.toHaveAttribute("data-staged");
    expect(pad(2, 3)).toHaveAccessibleName(/Kick loop/);
  });

  it("shows a refusal on the pad as failed, with the cause, until the next change", async () => {
    const { services } = await setup();
    const kick = await importClip(services, "Kick loop");
    await act(async () => { await services.commands.run("clip.launch", { row: 4, column: 4, action: "press" }); });
    expect(pad(4, 4)).toHaveAttribute("data-look", "failed");
    expect(pad(4, 4).getAttribute("aria-label")).toMatch(/^Row 4, column 4, empty, failed: /);
    expect(services.studio.state.get().notice?.component).toBe("Engine");
    await act(async () => { await services.commands.run("clip.load", { row: 4, column: 4, clip: kick.uid }); });
    await waitFor(() => expect(pad(4, 4)).toHaveAttribute("data-look", "loaded"));
  });

  it("captures from a deck: pick bars, press a pad, the pad is pending, then holds the library's new clip", async () => {
    const { services, user } = await setup();
    const { tracks } = await services.host.search(SOURCE, "");
    await services.studio.loadTrack(1, SOURCE, tracks[0]!);
    await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
    await services.studio.command({ cmd: "deck.seek", deck: 1, to: { beat: 64 } });
    await user.click(screen.getByRole("button", { name: "Capture from a deck" }));
    const strip = screen.getByRole("group", { name: "Capture from a deck" });
    expect(within(strip).getByRole("radio", { name: "Deck A" })).toHaveAttribute("aria-checked", "true");
    await user.click(within(strip).getByRole("radio", { name: "2 bars" }));
    await user.click(within(strip).getByRole("button", { name: "Launch after" }));
    expect(pad(3, 2)).toHaveAttribute("data-armed", "empty");
    fireEvent.pointerDown(pad(3, 2), { button: 0, pointerId: 1 });
    await waitFor(() => expect(services.studio.state.get().pads["3.2"].clip).not.toBeNull());
    await waitFor(() => expect(pad(3, 2)).toHaveAttribute("data-look", "loaded"));
    const { clips } = await services.library.clipsList();
    expect(clips).toHaveLength(1);
    expect(clips[0]!.beats).toBe(8);
    expect(pad(3, 2)).toHaveAccessibleName(new RegExp(`^Row 3, column 2, ${clips[0]!.name}, loop, loaded$`));
    expect(screen.queryByRole("group", { name: "Capture from a deck" })).not.toBeInTheDocument();
  });

  it("says a capture takes the mix because no stem model is installed, and offers Setup's Stems step", async () => {
    const { services, user } = await setup();
    const { tracks } = await services.host.search(SOURCE, "");
    await services.studio.loadTrack(1, SOURCE, tracks[0]!);
    await waitFor(() => expect(services.studio.state.get().decks[1].grid).not.toBeNull());
    services.mock.setup.setDemoState("not_installed");
    // Then a mix-only load (engine protocol 1.2 `mix`): the deck plays its full mix, with no stems.
    await act(async () => {
      await services.studio.command({ cmd: "deck.load", deck: 1, track: { plugin_id: SOURCE, track_id: tracks[0]!.id }, mix: { path: "/music/demo.wav", track_hash: "ab".repeat(32) },
        beat_grid: { beats: Array.from({ length: 256 }, (_, at) => at / 2), bpm: 120, downbeat_index: 0, beats_per_bar: 4 },
      });
    });
    await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
    expect(services.studio.state.get().decks[1].transport.stems).toBeNull();
    await user.click(screen.getByRole("button", { name: "Capture from a deck" }));
    const strip = screen.getByRole("group", { name: "Capture from a deck" });
    expect(await within(strip).findByText("Mix only: no stem model installed · Press a pad")).toBeInTheDocument();
    expect(within(strip).queryByText(/failed/)).not.toBeInTheDocument();
    await user.click(within(strip).getByRole("button", { name: "Set up stems" }));
    expect(setupFlowFor(services).state.get().progress.current).toBe("stems");
  });

  it("takes the next bars when a deck has not played enough, counting them in on the pad until it fires; the pad or Esc goes back", async () => {
    const { services, hints, user } = await setup();
    const { tracks } = await services.host.search(SOURCE, "");
    await services.studio.loadTrack(1, SOURCE, tracks[0]!);
    await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
    await services.studio.command({ cmd: "deck.seek", deck: 1, to: { beat: 9.5 } });
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.beat).toBeGreaterThan(9));
    await user.click(screen.getByRole("button", { name: "Capture from a deck" }));
    const strip = screen.getByRole("group", { name: "Capture from a deck" });
    for (const stem of ["Drums", "Bass", "Music"]) await user.click(within(strip).getByRole("button", { name: stem }));
    fireEvent.pointerDown(pad(2, 2), { button: 0, pointerId: 1 });
    // Two bars played of four: the press is kept, never asked about; the strip closes and the pad counts the next four in.
    expect(screen.queryByRole("group", { name: "Capture from a deck" })).not.toBeInTheDocument();
    expect(pad(2, 2)).toHaveAccessibleName("Row 2, column 2, empty, capturing 0 of 4 bars");
    expect(pad(2, 2)).toHaveTextContent("0/4");
    expect(hints.spoken.get()?.text).toMatch(/^Capturing the next 4 bars of deck A into row 2, column 2/);
    // Esc is "Back": the strip is armed again with the same choices.
    fireEvent.keyDown(pad(2, 2), { key: "Escape" });
    const again = screen.getByRole("group", { name: "Capture from a deck" });
    expect(within(again).getByRole("button", { name: "Vocals" })).toHaveAttribute("aria-pressed", "true");
    expect(within(again).getByRole("button", { name: "Drums" })).toHaveAttribute("aria-pressed", "false");
    expect(pad(2, 2)).toHaveAccessibleName("Row 2, column 2, empty");
    fireEvent.pointerDown(pad(2, 2), { button: 0, pointerId: 1 });
    await services.studio.command({ cmd: "deck.seek", deck: 1, to: { beat: 17.5 } });
    await waitFor(() => expect(pad(2, 2)).toHaveAccessibleName("Row 2, column 2, empty, capturing 2 of 4 bars"));
    expect(services.studio.state.get().pads["2.2"].pending).toBe(false);
    await services.studio.command({ cmd: "deck.seek", deck: 1, to: { beat: 25.5 } });
    await waitFor(() => expect(services.studio.state.get().pads["2.2"].clip).not.toBeNull());
    const { clips } = await services.library.clipsList();
    expect(clips[0]!.beats).toBe(16);
    expect(clips[0]!.name).toBe(`Vox · ${tracks[0]!.title}`);
    await waitFor(() => expect(pad(2, 2)).toHaveAccessibleName(new RegExp(`^Row 2, column 2, Vox · ${tracks[0]!.title}, loop, `)));
    // The pad shows the track in one line; its stem dot says "Vox".
    expect(pad(2, 2).querySelector(".pad-name")).toHaveTextContent(new RegExp(`^${tracks[0]!.title.replace(/[()]/g, ".")}$`));
    expect(pad(2, 2).querySelectorAll(".pad-stems i")).toHaveLength(1);
  });

  it("starts the wait even when the deck has played nothing, and the pad press goes back to the strip", async () => {
    const { services, user } = await setup();
    const { tracks } = await services.host.search(SOURCE, "");
    await services.studio.loadTrack(1, SOURCE, tracks[0]!);
    await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
    await user.click(screen.getByRole("button", { name: "Capture from a deck" }));
    fireEvent.pointerDown(pad(4, 1), { button: 0, pointerId: 1 });
    expect(pad(4, 1)).toHaveAccessibleName("Row 4, column 1, empty, capturing 0 of 4 bars");
    fireEvent.pointerDown(pad(4, 1), { button: 0, pointerId: 1 });
    expect(screen.getByRole("group", { name: "Capture from a deck" })).toBeInTheDocument();
    fireEvent.pointerDown(pad(4, 1), { button: 0, pointerId: 1 });
    await services.studio.command({ cmd: "deck.seek", deck: 1, to: { beat: 32 } });
    await waitFor(() => expect(services.studio.state.get().pads["4.1"].clip).not.toBeNull());
    expect((await services.library.clipsList()).clips[0]!.name).toBe(`Full · ${tracks[0]!.title}`);
  });

  it("keeps the strip armed with its choices after a refused capture and says why", async () => {
    const { user } = await setup();
    await user.click(screen.getByRole("button", { name: "Capture from a deck" }));
    const strip = screen.getByRole("group", { name: "Capture from a deck" });
    await user.click(within(strip).getByRole("radio", { name: "Deck B, is empty" }));
    await user.click(within(strip).getByRole("radio", { name: "2 bars" }));
    fireEvent.pointerDown(pad(1, 3), { button: 0, pointerId: 1 });
    await waitFor(() => expect(within(screen.getByRole("group", { name: "Capture from a deck" })).getByRole("status")).toHaveTextContent(/^Failed/));
    expect(within(screen.getByRole("group", { name: "Capture from a deck" })).getByRole("radio", { name: "2 bars" })).toHaveAttribute("aria-checked", "true");
    expect(pad(1, 3)).toHaveAttribute("data-armed", "empty");
  });

  it("refuses to capture into a playing pad: stop it first", async () => {
    const { services, hints, user } = await setup();
    const kick = await importClip(services, "Kick loop");
    await services.commands.run("grid.quantize", { value: "off" });
    await services.commands.run("clip.load", { row: 1, column: 1, clip: kick.uid });
    await waitFor(() => expect(pad(1, 1)).toHaveAttribute("data-look", "loaded"));
    await act(async () => { await services.commands.run("clip.launch", { row: 1, column: 1, action: "press" }); });
    await waitFor(() => expect(pad(1, 1)).toHaveAttribute("data-look", "playing"));
    await user.click(screen.getByRole("button", { name: "Capture from a deck" }));
    fireEvent.pointerDown(pad(1, 1), { button: 0, pointerId: 1 });
    expect(hints.spoken.get()?.text).toBe("Stop the pad first");
    fireEvent.keyDown(screen.getByRole("group", { name: "Capture from a deck" }), { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Capture from a deck" })).not.toBeInTheDocument();
  });

  it("saves the grid as a preset and loads it back through the library", async () => {
    const { services, user } = await setup();
    const kick = await importClip(services, "Kick loop");
    await services.commands.run("clip.load", { row: 1, column: 2, clip: kick.uid, mode: "oneshot" });
    await waitFor(() => expect(pad(1, 2)).toHaveAccessibleName(/one-shot, loaded$/));
    await user.click(screen.getByRole("button", { name: "Pad presets" }));
    expect(await screen.findByText("No presets yet")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: "New preset name" }), "Warm-up");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("button", { name: "Load Warm-up" })).toBeInTheDocument();
    await services.commands.run("clip.unload", { row: 1, column: 2 });
    await waitFor(() => expect(pad(1, 2)).toHaveAccessibleName("Row 1, column 2, empty"));
    await user.click(screen.getByRole("button", { name: "Load Warm-up" }));
    await waitFor(() => expect(pad(1, 2)).toHaveAccessibleName("Row 1, column 2, Kick loop, one-shot, loaded"));
  });

  it("edits a pad in Studio: name and launch mode through the settings popover, Esc returns focus", async () => {
    const { services, user } = await setup();
    const kick = await importClip(services, "Kick loop");
    await services.commands.run("clip.load", { row: 5, column: 5, clip: kick.uid });
    await waitFor(() => expect(pad(5, 5)).toHaveAccessibleName(/Kick loop, loop, loaded$/));
    pad(5, 5).focus();
    fireEvent.keyDown(pad(5, 5), { key: "F2" });
    const popover = await screen.findByRole("group", { name: "Settings for Row 5, column 5" });
    const name = within(popover).getByRole("textbox", { name: "Name" });
    expect(name).toHaveFocus();
    await user.clear(name);
    await user.type(name, "Big kick{Enter}");
    await user.click(within(popover).getByRole("radio", { name: "Gate" }));
    await waitFor(() => expect(pad(5, 5)).toHaveAccessibleName("Row 5, column 5, Big kick, gate, loaded"));
    fireEvent.keyDown(within(popover).getByRole("radio", { name: "Gate" }), { key: "Escape" });
    expect(screen.queryByRole("group", { name: /^Settings for/ })).not.toBeInTheDocument();
    expect(pad(5, 5)).toHaveFocus();
  });

  it("plays pads from the keyboard map while the grid has focus", async () => {
    const { services, user } = await setup();
    const kick = await importClip(services, "Kick loop");
    await services.commands.run("grid.quantize", { value: "off" });
    await services.commands.run("clip.load", { row: 6, column: 2, clip: kick.uid });
    await user.click(screen.getByRole("button", { name: /^Keyboard pad map: Off$/ }));
    await user.click(screen.getByRole("button", { name: /^Keyboard pad map: 4×4$/ }));
    expect(screen.getByRole("button", { name: "Keyboard pad map: 8×8" })).toBeInTheDocument();
    pad(1, 1).focus();
    fireEvent.keyDown(pad(1, 1), { key: "W", code: "KeyW", shiftKey: true });
    fireEvent.keyUp(pad(1, 1), { key: "W", code: "KeyW", shiftKey: true });
    await waitFor(() => expect(pad(6, 2)).toHaveAttribute("data-look", "playing"));
  });

  it("Booth: 56 px pads with nothing that edits stored data, and Delete needs a hold", async () => {
    const { services } = await setup("booth");
    const kick = await importClip(services, "Kick loop");
    await services.commands.run("clip.load", { row: 1, column: 1, clip: kick.uid });
    await waitFor(() => expect(pad(1, 1)).toHaveAccessibleName(/loaded$/));
    expect(screen.getByRole("region", { name: "Pad grid, performance" })).toHaveClass("pad-panel-booth");
    expect(screen.queryByRole("button", { name: "Pad presets" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Clip browser" })).not.toBeInTheDocument();
    expect(screen.queryByRole("slider", { name: /^Row \d level$/ })).not.toBeInTheDocument();
    fireEvent.contextMenu(pad(1, 1));
    expect(screen.queryByRole("group", { name: /^Settings for/ })).not.toBeInTheDocument();
    pad(1, 1).focus();
    fireEvent.keyDown(pad(1, 1), { key: "Delete" });
    expect(pad(1, 1)).toHaveAttribute("data-holding", "true");
    fireEvent.keyUp(pad(1, 1), { key: "Delete" });
    expect(pad(1, 1)).not.toHaveAttribute("data-holding");
    expect(pad(1, 1)).toHaveAccessibleName(/loaded$/);
  });

  it("is unavailable, not failed, when the engine lacks the pad grid", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    render(<ServicesProvider services={services}><PadGridPanel /></ServicesProvider>);
    act(() => {
      services.studio.state.update((state) => ({ ...state, connection: "connected", features: ["clock"] }));
    });
    expect(screen.getByText("This engine does not support the pad grid")).toBeInTheDocument();
    expect(screen.queryByRole("grid")).not.toBeInTheDocument();
  });
});
