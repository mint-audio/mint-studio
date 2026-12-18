import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockBridges } from "../../bridge";
import { AutomixError } from "../../bridge/host";
import type { Uid } from "../../bridge/library";
import { MockEngine } from "../../bridge/mockEngine";
import { ServicesProvider, type Services } from "../../services";
import { createServices } from "../../services.factory";
import { memoryDocuments } from "../../testServices";
import { ThemeController } from "../../theme/themeController";
import { ProfileController } from "../../workspace/profiles";
import { SetChip } from "./SetChip";
import { SetPanel } from "./SetPanel";
import { setControllerFor } from "./setStore";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

/** Services over the demo library (analysed tracks with stems), answering at once, with the set player driving the mock engine. */
function demoServices(): Services {
  const engine = new MockEngine({ connectMs: 0, loadMs: 0, primeMs: 0 });
  const bridges = createMockBridges({ latencyMs: 0, engine, demo: true });
  const documents = memoryDocuments();
  const theme = new ThemeController(documents, document.documentElement, { matches: false, addEventListener: () => undefined, removeEventListener: () => undefined });
  const services = { ...createServices({ bridges, documents, theme, profiles: new ProfileController(documents) }), mock: bridges.mock };
  services.commands.start();
  services.studio.start();
  disposers.push(() => {
    setControllerFor(services).dispose();
    services.commands.stop();
    services.studio.stop();
    engine.dispose();
  });
  return services;
}

async function demoTracks(services: Services, analysed: boolean, count: number): Promise<Uid[]> {
  const page = await services.library.tracksQuery({
    limit: count, filter: { match: "all", rules: [{ field: "has_stems", op: "is", value: analysed }, { field: "analyzed", op: "is", value: analysed }, { field: "missing", op: "is", value: false }] },
  });
  return page.tracks.map((track) => track.uid);
}

const show = (services: Services) => render(<ServicesProvider services={services}><SetPanel /><SetChip /></ServicesProvider>);

describe("Set panel", () => {
  it("starts empty, then adds songs found in the library to the lineup", async () => {
    const services = demoServices();
    show(services);
    expect(screen.getByText("Add songs to start")).toBeInTheDocument();
    const [uid] = await demoTracks(services, true, 1);
    const { tracks } = await services.library.tracksGet([uid!]);
    const title = tracks[0]!.meta.title;
    const user = userEvent.setup();
    await user.type(screen.getByRole("searchbox", { name: "Find songs to add" }), title.replace(/\s*\(.*$/, ""));
    await user.click(await screen.findByRole("button", { name: `Add ${title} to the lineup` }));
    expect(within(await screen.findByRole("list", { name: "Lineup" })).getByText(title)).toBeInTheDocument();
    expect(screen.getByText("Ready to plan")).toBeInTheDocument();
  });

  it("says why nothing can be placed when no song is analysed, and offers analysis", async () => {
    const services = demoServices();
    show(services);
    const uids = await demoTracks(services, false, 2);
    await act(() => setControllerFor(services).addTracks(uids));
    expect(screen.getByText("No song in the lineup can be placed yet")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Analyse 2 songs" })).toBeInTheDocument();
    expect(screen.getAllByText("Not analysed")).toHaveLength(2);
  });

  it("shows a refused plan as failed with the automix code and a retry", async () => {
    const services = demoServices();
    vi.spyOn(services.host.automix, "plan").mockRejectedValueOnce(new AutomixError("no_fit", "Nothing fits between the locked songs.", []));
    show(services);
    const uids = await demoTracks(services, true, 3);
    await act(() => setControllerFor(services).addTracks(uids));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    const failed = await screen.findByRole("alert");
    expect(failed).toHaveTextContent("Automix could not plan the set");
    expect(failed).toHaveTextContent("no_fit");
    await user.click(within(failed).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("group", { name: /Set timeline, 3 songs/ })).toBeInTheDocument();
  });

  it("plans a timeline; moving a song by keyboard locks it as a new revision that Undo takes back", async () => {
    const services = demoServices();
    show(services);
    const uids = await demoTracks(services, true, 4);
    await act(() => setControllerFor(services).addTracks(uids));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    const timeline = await screen.findByRole("group", { name: /Set timeline, 4 songs/ });
    expect(within(timeline).getAllByRole("button", { name: /^(Swap|Tease|Drop|Fade|Cut) into / }).length).toBe(3);
    const second = within(timeline).getByRole("button", { name: /^Song 2, / });
    expect(second).not.toHaveAccessibleName(/locked/);
    second.focus();
    await user.keyboard("{ArrowRight}");
    expect(within(timeline).getByRole("button", { name: /^Song 2, .*locked/ })).toBeInTheDocument();
    const revisions = screen.getByRole("list", { name: "Revisions" });
    expect(within(revisions).getAllByRole("button")).toHaveLength(2);
    expect(within(revisions).getByRole("button", { current: true })).toHaveTextContent(/Moved .* 1 bar later/);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(within(revisions).getByRole("button", { current: true })).toHaveTextContent("Planned");
    expect(within(timeline).getByRole("button", { name: /^Song 2, / })).not.toHaveAccessibleName(/locked/);
  });

  it("locks a change (pinning its songs), previews it on cue, and keeps locks through Another take", async () => {
    const services = demoServices();
    const preview = vi.spyOn(services.suggest, "preview");
    show(services);
    const uids = await demoTracks(services, true, 4);
    await act(() => setControllerFor(services).addTracks(uids));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    const timeline = await screen.findByRole("group", { name: /Set timeline/ });
    const [lock] = within(timeline).getAllByRole("button", { name: /^Lock the .* into / });
    await user.click(lock!);
    expect(within(timeline).getAllByRole("button", { name: /^Lock the .* into / })[0]).toHaveAttribute("aria-pressed", "true");
    const locked = within(timeline).getAllByRole("button", { name: /^Song \d, .*locked/ }).map((one) => one.getAttribute("aria-label"));
    expect(locked).toHaveLength(2);
    await user.click(within(timeline).getAllByRole("button", { name: /^(Swap|Tease|Drop|Fade|Cut) into / })[0]!);
    await user.click(screen.getByRole("button", { name: "Preview on cue" }));
    expect(await screen.findByRole("button", { name: "Stop preview" })).toBeInTheDocument();
    expect(preview).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Another take" }));
    await within(screen.getByRole("list", { name: "Revisions" })).findByText("Another take");
    const kept = within(screen.getByRole("group", { name: /Set timeline/ })).getAllByRole("button", { name: /^Song \d, .*locked/ }).map((one) => one.getAttribute("aria-label"));
    expect(kept).toEqual(locked);
  });

  it("saves the set by name, lists it under Sets, and plays it with the set chip counting down", async () => {
    const services = demoServices();
    show(services);
    const uids = await demoTracks(services, true, 3);
    await act(() => setControllerFor(services).addTracks(uids));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    await screen.findByRole("group", { name: /Set timeline/ });
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    await user.type(screen.getByRole("textbox", { name: "Set name" }), "Fictional Friday");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("button", { name: "Saved" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Sets", expanded: false }));
    expect(await within(screen.getByRole("region", { name: "Saved sets" })).findByRole("button", { name: /^Fictional Friday/ })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Play set" }));
    expect(await screen.findByRole("button", { name: "Stop set" })).toBeInTheDocument();
    const chips = screen.getAllByRole("button", { name: /Set: Fictional Friday/ });
    expect(chips[0]).toHaveTextContent(/next change in \d+ bars|waiting for the first song/);
    await user.click(chips[0]!);
    expect(within(screen.getAllByRole("region", { name: "Up next" })[0]!).getAllByRole("listitem")).toHaveLength(2);
    await user.click(screen.getByRole("button", { name: "Stop set" }));
    expect(await screen.findByRole("button", { name: "Play set" })).toBeInTheDocument();
  });
});
