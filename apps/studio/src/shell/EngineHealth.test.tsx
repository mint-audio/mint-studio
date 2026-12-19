import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { EngineHealth } from "./EngineHealth";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function mount() {
  const services = testServices();
  disposers.push(services.dispose);
  services.studio.start();
  render(<ServicesProvider services={services}><EngineHealth /></ServicesProvider>);
  await waitFor(() => expect(services.studio.state.get().connection).toBe("connected"));
  return services;
}

describe("EngineHealth", () => {
  it("counts dropouts against an open output", async () => {
    const services = await mount();
    act(() => services.studio.state.update((state) => ({ ...state, outputAvailable: true, xruns: 3 })));
    const health = screen.getByRole("status", { name: "Audio engine: Audio OK, 3 dropouts" });
    expect(health).toHaveAttribute("data-state", "warning");
    expect(health).toHaveTextContent("3 dropouts");
  });

  it("shows no dropout badge with no output device, where nothing can be heard to drop out", async () => {
    const services = await mount();
    act(() => services.studio.state.update((state) => ({ ...state, outputAvailable: false, xruns: 164 })));
    const health = screen.getByRole("status", { name: "Audio engine: No output" });
    expect(health).toHaveAttribute("data-state", "unavailable");
    expect(health).not.toHaveTextContent(/dropout/);
    expect(health.dataset.hint).toBe("Audio engine: No output");
  });
});
