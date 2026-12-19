import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import { describeControl } from "../../shell/HintBar";
import { HintProvider, ShellHints } from "../../shell/hints";
import { testServices } from "../../testServices";
import { DeckPanel } from "./DeckPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

const SOURCE = "org.mint.source.local-files";

async function loaded(workspace: "studio" | "booth" = "studio", hints = new ShellHints(), stemModel = true) {
  const services = testServices();
  disposers.push(services.dispose);
  if (!stemModel) services.mock.setup.setDemoState("not_installed");
  await services.profiles.update({ workspace });
  services.studio.start();
  services.commands.start();
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  const { tracks } = await services.host.search(SOURCE, "");
  await services.studio.loadTrack(1, SOURCE, tracks[0]!);
  await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
  render(<ServicesProvider services={services}><HintProvider value={hints}><DeckPanel deck={1} /></HintProvider></ServicesProvider>);
  return { services, track: tracks[0]! };
}

describe("deck panel", () => {
  it("gives every keyed deck control its params, so the hint bar names deck A's own keys", async () => {
    await loaded();
    const hint = (name: string | RegExp) => describeControl(screen.getByRole("button", { name }), false);
    expect(hint("Play deck A")).toMatch(/· X$/);
    expect(hint(/^Cue, deck A/)).toMatch(/· Z$/);
    expect(hint(/^Sync deck A/)).toMatch(/· C$/);
    expect(hint("Hot cue 2, deck A, empty: sets it here")).toMatch(/· 2$/);
    expect(hint("Hot cue 5, deck A, empty: sets it here")).not.toMatch(/·/);
    expect(hint("Loop 4 beats, deck A")).toMatch(/· V$/);
    expect(hint("Jump back 4 beats, deck A")).toMatch(/· A$/);
    expect(hint("Jump forward 4 beats, deck A")).toMatch(/· S$/);
    expect(screen.getByRole("button", { name: "Play deck A" })).toHaveAttribute("data-command-params", JSON.stringify({ deck: 1 }));
  });

  it("says once that no stem model is installed and offers stem setup instead of a Retry that would fail again", async () => {
    const { services } = await loaded("studio", new ShellHints(), false);
    const run = vi.spyOn(services.commands, "run");
    act(() => services.studio.state.update((state) => ({
      ...state, decks: { ...state.decks, 1: { ...state.decks[1], stage: "failed", failure: { component: "Stem splitter", message: "The stem model is not installed." } } },
    })));
    const open = await screen.findByRole("button", { name: "Open stem setup" });
    expect(screen.getByText("No stem model installed")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
    expect(screen.queryByText("The stem model is not installed.")).not.toBeInTheDocument();
    await userEvent.click(open);
    expect(run).toHaveBeenCalledWith("view.panel.open", { panel: "setup" });
  });

  it("shows the loaded song with its key, BPM and remaining time, and plays through the registry", async () => {
    const { services, track } = await loaded();
    expect(screen.getByText(track.title)).toBeInTheDocument();
    expect(screen.getByText("BPM")).toBeInTheDocument();
    expect(screen.getByText("Remain")).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Play deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.playing).toBe(true));
    expect(screen.getByRole("button", { name: "Pause deck A" })).toHaveAttribute("aria-pressed", "true");
  });

  it("Booth switches pad modes with one press, and arrow keys move along the switch", async () => {
    await loaded("booth");
    const user = userEvent.setup();
    expect(screen.getByRole("group", { name: "Hot cue pads, deck A" })).toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: "Beat jump" }));
    const jumps = screen.getByRole("group", { name: "Beat jump pads, deck A" });
    expect(within(jumps).getAllByRole("button")).toHaveLength(8);
    expect(within(jumps).getByRole("button", { name: "Jump back 8 beats, deck A" })).toBeInTheDocument();
    screen.getByRole("radio", { name: "Beat jump" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("radio", { name: "Loop roll" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "Loop roll" })).toHaveFocus();
    const roll = screen.getByRole("group", { name: "Loop roll pads, deck A" });
    expect(within(roll).getByRole("button", { name: "Hold to roll 1/16 beat, deck A" })).toBeInTheDocument();
    expect(within(roll).getByRole("button", { name: /Reverse, deck A/ })).toBeInTheDocument();
    expect(within(roll).getByRole("button", { name: /Censor, deck A/ })).toBeInTheDocument();
  });

  it("shows a refusal in words, with the engine's code only in the tooltip", async () => {
    const { services } = await loaded();
    expect(await services.studio.command({ cmd: "deck.loop.set", deck: 1, beats: 0 })).toBe(false);
    const status = await screen.findByRole("alert");
    expect(within(status).getByText("Refused")).toBeInTheDocument();
    expect(status.textContent).not.toMatch(/invalid_value/);
    expect(status.getAttribute("title")).toMatch(/\(invalid_value\)$/);
  });

  it("moves focus to the deck's panel when Eject takes the focused button away", async () => {
    await loaded();
    const user = userEvent.setup();
    screen.getByRole("button", { name: "Eject deck A" }).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Deck A is empty" })).toBeDisabled());
    expect(screen.getByRole("region", { name: "Deck A" })).toHaveFocus();
  });

  it("shows a placeholder for a song whose source names no artist", async () => {
    const { services, track } = await loaded();
    act(() => services.studio.state.update((state) => ({ ...state, decks: { ...state.decks, 1: { ...state.decks[1], track: { ...track, artist: "" } } } })));
    expect(screen.getByText("Unknown artist")).toBeInTheDocument();
  });

  it("an empty deck offers one way to find a song: the library search", async () => {
    const { services } = await loaded();
    const run = vi.spyOn(services.commands, "run");
    await act(() => services.studio.eject(1));
    await userEvent.click(await screen.findByRole("button", { name: "Find a song" }));
    expect(run).toHaveBeenCalledWith("view.search");
  });

  it("names key lock in words, not with the layout lock's padlock", async () => {
    await loaded();
    expect(screen.getByRole("button", { name: /^Key lock, deck A/ })).toHaveTextContent("Key");
  });

  it("Studio picks the mode and the hot cue page from one select", async () => {
    await loaded();
    const user = userEvent.setup();
    expect(screen.getByRole("group", { name: "Hot cue 1 to 8 pads, deck A" })).toBeInTheDocument();
    await user.selectOptions(screen.getByRole("combobox", { name: "Pad mode, deck A" }), "hotcue:2");
    const page = screen.getByRole("group", { name: "Hot cue 9 to 16 pads, deck A" });
    expect(within(page).getByRole("button", { name: /Hot cue 9, deck A, empty/ })).toBeInTheDocument();
    await user.selectOptions(screen.getByRole("combobox", { name: "Pad mode, deck A" }), "stems");
    expect(screen.getByRole("group", { name: "Stems pads, deck A" })).toBeInTheDocument();
  });

  it("sets a hot cue from the keyboard on an empty pad and shows it lit", async () => {
    const { services } = await loaded();
    const pad = screen.getByRole("button", { name: /Hot cue 2, deck A, empty/ });
    pad.focus();
    fireEvent.keyDown(pad, { key: "Enter" });
    fireEvent.keyUp(pad, { key: "Enter" });
    await waitFor(() => expect(services.studio.state.get().decks[1].cues[2]).toBeDefined());
    expect(await screen.findByRole("button", { name: /^Hot cue 2, deck A\. Shift\+click clears it/ })).toHaveAttribute("aria-pressed", "true");
  });

  it("beat jumps by the chosen size", async () => {
    const { services } = await loaded();
    const send = vi.spyOn(services.engine, "send");
    const user = userEvent.setup();
    await user.selectOptions(screen.getByRole("combobox", { name: "Beat jump size, deck A" }), "16");
    await user.click(screen.getByRole("button", { name: "Jump forward 16 beats, deck A" }));
    await waitFor(() => expect(send).toHaveBeenCalledWith(expect.objectContaining({ cmd: "deck.seek", deck: 1, to: { beat: 16 }, relative: true })));
  });

  it("the loop strip sets a loop whatever the pad mode, keeping the hot cues; pressing it again exits", async () => {
    const { services } = await loaded("booth");
    // Past the first downbeat, so the whole loop lies on the grid.
    await act(() => services.studio.command({ cmd: "deck.seek", deck: 1, to: { beat: 8 } }));
    const user = userEvent.setup();
    expect(screen.getByRole("group", { name: "Hot cue pads, deck A" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Loop 4 beats, deck A" }));
    expect(screen.getByRole("group", { name: "Hot cue pads, deck A" })).toBeInTheDocument();
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.loop?.active).toBe(true));
    const on = await screen.findByRole("button", { name: "Exit the 4 beat loop, deck A" });
    expect(on).toHaveAttribute("aria-pressed", "true");
    await user.click(on);
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.loop?.active ?? false).toBe(false));
  });

  it("the loop strip names the length asked for, from the loop.beats control, not the loop's clamped beats", async () => {
    const { services } = await loaded("booth");
    // As the engine reports a loop set before the first beat: its start clamped to beat 0, 8 beats asked for.
    act(() => services.studio.state.update((state) => ({
      ...state,
      controls: { ...state.controls, "deck.1.loop.beats": 8 },
      decks: { ...state.decks, 1: { ...state.decks[1], transport: { ...state.decks[1].transport, loop: { active: true, startBeat: 0, endBeat: 7.8 } } } },
    })));
    expect(await screen.findByRole("button", { name: "Exit the 8 beat loop, deck A" })).toBeInTheDocument();
  });

  it("key pads shift the key and say why key match cannot act", async () => {
    const { services } = await loaded("booth");
    const user = userEvent.setup();
    await user.click(screen.getByRole("radio", { name: "Key" }));
    await user.click(screen.getByRole("button", { name: "Key shift +2 semitones, deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.pitchSemitones).toBe(2));
    expect(await screen.findByRole("button", { name: "Key shift +2 semitones, deck A" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Key match, deck A" })).toHaveAttribute("aria-description", "Key match needs another deck as master");
  });

  it("asks for a hold to eject an audible deck, and ejects a silent one at once", async () => {
    const { services } = await loaded();
    await act(() => services.studio.command({ cmd: "deck.play", deck: 1 }));
    const eject = await screen.findByRole("button", { name: "Hold to eject deck A" });
    expect(eject).toHaveAttribute("aria-description", "Hold to confirm");
    fireEvent.click(eject);
    expect(services.studio.state.get().decks[1].stage).toBe("ready");
    await act(() => services.studio.command({ cmd: "deck.pause", deck: 1 }));
    fireEvent.click(await screen.findByRole("button", { name: "Eject deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("empty"));
    expect(screen.getByText("Load a song")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Deck A is empty" })).toBeDisabled();
  });

  it("Studio seeks a paused deck from the overview but refuses while it plays; Booth leaves the overview to the waveform lanes", async () => {
    const { services } = await loaded();
    const send = vi.spyOn(services.engine, "send");
    const overview = screen.getByRole("slider", { name: /Position in .*, deck A/ });
    fireEvent.keyDown(overview, { key: "ArrowRight" });
    await waitFor(() => expect(send).toHaveBeenCalledWith(expect.objectContaining({ cmd: "deck.seek", deck: 1 })));
    await act(() => services.studio.command({ cmd: "deck.play", deck: 1 }));
    send.mockClear();
    await waitFor(() => expect(screen.getByRole("slider", { name: /Position in/ })).toHaveAttribute("aria-disabled", "true"));
    fireEvent.keyDown(screen.getByRole("slider", { name: /Position in/ }), { key: "ArrowRight" });
    fireEvent.pointerDown(screen.getByRole("slider", { name: /Position in/ }), { button: 0, clientX: 10 });
    expect(send).not.toHaveBeenCalledWith(expect.objectContaining({ cmd: "deck.seek" }));
    await act(() => services.profiles.update({ workspace: "booth" }));
    expect(await screen.findByRole("button", { name: "Pause deck A" })).toBeInTheDocument();
    expect(screen.queryByRole("slider", { name: /Position in/ })).not.toBeInTheDocument();
  });

  it("Studio edits the grid behind its own toggle, saves it to the library and says so", async () => {
    const { services } = await loaded();
    const save = vi.spyOn(services.library, "gridSaveDeck");
    const user = userEvent.setup();
    expect(screen.queryByRole("button", { name: "Shift grid later 10 ms, deck A" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Edit the beat grid, deck A" }));
    const grid = screen.getByRole("region", { name: "Beat grid editor, deck A" });
    expect(within(grid).getByText("Grid")).toBeInTheDocument();
    await user.click(within(grid).getByRole("button", { name: "Shift grid later 10 ms, deck A" }));
    expect(within(grid).getByRole("button", { name: "Shift grid later 10 ms, deck A" })).toHaveTextContent("+10 ms");
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ track: services.studio.state.get().decks[1].trackUid })));
    await user.click(within(grid).getByRole("button", { name: "Done editing the grid, deck A" }));
    expect(screen.getByRole("group", { name: "Hot cue 1 to 8 pads, deck A" })).toBeInTheDocument();
  });

  it("the grid editor's Undo reverts the change and says what it undid instead of still offering Ctrl+Z", async () => {
    const hints = new ShellHints();
    const { services } = await loaded("studio", hints);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Edit the beat grid, deck A" }));
    const grid = screen.getByRole("region", { name: "Beat grid editor, deck A" });
    const before = services.studio.state.get().decks[1].grid!.bpm;
    await user.click(within(grid).getByRole("button", { name: "Double the grid tempo, deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].grid!.bpm).toBeCloseTo(before * 2));
    expect(hints.spoken.get()?.text).toMatch(/^Grid doubled on deck A.*Ctrl\+Z undoes it$/);
    await user.click(within(grid).getByRole("button", { name: "Undo the last change, deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].grid!.bpm).toBeCloseTo(before));
    await waitFor(() => expect(hints.spoken.get()?.text).toBe("Undone: Halve / double grid. Ctrl+Shift+Z redoes it"));
  });

  it("the grid editor's Reset acts only after a hold and never promises Ctrl+Z, which cannot undo it", async () => {
    const hints = new ShellHints();
    const { services } = await loaded("studio", hints);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Edit the beat grid, deck A" }));
    const grid = screen.getByRole("region", { name: "Beat grid editor, deck A" });
    const before = services.studio.state.get().decks[1].grid!.bpm;
    await user.click(within(grid).getByRole("button", { name: "Double the grid tempo, deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].grid!.bpm).toBeCloseTo(before * 2));
    const reset = within(grid).getByRole("button", { name: "Reset the grid to the analysis, deck A" });
    expect(reset).toHaveAccessibleDescription("Hold to confirm");
    // A press alone resets nothing and says to hold.
    await user.click(reset);
    expect(services.studio.state.get().decks[1].grid!.bpm).toBeCloseTo(before * 2);
    expect(hints.spoken.get()?.text).toMatch(/^Hold Reset/);
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      fireEvent.pointerDown(reset, { button: 0, pointerId: 1 });
      await act(() => vi.advanceTimersByTimeAsync(900));
      fireEvent.pointerUp(reset, { pointerId: 1 });
    } finally {
      vi.useRealTimers();
    }
    await waitFor(() => expect(services.studio.state.get().decks[1].grid!.bpm).toBeCloseTo(before));
    await waitFor(() => expect(hints.spoken.get()?.text).toMatch(/^Grid reset to the analysis on deck A/));
    expect(hints.spoken.get()?.text).not.toMatch(/Ctrl\+Z/);
    expect(hints.spoken.get()?.text).toMatch(/This cannot be undone$/);
  });

  it("Studio colours a hot cue with a named colour, marks the choice and paints the pad with it", async () => {
    const { services } = await loaded();
    const user = userEvent.setup();
    fireEvent.pointerDown(screen.getByRole("button", { name: /Hot cue 1, deck A, empty/ }), { button: 0 });
    await waitFor(() => expect(services.studio.state.get().decks[1].cues[1]).toBeDefined());
    await user.click(screen.getByRole("button", { name: "Name and colour cues, deck A" }));
    const colours = await screen.findByRole("radiogroup", { name: "Colour of Hot cue 1, deck A" });
    expect(within(colours).getByRole("radio", { name: "Default colour" })).toHaveAttribute("aria-checked", "true");
    await user.click(within(colours).getByRole("radio", { name: "Purple" }));
    await waitFor(() => expect(within(screen.getByRole("radiogroup", { name: "Colour of Hot cue 1, deck A" })).getByRole("radio", { name: "Purple" })).toHaveAttribute("aria-checked", "true"));
    await user.click(screen.getByRole("button", { name: "Done naming cues, deck A" }));
    await waitFor(() => expect(screen.getByRole("button", { name: /^Hot cue 1, deck A\./ }).style.getPropertyValue("--pad")).toBe("var(--track-purple)"));
  });

  it("Studio names a hot cue in the cue editor, which takes the pads' place until Done", async () => {
    const { services } = await loaded();
    const user = userEvent.setup();
    fireEvent.pointerDown(screen.getByRole("button", { name: /Hot cue 1, deck A, empty/ }), { button: 0 });
    await waitFor(() => expect(services.studio.state.get().decks[1].cues[1]).toBeDefined());
    await user.click(screen.getByRole("button", { name: "Name and colour cues, deck A" }));
    expect(screen.queryByRole("group", { name: /pads, deck A/ })).not.toBeInTheDocument();
    const name = await screen.findByRole("textbox", { name: "Name of Hot cue 1, deck A" });
    await user.type(name, "Drop{Enter}");
    await user.click(screen.getByRole("button", { name: "Done naming cues, deck A" }));
    expect(await screen.findByRole("button", { name: /Hot cue 1 "Drop", deck A/ })).toBeInTheDocument();
  });

  it("Booth shows the performance variant: no grid editing, cue naming or hot cue pages", async () => {
    await loaded("booth");
    expect(screen.getByRole("button", { name: "Play deck A" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Quantize, deck A/ })).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Beat grid, deck A" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Name and colour cues/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Pad mode, deck A" })).not.toBeInTheDocument();
  });

  it("key match says why it cannot act with no other deck to match", async () => {
    await loaded();
    await userEvent.setup().selectOptions(screen.getByRole("combobox", { name: "Pad mode, deck A" }), "key");
    expect(screen.getByRole("button", { name: "Key match, deck A" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Key match, deck A" })).toHaveAttribute("aria-description", "Key match needs another deck as master");
  });

  it("Booth bends the tempo while a bend button is held, and labels both times in the time box", async () => {
    const { services } = await loaded("booth");
    const send = vi.spyOn(services.engine, "send");
    const faster = screen.getByRole("button", { name: "Bend deck A faster: hold" });
    fireEvent.pointerDown(faster, { button: 0 });
    await waitFor(() => expect(send).toHaveBeenCalledWith(expect.objectContaining({ cmd: "deck.jog", deck: 1, mode: "bend" })));
    fireEvent.pointerUp(faster);
    const sent = send.mock.calls.length;
    await new Promise((resolve) => setTimeout(resolve, 120));
    expect(send.mock.calls.length).toBe(sent);
    expect(screen.getByRole("button", { name: "Bend deck A slower: hold" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Key lock, deck A/ })).toBeInTheDocument();
    expect(screen.getByText("Remain")).toBeInTheDocument();
    expect(screen.getByText("Elapsed")).toBeInTheDocument();
  });

  it("asks the dock for the room its layout needs, at least 252 px wide in Booth, and gives it back when it goes", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    await services.profiles.update({ workspace: "booth" });
    services.studio.start();
    await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
    const observed: ((entries: readonly unknown[]) => void)[] = [];
    vi.stubGlobal("ResizeObserver", class { constructor(callback: (entries: readonly unknown[]) => void) { observed.push(callback); } observe() {} disconnect() {} });
    const height = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(120);
    const setConstraints = vi.fn();
    const none = { dispose: () => undefined };
    const dock = { height: 300, group: { api: { height: 300, setConstraints } }, onDidGroupChange: () => none, onDidDimensionsChange: () => none };
    const { unmount } = render(<ServicesProvider services={services}><DeckPanel deck={1} dock={dock as never} /></ServicesProvider>);
    act(() => observed.forEach((callback) => callback([])));
    expect(setConstraints).toHaveBeenCalledWith(expect.objectContaining({ minimumWidth: 252, minimumHeight: expect.any(Number) }));
    unmount();
    expect(setConstraints).toHaveBeenLastCalledWith({ minimumHeight: 0, minimumWidth: 0 });
    height.mockRestore();
    vi.unstubAllGlobals();
  });

  it("the tempo button steps the fader's range", async () => {
    await loaded();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /range ±8%, deck A: change the range to ±16%/ }));
    expect(screen.getByRole("button", { name: /range ±16%, deck A/ })).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Tempo, deck A" })).toHaveAttribute("aria-valuemin", "0.84");
  });
});
