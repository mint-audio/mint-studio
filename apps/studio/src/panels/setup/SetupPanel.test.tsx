import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../../services";
import { HintProvider, ShellHints } from "../../shell/hints";
import { testServices } from "../../testServices";
import { SheetProvider } from "../../workspace/SheetHost";
import { setupFlowFor } from "./flow";
import { SetupPanel } from "./SetupPanel";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

function renderSetup(prepare?: (services: ReturnType<typeof testServices>) => void) {
  const services = testServices();
  services.studio.start();
  services.commands.start();
  disposers.push(() => { setupFlowFor(services).dispose(); services.dispose(); });
  prepare?.(services);
  const close = vi.fn();
  const hints = new ShellHints();
  render(
    <ServicesProvider services={services}>
      <HintProvider value={hints}><SheetProvider value={{ close }}><SetupPanel /></SheetProvider></HintProvider>
    </ServicesProvider>,
  );
  return { services, close, hints, user: userEvent.setup() };
}

describe("Setup", () => {
  it("shows five steps as tabs that arrow keys move between, starting at the audio output", async () => {
    const { user } = renderSetup();
    const tabs = within(screen.getByRole("tablist", { name: "Setup steps" })).getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent)).toEqual([
      expect.stringContaining("Output"), expect.stringContaining("Music"), expect.stringContaining("Stems"), expect.stringContaining("Analysis"), expect.stringContaining("Controller"),
    ]);
    expect(screen.getByRole("heading", { name: "1. Audio output" })).toBeInTheDocument();
    expect(await screen.findByText("Playing through")).toBeInTheDocument();
    tabs[0]!.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("heading", { name: "2. Music folders" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /Music/ })).toHaveFocus();
  });

  it("applies the chosen output from step 1 without a refusal", async () => {
    const { user } = renderSetup();
    await user.click(await screen.findByRole("button", { name: "Use this output" }));
    expect(await screen.findByRole("button", { name: "Use this output" })).toBeEnabled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    // The choice is confirmed in words, and the reported latency says why it is longer than the buffer.
    expect(await screen.findByText(/^Using .+: (shared|exclusive), \d+ frames\.$/)).toBeInTheDocument();
  });

  it("turns Local files on in place from the Music step, without leaving Setup", async () => {
    const { user, services } = renderSetup();
    await services.host.setPluginEnabled("org.mint.source.local-files", false);
    await user.click(screen.getByRole("tab", { name: /Music/ }));
    await user.click(await screen.findByRole("button", { name: "Turn on Local files" }));
    expect(await screen.findByRole("button", { name: "Choose a folder…" }, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "2. Music folders" })).toBeInTheDocument();
  });

  it("takes each chip from the real state: a folder shared elsewhere is Done, a Done mark with songs left to analyse is not", async () => {
    const { services } = renderSetup((all) => void all.documents.write("settings", "setup", JSON.stringify({ v: 1, marks: { analysis: "done" }, current: "output", dismissed: false })));
    const flow = setupFlowFor(services);
    await vi.waitFor(() => expect(flow.state.get().facts.unanalysed).not.toBeNull());
    act(() => flow.state.update((state) => ({ ...state, facts: { ...state.facts, songs: 40, unanalysed: 38 } })));
    await vi.waitFor(() => expect(screen.getByRole("tab", { name: /Analysis/ })).toHaveTextContent("38 to analyse"));
    expect(screen.getByRole("tab", { name: /Music/ })).toHaveTextContent("To do");
    await act(async () => { await services.host.grantFolder("org.mint.source.local-files"); });
    await vi.waitFor(() => expect(screen.getByRole("tab", { name: /Music/ })).toHaveTextContent("Done"));
  });

  it("marks the controller step Done as soon as a mapping is pinned", async () => {
    const { user } = renderSetup();
    await user.click(screen.getByRole("tab", { name: /Controller/ }));
    expect(screen.getByRole("tab", { name: /Controller/ })).toHaveTextContent("To do");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Mapping" }), "org.mint.mapping.generic-2ch");
    await vi.waitFor(() => expect(screen.getByRole("tab", { name: /Controller/ })).toHaveTextContent("Done"));
  });

  it("skips a step with a reason in its label, marks it Skipped and moves on", async () => {
    const { user } = renderSetup();
    await user.click(screen.getByRole("tab", { name: /Music/ }));
    await user.click(screen.getByRole("button", { name: "Skip for now" }));
    expect(screen.getByRole("tab", { name: /Music/ })).toHaveTextContent("Skipped");
    expect(screen.getByRole("heading", { name: "3. Stem model and runtime" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Skip: play without stems" })).toBeInTheDocument();
  });

  it("adds a music folder and shows the scan's progress, then its counts", async () => {
    const { user } = renderSetup();
    await user.click(screen.getByRole("tab", { name: /Music/ }));
    await user.click(await screen.findByRole("button", { name: "Choose a folder…" }));
    expect(await screen.findByRole("list", { name: "Local files folders" })).toHaveTextContent("Music");
    expect(await screen.findByText(/^Scanned \d+ files/, {}, { timeout: 4000 })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /Music/ })).toHaveTextContent("Done");
  });

  it("asks for consent before an unverified licence, then downloads everything with progress", async () => {
    const { user, services } = renderSetup((all) => all.mock.setup.setDemoState("not_installed"));
    await setupFlowFor(services).refreshProvision();
    await user.click(screen.getByRole("tab", { name: /Stems/ }));
    expect(await screen.findByText("Recommended")).toBeInTheDocument();
    const accept = screen.getByRole("button", { name: "Accept and download" });
    expect(accept).toBeDisabled();
    expect(screen.getByText(/not verified/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Download all/ }));
    const assets = screen.getByRole("list", { name: "What Setup installs" });
    expect(await within(assets).findAllByText("Installed", {}, { timeout: 4000 })).toHaveLength(3);
    await user.click(screen.getByRole("checkbox", { name: /accept it/ }));
    await user.click(accept);
    expect(await within(assets).findAllByText("Installed", {}, { timeout: 4000 })).toHaveLength(4);
    expect(screen.getByText("Everything is installed.")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /Stems/ })).toHaveTextContent("Done");
  });

  it("shows one download total, names the licence-gated model apart, and keeps Stems open until it is decided", async () => {
    const { user, services } = renderSetup((all) => all.mock.setup.setDemoState("not_installed"));
    await setupFlowFor(services).refreshProvision();
    await user.click(screen.getByRole("tab", { name: /Stems/ }));
    const total = await screen.findByText(/left to download/);
    expect(total).toHaveTextContent(/^\d+ MB left to download, apart from .+ \(\d+ MB\), which waits for your consent above\. Downloads resume where they stopped\.$/);
    expect(screen.getByRole("button", { name: "Download all" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Download all" }));
    const assets = screen.getByRole("list", { name: "What Setup installs" });
    expect(await within(assets).findAllByText("Installed", {}, { timeout: 4000 })).toHaveLength(3);
    expect(screen.queryByRole("button", { name: /Download/ })).not.toBeInTheDocument();
    expect(screen.getByText(/^.+ \(\d+ MB\) waits for your consent above\.$/)).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /Stems/ })).toHaveTextContent("Needs consent");
    await user.click(screen.getByRole("button", { name: "Decline" }));
    expect(screen.getByRole("tab", { name: /Stems/ })).toHaveTextContent("Done");
  });

  it("says which download failed and why, and Retry resumes it", async () => {
    const { user, services } = renderSetup((all) => all.mock.setup.setDemoState("not_installed"));
    await setupFlowFor(services).refreshProvision();
    services.mock.setup.failNextDownload();
    await user.click(screen.getByRole("tab", { name: /Stems/ }));
    const row = (await screen.findByText("HT-Demucs (4 stems)")).closest("li")!;
    await user.click(within(row).getByRole("button", { name: "Download" }));
    const alert = await within(row).findByRole("alert");
    expect(alert).toHaveTextContent(/^The download of HT-Demucs \(4 stems\) stopped at \d+%: the connection was reset\. Retry resumes it\./);
    expect(within(alert).getByText("source_unreachable")).not.toBeVisible();
    await user.click(within(alert).getByText("Details"));
    expect(within(alert).getByText("source_unreachable")).toBeVisible();
    expect(screen.getByRole("tab", { name: /Stems/ })).toHaveTextContent("Failed");
    await user.click(within(row).getByRole("button", { name: "Retry" }));
    expect(await within(row).findByText("Installed", {}, { timeout: 4000 })).toBeInTheDocument();
  });

  it("benchmarks once the model is in and names the fallback", async () => {
    const { user, services } = renderSetup((all) => all.mock.setup.setDemoState("not_installed"));
    const flow = setupFlowFor(services);
    await flow.refreshProvision();
    await user.click(screen.getByRole("tab", { name: /Stems/ }));
    expect(await screen.findByText("Measured after the stem model is installed")).toBeInTheDocument();
    const row = (await screen.findByText("HT-Demucs (4 stems)")).closest("li")!;
    await user.click(within(row).getByRole("button", { name: "Download" }));
    services.mock.setup.failNextBenchmark();
    await user.click(await screen.findByRole("button", { name: "Measure this machine" }, { timeout: 4000 }));
    expect(await screen.findByText(/This machine splits a 4-minute song in 17 s on/)).toBeInTheDocument();
    expect(screen.getByText(/CUDA was skipped \(provider_crashed\)/)).toBeInTheDocument();
    const results = screen.getByRole("table", { name: "Benchmark per accelerator" });
    expect(within(results).getByText(/crashed/)).toBeInTheDocument();
  });

  it("starts the library analysis from its step and reports what it did", async () => {
    const { user } = renderSetup();
    await user.click(screen.getByRole("tab", { name: /Analysis/ }));
    await user.click(screen.getByRole("button", { name: /^Analyse (new songs|\d+ songs?)$/ }));
    expect(await screen.findByText(/Every song is already analysed|Analysing \d+ songs|Analysed \d+ of \d+ songs/)).toBeInTheDocument();
  });

  it("shows how many songs need analysis before it starts, then the time left while it runs", async () => {
    const { user, services } = renderSetup();
    const flow = setupFlowFor(services);
    vi.spyOn(flow, "countUnanalysed").mockResolvedValue(121);
    await vi.waitFor(() => expect(flow.state.get().loaded).toBe(true));
    await user.click(screen.getByRole("tab", { name: /Analysis/ }));
    expect(await screen.findByText(/^121 songs need analysis · the time on this machine shows once the first songs are done$/)).toBeInTheDocument();
    act(() => flow.state.update((state) => ({
      ...state, analysis: { ...state.analysis, phase: "running", total: 121, done: 4, since: { at: performance.now() - 40_000, done: 0 } },
    })));
    expect(screen.getByText(/^4 of 121 done · about 20 min left$/)).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /Analysis/ })).toHaveTextContent("3%");
  });

  it("estimates a batch at the pace last measured on this machine", async () => {
    const { user, services } = renderSetup((all) => void all.documents.write("settings", "setup", JSON.stringify({ v: 1, marks: {}, current: "output", dismissed: false, seconds_per_song: 6 })));
    const flow = setupFlowFor(services);
    vi.spyOn(flow, "countUnanalysed").mockResolvedValue(121);
    await vi.waitFor(() => expect(flow.state.get().progress.secondsPerSong).toBe(6));
    await user.click(screen.getByRole("tab", { name: /Analysis/ }));
    expect(await screen.findByText(/^121 songs need analysis · about 12 min on this machine$/)).toBeInTheDocument();
  });

  it("shows a failed analysis batch as Failed on the stepper, with the code under Details", async () => {
    const { user, services } = renderSetup();
    const flow = setupFlowFor(services);
    await user.click(screen.getByRole("tab", { name: /Analysis/ }));
    act(() => flow.state.update((state) => ({ ...state, analysis: { ...state.analysis, phase: "failed", error: { code: "queue_closed", message: "The analysis queue is closed." } } })));
    expect(screen.getByRole("tab", { name: /Analysis/ })).toHaveTextContent("Failed");
    expect(screen.getByRole("alert")).toHaveTextContent(/Analysis: the batch could not startThe analysis queue is closed\.RetryDetails/);
  });

  it("Finish closes Setup from the last step even with steps left, says once what was skipped, and never goes back", async () => {
    const { user, services, close, hints } = renderSetup();
    const flow = setupFlowFor(services);
    await vi.waitFor(() => expect(flow.state.get().loaded).toBe(true));
    await user.click(screen.getByRole("tab", { name: /Controller/ }));
    await user.click(screen.getByRole("button", { name: "Finish" }));
    expect(close).toHaveBeenCalledTimes(1);
    expect(hints.spoken.get()?.text).toBe("Setup skipped Music and Analysis; reopen it from Settings");
    const { marks, dismissed } = flow.state.get().progress;
    expect(marks).toMatchObject({ output: "done", music: "skipped", analysis: "skipped", controller: "done" });
    expect(dismissed).toBe(true);
  });

  it("Finish leaves a running analysis unmarked, so its chip keeps its percent instead of reading Done", async () => {
    const { user, services } = renderSetup();
    const flow = setupFlowFor(services);
    await vi.waitFor(() => expect(flow.state.get().loaded).toBe(true));
    act(() => flow.state.update((state) => ({ ...state, analysis: { ...state.analysis, phase: "running", total: 100, done: 2, since: { at: performance.now(), done: 0 } } })));
    await user.click(screen.getByRole("tab", { name: /Controller/ }));
    expect(screen.getByRole("button", { name: "Close" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Finish" }));
    expect(flow.state.get().progress.marks.analysis).toBeUndefined();
    expect(screen.getByRole("tab", { name: /Analysis/ })).toHaveTextContent("2%");
  });

  it("closes with Finish later and remembers that first run should not open it again", async () => {
    const { user, services, close } = renderSetup();
    await user.click(screen.getByRole("button", { name: "Finish later" }));
    expect(close).toHaveBeenCalled();
    expect(setupFlowFor(services).state.get().progress.dismissed).toBe(true);
    await vi.waitFor(async () => expect(JSON.parse((await services.documents.read("settings", "setup")) ?? "{}").dismissed).toBe(true));
  });
});
