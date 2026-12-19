import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Workspace } from "../bridge/control";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { CommandPalette } from "./CommandPalette";
import { PaletteRecents } from "./paletteModel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function mount(workspace: Workspace) {
  const services = testServices();
  disposers.push(services.dispose);
  services.studio.start();
  services.commands.start();
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  const onClose = vi.fn();
  const run = vi.spyOn(services.commands, "run");
  render(
    <ServicesProvider services={services}>
      <button type="button">Outside</button>
      <CommandPalette workspace={workspace} recents={new PaletteRecents(services.documents)} onClose={onClose} />
    </ServicesProvider>,
  );
  return { services, onClose, run, input: screen.getByRole("combobox", { name: "Search commands" }) };
}

describe("CommandPalette", () => {
  it("finds a command by fuzzy title, shows its group, scope and keys, and runs it with Enter", async () => {
    const { run, onClose, input } = await mount("studio");
    expect(input).toHaveFocus();
    const user = userEvent.setup();
    await user.type(input, "xfadr center");
    const option = screen.getAllByRole("option")[0]!;
    expect(option).toHaveTextContent("Crossfader to center");
    expect(option).toHaveTextContent("Mixer · Engine");
    expect(within(option).getByText("W")).toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(run).toHaveBeenCalledWith("mixer.crossfader.center", {});
    expect(onClose).toHaveBeenCalled();
  });

  it("counts the matches, names a row in the hint bar by its title and key (never its id), and says a group once", async () => {
    const { input } = await mount("studio");
    const user = userEvent.setup();
    const foot = document.querySelector(".palette-foot")!;
    const total = Number(/(\d+) commands/.exec(foot.textContent ?? "")?.[1]);
    expect(total).toBeGreaterThan(100);
    await user.type(input, "rate");
    const options = screen.getAllByRole("option");
    expect(foot).toHaveTextContent(`${options.length} of ${total} commands`);
    expect(options[0]).toHaveTextContent("Rate");
    await user.clear(input);
    await user.type(input, "crossfader center");
    const crossfader = screen.getAllByRole("option")[0]!;
    expect(crossfader.dataset.hint).toBe("Crossfader to center · W");
    expect(screen.getAllByRole("option").every((option) => !/\b[a-z]+\.[a-z_.]+\b/.test(option.dataset.hint ?? ""))).toBe(true);
    await user.clear(input);
    await user.type(input, "new tag");
    const tag = screen.getAllByRole("option").find((option) => option.querySelector(".palette-label")?.textContent === "New tag")!;
    expect(tag.querySelector(".palette-meta")!.textContent).not.toMatch(/^(\w+) · \1$/);
  });

  it("asks a command's arguments inline and refuses what is missing", async () => {
    const { run, input } = await mount("studio");
    const user = userEvent.setup();
    await user.type(input, "beat jump b{Enter}");
    const form = screen.getByRole("form", { name: "Beat jump · Deck B" });
    expect(within(form).queryByRole("button", { name: "Deck A" })).toBeNull();
    // What is missing shows before Run is pressed, and Run does nothing until it is given.
    expect(within(form).getByRole("status")).toHaveTextContent("Beats is needed.");
    expect(within(form).getByRole("button", { name: "Run" })).toHaveAttribute("aria-disabled", "true");
    await user.click(within(form).getByRole("button", { name: "Run" }));
    expect(within(form).getByRole("status")).toHaveTextContent("Beats is needed.");
    expect(run).not.toHaveBeenCalled();
    await user.type(within(form).getByRole("spinbutton", { name: /Beats/ }), "4");
    expect(within(form).getByRole("button", { name: "Run" })).not.toHaveAttribute("aria-disabled");
    expect(within(form).getByRole("status")).toHaveTextContent("");
    await user.click(within(form).getByRole("button", { name: "Run" }));
    expect(run).toHaveBeenCalledWith("deck.beat_jump", { deck: 2, beats: 4 });
  });

  it("in Booth lists Booth commands only, and one that silences audible music runs after a hold", async () => {
    const { services, run, input } = await mount("booth");
    const user = userEvent.setup();
    await user.type(input, "beat grid");
    expect(screen.queryByRole("option", { name: /Shift beat grid/ })).toBeNull();
    await user.clear(input);
    services.studio.state.update((state) => ({ ...state, decks: { ...state.decks, 1: { ...state.decks[1], transport: { ...state.decks[1].transport, playing: true } } } }));
    await user.type(input, "stop all clips");
    const option = screen.getAllByRole("option")[0]!;
    expect(option).toHaveTextContent("Stop all clips");
    expect(option).toHaveTextContent("Hold");
    fireEvent.keyDown(input, { code: "Enter", key: "Enter" });
    fireEvent.keyUp(input, { code: "Enter", key: "Enter" });
    expect(run).not.toHaveBeenCalled();
    fireEvent.keyDown(input, { code: "Enter", key: "Enter" });
    await new Promise((resolve) => setTimeout(resolve, 900));
    expect(run).toHaveBeenCalledWith("grid.stop_all", {});
  });

  it("names the deck on every deck command and runs a deck's row on that deck", async () => {
    const { run, input } = await mount("booth");
    const user = userEvent.setup();
    await user.type(input, "sync on off");
    expect(screen.getAllByRole("option").slice(0, 2).map((option) => option.querySelector(".palette-label")?.textContent)).toEqual(["Sync on / off · Deck A", "Sync on / off · Deck B"]);
    expect(within(screen.getAllByRole("option")[1]!).getByText(".")).toBeInTheDocument();
    await user.keyboard("{ArrowDown}{Enter}");
    expect(run).toHaveBeenCalledWith("deck.sync.toggle", { deck: 2 });
  });

  it("is not modal: Escape and a click outside close it", async () => {
    const { onClose, input } = await mount("booth");
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.pointerDown(screen.getByRole("button", { name: "Outside" }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("closes when focus leaves it, so it never stays open over the desk", async () => {
    const { onClose, input } = await mount("studio");
    expect(input).toHaveFocus();
    await userEvent.setup().tab();
    expect(input).not.toHaveFocus();
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("stays open when focus moves from the search into a command's form", async () => {
    const { onClose, input } = await mount("studio");
    const user = userEvent.setup();
    await user.type(input, "beat jump b{Enter}");
    await waitFor(() => expect(within(screen.getByRole("form", { name: "Beat jump · Deck B" })).getByRole("spinbutton", { name: /Beats/ })).toHaveFocus());
    await new Promise((resolve) => setTimeout(resolve, 80));
    expect(onClose).not.toHaveBeenCalled();
  });

  it("gives focus back to the control that opened it when it closes", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    function Host() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setOpen(true)}>Open palette</button>
          {open ? <CommandPalette workspace="studio" recents={new PaletteRecents(services.documents)} onClose={() => setOpen(false)} /> : null}
        </>
      );
    }
    render(<StrictMode><ServicesProvider services={services}><Host /></ServicesProvider></StrictMode>);
    const trigger = screen.getByRole("button", { name: "Open palette" });
    const user = userEvent.setup();
    await user.click(trigger);
    const input = screen.getByRole("combobox", { name: "Search commands" });
    expect(input).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("combobox")).toBeNull();
    expect(trigger).toHaveFocus();
  });
});
