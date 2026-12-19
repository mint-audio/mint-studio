import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setControllerFor } from "../panels/set/setStore";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { CommandPalette } from "./CommandPalette";
import { HintProvider, ShellHints } from "./hints";
import { PaletteRecents } from "./paletteModel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function mount() {
  const services = testServices();
  disposers.push(services.dispose);
  services.studio.start();
  services.commands.start();
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  const onClose = vi.fn();
  const run = vi.spyOn(services.commands, "run");
  const hints = new ShellHints();
  render(
    <ServicesProvider services={services}>
      <HintProvider value={hints}>
        <CommandPalette workspace="studio" recents={new PaletteRecents(services.documents)} onClose={onClose} />
      </HintProvider>
    </ServicesProvider>,
  );
  return { services, onClose, run, hints, input: screen.getByRole("combobox", { name: "Search commands" }) };
}

describe("palette arguments from context", () => {
  it("opens the Export sheet for Prepare for rekordbox (club export) instead of asking for a scope", async () => {
    const { run, onClose, hints, input } = await mount();
    const user = userEvent.setup();
    await user.type(input, "prepare for rekordbox");
    await user.click(screen.getByRole("option", { name: /^Prepare for rekordbox/ }));
    expect(onClose).toHaveBeenCalled();
    expect(run).toHaveBeenCalledWith("view.panel.open", { panel: "export" });
    expect(hints.spoken.get()).toBeNull();
  });

  it("renders a set with the open set and a save picker, never a uid or a path box", async () => {
    const { services, run, input } = await mount();
    const user = userEvent.setup();
    await user.type(input, "render set{Enter}");
    const form = screen.getByRole("form", { name: "Render set" });
    expect(within(form).getByText("Set")).toBeInTheDocument();
    expect(within(form).getByText("Save or open a set in the Set panel first")).toBeInTheDocument();
    expect(within(form).queryByText(/uid/i)).toBeNull();
    expect(within(form).queryByRole("textbox")).toBeNull();
    await user.click(within(form).getByRole("button", { name: "Choose save as" }));
    expect(await within(form).findByText("/mock/save/set.wav")).toBeInTheDocument();
    await user.click(within(form).getByRole("button", { name: "Run" }));
    expect(within(form).getByRole("status")).toHaveTextContent("Save or open a set in the Set panel first.");
    expect(run).not.toHaveBeenCalledWith("export.set", expect.anything());

    const sets = setControllerFor(services).state;
    sets.update((state) => ({ ...state, name: "Friday warm-up", saved: { uid: "set-1", created_at: "2026-12-01T20:00:00Z" } }));
    expect(await within(form).findByText("The open set, “Friday warm-up”")).toBeInTheDocument();
    await user.click(within(form).getByRole("button", { name: "Run" }));
    expect(run).toHaveBeenCalledWith("export.set", { uid: "set-1", path: "/mock/save/set.wav" });
  });
});
