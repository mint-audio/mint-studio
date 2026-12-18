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
  it("shows the loaded song with its BPM and remaining time, and plays through the registry", async () => {
    const { services, track } = await loaded();
    expect(screen.getByText(track.title)).toBeInTheDocument();
    expect(screen.getByText("BPM")).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Play deck A" }));
    await waitFor(() => expect(services.studio.state.get().decks[1].transport.playing).toBe(true));
    expect(screen.getByRole("button", { name: "Pause deck A" })).toHaveAttribute("aria-pressed", "true");
  });

  it("switches pad modes with the mode switch and its arrow keys", async () => {
    await loaded();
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
    expect(screen.getByRole("group", { name: "Loop roll pads, deck A" })).toBeInTheDocument();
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
  });

  it("Studio edits the grid and saves it to the library", async () => {
    const { services } = await loaded();
    const save = vi.spyOn(services.library, "gridSaveDeck");
    const user = userEvent.setup();
    const grid = screen.getByRole("group", { name: "Beat grid, deck A" });
    await user.click(within(grid).getByRole("button", { name: "Shift grid later 10 ms, deck A" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ track: services.studio.state.get().decks[1].trackUid })));
  });

  it("Studio names a hot cue and the name shows on its pad", async () => {
    const { services } = await loaded();
    const user = userEvent.setup();
    fireEvent.pointerDown(screen.getByRole("button", { name: /Hot cue 1, deck A, empty/ }), { button: 0 });
    await waitFor(() => expect(services.studio.state.get().decks[1].cues[1]).toBeDefined());
    await user.click(screen.getByRole("button", { name: "Name and colour cues, deck A" }));
    const name = await screen.findByRole("textbox", { name: "Name of Hot cue 1, deck A" });
    await user.type(name, "Drop{Enter}");
    expect(await screen.findByRole("button", { name: /Hot cue 1 "Drop", deck A/ })).toBeInTheDocument();
  });

  it("Booth shows the performance variant: no grid editing or cue naming", async () => {
    await loaded("booth");
    expect(screen.getByRole("button", { name: "Play deck A" })).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Beat grid, deck A" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Name and colour cues/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Hot cues 9 to 16/ })).not.toBeInTheDocument();
  });

  it("key match says why it cannot act with no other deck to match", async () => {
    await loaded();
    expect(screen.getByRole("button", { name: "Key match, deck A" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Key match, deck A" })).toHaveAttribute("aria-description", "Key match needs another deck as master");
  });
});
