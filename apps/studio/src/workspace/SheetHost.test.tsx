import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { setupFlowFor } from "../panels/setup/flow";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { Workspace } from "./Workspace";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function mount(prepare?: (services: ReturnType<typeof testServices>) => void) {
  const services = testServices();
  disposers.push(() => { setupFlowFor(services).dispose(); services.dispose(); });
  prepare?.(services);
  await services.profiles.init();
  services.studio.start();
  services.commands.start();
  render(<ServicesProvider services={services}><Workspace /></ServicesProvider>);
  await screen.findAllByRole("region", { name: "Mixer" });
  return { services, user: userEvent.setup() };
}

describe("Studio sheets", () => {
  it("opens Setup by itself on first run when no stem model is installed", async () => {
    await mount((services) => services.mock.setup.setDemoState("not_installed"));
    expect(await screen.findByRole("dialog", { name: "Setup" }, { timeout: 4000 })).toBeInTheDocument();
    expect(screen.getByRole("tablist", { name: "Setup steps" })).toBeInTheDocument();
  });

  it("does not open Setup when everything is installed and an output plays", async () => {
    const { services } = await mount();
    await waitFor(() => expect(setupFlowFor(services).state.get().provision.status.kind).toBe("ready"));
    await waitFor(() => expect(services.studio.state.get().output).not.toBeNull());
    expect(screen.queryByRole("dialog", { name: "Setup" })).toBeNull();
  });

  it("toggles Settings from the gear, closes it with Esc and returns focus to the gear", async () => {
    const { user } = await mount();
    const gear = screen.getByRole("button", { name: "Settings" });
    await user.click(gear);
    const sheet = await screen.findByRole("dialog", { name: "Settings" });
    await waitFor(() => expect(sheet.contains(document.activeElement)).toBe(true));
    expect(screen.getByRole("main", { hidden: true })).toHaveAttribute("inert");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Settings" })).toBeNull();
    expect(gear).toHaveFocus();
    expect(screen.getByRole("main")).not.toHaveAttribute("inert");
    await user.click(gear);
    expect(await screen.findByRole("dialog", { name: "Settings" })).toBeInTheDocument();
    await user.click(gear);
    expect(screen.queryByRole("dialog", { name: "Settings" })).toBeNull();
  });

  it("replaces Settings with Setup from 'Run Setup again', and its close button returns focus to the gear", async () => {
    const { user } = await mount();
    const gear = screen.getByRole("button", { name: "Settings" });
    await user.click(gear);
    await user.click(await screen.findByRole("button", { name: "Run Setup again…" }));
    expect(await screen.findByRole("dialog", { name: "Setup" })).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "Settings" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Close Setup" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(gear).toHaveFocus();
  });
});
