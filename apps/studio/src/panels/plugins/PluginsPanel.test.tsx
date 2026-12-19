import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { setupFlowFor } from "../setup/flow";
import { PluginsPanel } from "./PluginsPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; vi.restoreAllMocks(); });

function setup() {
  const services = testServices();
  disposers.push(services.dispose);
  services.commands.start();
  render(<ServicesProvider services={services}><PluginsPanel /></ServicesProvider>);
  return services;
}

const card = (name: string) => screen.getByRole("listitem", { name: new RegExp(`^${name}`) });

describe("plugins panel", () => {
  it("groups plugins by what they provide, with state in words and a retry for the failed one", async () => {
    setup();
    expect(await screen.findByRole("heading", { name: "Song sources" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Effects" })).toBeInTheDocument();
    const failed = card("Example effects pack");
    expect(within(failed).getByText("Failed")).toBeInTheDocument();
    expect(within(failed).getByRole("alert")).toHaveTextContent("exited with code 1");
    expect(within(failed).getByRole("button", { name: "Retry Example effects pack" })).toBeInTheDocument();
    // Nothing in the window applies a theme plugin yet: it says so and how to use the theme instead, rather than "enable it to use a theme".
    expect(within(card("Night theme")).getByText(/does not use theme plugins yet.*import its theme file/)).toBeInTheDocument();
    expect(within(card("Night theme")).queryByText(/enable it to use a theme/)).not.toBeInTheDocument();
  });

  it("shows a scan that ran before the sheet opened, as Settings does, instead of saying none ran", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    services.commands.start();
    const flow = setupFlowFor(services);
    disposers.push(() => flow.dispose());
    await services.host.grantFolder("org.mint.source.local-files");
    await flow.scan("org.mint.source.local-files");
    await waitFor(() => expect(flow.state.get().scans["org.mint.source.local-files"]?.event.state).toBe("done"), { timeout: 4000 });
    render(<ServicesProvider services={services}><PluginsPanel /></ServicesProvider>);
    const index = await screen.findByRole("region", { name: "Library index for Local files" });
    expect(within(index).getByText(/^Scanned at /)).toBeInTheDocument();
    expect(within(index).queryByText(/No scan has run/)).not.toBeInTheDocument();
  });

  it("shows the revision 1 capabilities in words", async () => {
    setup();
    const local = await screen.findByRole("listitem", { name: /^Local files/ });
    const caps = within(local).getByRole("list", { name: "What Local files can do" });
    expect(within(caps).getByText("Library index")).toBeInTheDocument();
    expect(within(caps).getByText("Finds files")).toBeInTheDocument();
    expect(within(card("Mint")).queryByText("Library index")).not.toBeInTheDocument();
  });

  it("shares a folder with a source and stops sharing it", async () => {
    setup();
    const local = await screen.findByRole("listitem", { name: /^Local files/ });
    expect(within(local).getByText("No folder is shared with Local files yet.")).toBeInTheDocument();
    fireEvent.click(within(local).getByRole("button", { name: "Share a folder with Local files…" }));
    const stop = await within(card("Local files")).findByRole("button", { name: /^Stop sharing / });
    fireEvent.click(stop);
    await waitFor(() => expect(within(card("Local files")).queryByRole("button", { name: /^Stop sharing / })).not.toBeInTheDocument());
  });

  it("scans an index source and reports progress and the result from library.job", async () => {
    const services = setup();
    const local = await screen.findByRole("listitem", { name: /^Local files/ });
    const states: string[] = [];
    disposers.push(services.library.subscribe((event) => { if (event.type === "library.job") states.push(event.state); }));
    fireEvent.click(within(local).getByRole("button", { name: "Scan now Local files" }));
    await waitFor(() => expect(within(card("Local files")).getByText(/^Scanned at .* seen/)).toBeInTheDocument(), { timeout: 4000 });
    expect(states).toContain("running");
    expect(within(card("Local files")).getByRole("button", { name: "Scan again Local files" })).toBeInTheDocument();
  });

  it("shows a refused scan as failed with its code, and the listing failure as failed with Retry", async () => {
    const services = testServices();
    disposers.push(services.dispose);
    services.commands.start();
    // The window's Setup flow (made at start) reads the plugins too: made first, its read is not the sheet's.
    disposers.push(() => setupFlowFor(services).dispose());
    const list = vi.spyOn(services.host, "listPlugins").mockRejectedValueOnce(new Error("plugin host crashed"));
    render(<ServicesProvider services={services}><PluginsPanel /></ServicesProvider>);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Plugin host could not list the plugins");
    expect(alert).toHaveTextContent("plugin host crashed");
    fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    const local = await screen.findByRole("listitem", { name: /^Local files/ });
    expect(list.mock.calls.length).toBeGreaterThanOrEqual(2);
    vi.spyOn(services.commands, "run").mockResolvedValueOnce({ ok: false, error: { code: "failed", domain: "library", domain_code: "busy", message: "A scan of this source is already running." } });
    await act(async () => { fireEvent.click(within(local).getByRole("button", { name: "Scan now Local files" })); });
    expect(await within(card("Local files")).findByRole("alert")).toHaveTextContent("Scan failed (busy): A scan of this source is already running.");
    expect(within(card("Local files")).getByRole("button", { name: "Retry scan Local files" })).toBeInTheDocument();
  });

  it("disables and enables a plugin", async () => {
    setup();
    const mint = await screen.findByRole("listitem", { name: /^Mint/ });
    fireEvent.click(within(mint).getByRole("button", { name: "Disable Mint" }));
    await waitFor(() => expect(within(card("Mint")).getByText("Disabled")).toBeInTheDocument());
    fireEvent.click(within(card("Mint")).getByRole("button", { name: "Enable Mint" }));
    await waitFor(() => expect(within(card("Mint")).getByText("Ready")).toBeInTheDocument(), { timeout: 3000 });
  });
});
