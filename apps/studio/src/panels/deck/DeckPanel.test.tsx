import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { DeckPanel } from "./DeckPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

const SOURCE = "org.mint.source.local-files";

async function loaded(workspace: "studio" | "booth" = "studio") {
  const services = testServices();
  disposers.push(services.dispose);
  await services.profiles.update({ workspace });
  services.studio.start();
  services.commands.start();
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  const { tracks } = await services.host.search(SOURCE, "");
  await services.studio.loadTrack(1, SOURCE, tracks[0]!);
  await waitFor(() => expect(services.studio.state.get().decks[1].stage).toBe("ready"));
  render(<ServicesProvider services={services}><DeckPanel deck={1} /></ServicesProvider>);
  return { services, track: tracks[0]! };
}

describe("deck panel", () => {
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

  it("loop pads set a loop of their size and light it; pressing it again exits", async () => {
    const { services } = await loaded("booth");
    // Past the first downbeat, so the whole loop lies on the grid.
    await act(() => services.studio.command({ cmd: "deck.seek", deck: 1, to: { beat: 8 } }));
    const user = userEvent.setup();
    await user.click(screen.getByRole("radio", { name: "Loop" }));
    expect(screen.getByRole("button", { name: "Halve loop, deck A" })).toHaveAttribute("aria-description", "Set a loop first");
    await user.click(screen.getByRole("button", { name: "Loop 4 beats, deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.loop?.active).toBe(true));
    const on = await screen.findByRole("button", { name: "Exit the 4 beat loop, deck A" });
    expect(on).toHaveAttribute("aria-pressed", "true");
    await user.click(on);
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.loop?.active ?? false).toBe(false));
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

  it("Studio seeks a paused deck from the overview but refuses while it plays; Booth's overview only shows", async () => {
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
    expect(await screen.findByRole("img", { name: /Overview of .*, deck A/ })).toBeInTheDocument();
    expect(screen.queryByRole("slider", { name: /Position in/ })).not.toBeInTheDocument();
  });

  it("Studio edits the grid and saves it to the library", async () => {
    const { services } = await loaded();
    const save = vi.spyOn(services.library, "gridSaveDeck");
    const user = userEvent.setup();
    const grid = screen.getByRole("group", { name: "Beat grid, deck A" });
    await user.click(within(grid).getByRole("button", { name: "Shift grid later 10 ms, deck A" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ track: services.studio.state.get().decks[1].trackUid })));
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
    expect(screen.getByRole("button", { name: "Key match, deck A" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Key match, deck A" })).toHaveAttribute("aria-description", "Key match needs another deck as master");
  });

  it("the tempo button steps the fader's range", async () => {
    await loaded();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /range ±8%, deck A: change the range to ±16%/ }));
    expect(screen.getByRole("button", { name: /range ±16%, deck A/ })).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Tempo, deck A" })).toHaveAttribute("aria-valuemin", "0.84");
  });
});
