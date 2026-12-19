import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockBridges, type MockBridges } from "../../bridge";
import { AutomixError } from "../../bridge/host";
import type { Uid } from "../../bridge/library";
import { MockEngine } from "../../bridge/mockEngine";
import { ServicesProvider, type Services } from "../../services";
import { createServices } from "../../services.factory";
import { memoryDocuments } from "../../testServices";
import { ThemeController } from "../../theme/themeController";
import { ProfileController } from "../../workspace/profiles";
import { setupFlowFor } from "../setup/flow";
import { SetChip } from "./SetChip";
import { SetPanel } from "./SetPanel";
import { DRAFT_NAME, SetController, setControllerFor } from "./setStore";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

/** Services over the demo library (analysed tracks with stems), answering at once, with the set player driving the mock engine. */
function demoServices(): Services & { readonly mock: MockBridges } {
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

/** Analysed songs whose stems are not split yet. */
async function stemlessTracks(services: Services, count: number): Promise<Uid[]> {
  const page = await services.library.tracksQuery({
    limit: count, filter: { match: "all", rules: [{ field: "has_stems", op: "is", value: false }, { field: "analyzed", op: "is", value: true }, { field: "missing", op: "is", value: false }] },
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
    const follow = screen.getByRole("button", { name: "Follow" });
    expect(follow).toHaveAttribute("aria-pressed", "true");
    await user.click(follow);
    expect(follow).toHaveAttribute("aria-pressed", "false");
    const chips = screen.getAllByRole("button", { name: /Set: Fictional Friday/ });
    expect(chips[0]).toHaveTextContent(/next change in \d+ bars|waiting for the first song/);
    await user.click(chips[0]!);
    expect(within(screen.getAllByRole("region", { name: "Up next" })[0]!).getAllByRole("listitem")).toHaveLength(2);
    await user.click(screen.getByRole("button", { name: "Stop set" }));
    expect(await screen.findByRole("button", { name: "Play set" })).toBeInTheDocument();
  });

  it("marks the timeline with a refused play's error, disables Play and says why, until an edit", async () => {
    const services = demoServices();
    const message = "Silence before the third song.";
    show(services);
    const uids = await demoTracks(services, true, 3);
    await act(() => setControllerFor(services).addTracks(uids));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    const timeline = await screen.findByRole("group", { name: /Set timeline, 3 songs/ });
    const third = within(timeline).getByRole("button", { name: /^Song 3, / });
    const last = [...setControllerFor(services).arrangement!.songs].sort((a, b) => b.at_beat - a.at_beat)[0]!;
    vi.spyOn(services.host.automix, "apply").mockRejectedValueOnce(new AutomixError("no_fit", message, [{ code: "no_fit", severity: "error", message, ref: last.id }]));
    await user.click(screen.getByRole("button", { name: "Play set" }));
    expect(await within(timeline).findByRole("button", { name: /^Song 3, .*1 automix note: Silence before the third song\./ })).toBe(third);
    expect(screen.getByRole("button", { name: "Play set" })).toBeDisabled();
    expect(screen.getByText(/Can’t play: Silence before the third song\./)).toBeInTheDocument();
    third.focus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("button", { name: "Play set" })).toBeEnabled();
    expect(within(timeline).getByRole("button", { name: /^Song 3, / })).not.toHaveAccessibleName(/automix note/);
  });
  it("places songs without stems on their full mix, splits their stems counting them, then replans so they mix by stems", async () => {
    const services = demoServices();
    const split = vi.spyOn(services.commands, "run");
    show(services);
    const ready = await demoTracks(services, true, 2);
    const stemless = await stemlessTracks(services, 2);
    expect(stemless).toHaveLength(2);
    await act(() => setControllerFor(services).addTracks([...ready, ...stemless]));
    expect(screen.getByText(/4 of 4 songs can be placed\. 2 play their full mix \(cuts and fades only\) until their stems are split/)).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    await screen.findByRole("group", { name: /Set timeline, 4 songs/ });
    const notes = screen.getByRole("list", { name: "Automix notes" });
    expect(within(notes).getAllByText(/plays its full mix/)).toHaveLength(2);
    await user.click(screen.getByRole("button", { name: "Split stems of 2 songs" }));
    expect(await screen.findByRole("progressbar", { name: "Splitting stems" })).toBeInTheDocument();
    // The song splitting now says so on its own lineup row.
    expect(await within(screen.getByRole("list", { name: "Lineup" })).findByText("Splitting stems…")).toBeInTheDocument();
    await waitFor(() => expect(within(screen.getByRole("list", { name: "Revisions" })).getByRole("button", { current: true })).toHaveTextContent("Replanned"), { timeout: 4000 });
    expect(split.mock.calls.filter(([name]) => name === "stems.split").map(([, params]) => params)).toEqual(stemless.map((uid) => ({ tracks: [uid] })));
    expect(screen.queryByRole("progressbar", { name: "Splitting stems" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Split stems of/ })).not.toBeInTheDocument();
    expect(within(screen.getByRole("list", { name: "Revisions" })).getByRole("button", { current: true })).toHaveTextContent("Replanned");
  });

  it("names a failed split beside its action with a retry, and leaves the plan as it was", async () => {
    const services = demoServices();
    const run = services.commands.run.bind(services.commands);
    vi.spyOn(services.commands, "run").mockImplementation((name, params) =>
      name === "stems.split" ? Promise.resolve({ ok: false, error: { code: "failed", message: "The GPU ran out of memory." } } as Awaited<ReturnType<typeof run>>) : run(name, params));
    show(services);
    const lineup = [...(await demoTracks(services, true, 1)), ...(await stemlessTracks(services, 1))];
    await act(() => setControllerFor(services).addTracks(lineup));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Split stems of 1 song" }));
    const failed = await screen.findByRole("alert");
    expect(failed).toHaveTextContent("1 song could not be split");
    expect(failed).toHaveTextContent("The GPU ran out of memory.");
    expect(within(failed).getByRole("button", { name: "Retry" })).toBeInTheDocument();
    await user.click(within(failed).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByText("Ready to plan")).toBeInTheDocument();
  });

  it("says no stem model is installed and offers Setup's Stems step instead of a split that cannot succeed", async () => {
    const services = demoServices();
    services.mock.setup.setDemoState("not_installed");
    const run = vi.spyOn(services.commands, "run");
    show(services);
    const lineup = [...(await demoTracks(services, true, 1)), ...(await stemlessTracks(services, 1))];
    await act(() => setControllerFor(services).addTracks(lineup));
    expect(await screen.findByText("No stem model installed")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Split stems of/ })).not.toBeInTheDocument();
    expect(screen.getByText(/split, which needs a stem model/)).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Set up stems" }));
    expect(run).toHaveBeenCalledWith("view.panel.open", { panel: "setup" });
    expect(run.mock.calls.some(([name]) => name === "stems.split")).toBe(false);
    expect(setupFlowFor(services).state.get().progress.current).toBe("stems");
  });

  it("numbers the lineup as the planned set numbers its songs, and says how long each Time per song choice is", async () => {
    const services = demoServices();
    show(services);
    const lineup = [...(await demoTracks(services, true, 4)), ...(await stemlessTracks(services, 1))];
    await act(() => setControllerFor(services).addTracks(lineup));
    const rows = () => within(screen.getByRole("list", { name: "Lineup" })).getAllByRole("listitem");
    expect(rows().map((row) => row.querySelector(".set-lineup-index")!.textContent)).toEqual(["1", "2", "3", "4", "5"]);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    const timeline = await screen.findByRole("group", { name: /Set timeline, 5 songs/ });
    const { lineup: songs } = setControllerFor(services).state.get();
    for (const [at, row] of rows().entries()) {
      const number = row.querySelector(".set-lineup-index")!.textContent!;
      expect(within(timeline).getByRole("button", { name: new RegExp(`^Song ${number}, ${songs[at]!.title.replace(/[()]/g, ".")}`) })).toBeInTheDocument();
    }
    const tempos = songs.flatMap((song) => (song.bpm === null ? [] : [song.bpm]));
    const bpm = Math.round(tempos.reduce((sum, one) => sum + one, 0) / tempos.length);
    expect(screen.getByText(new RegExp(`^Up to 24 bars of each song between changes \\(up to \\d+ s at ${bpm} BPM\\)$`))).toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: "Short" }));
    expect(screen.getByText(new RegExp(`^About 8 bars of each song between changes \\(about \\d+ s at ${bpm} BPM\\)$`))).toBeInTheDocument();
  });

  it("finds songs with the library's field prefixes, and names the add button as its help does", async () => {
    const services = demoServices();
    show(services);
    expect(screen.getByRole("button", { name: "Add selected" })).toBeDisabled();
    expect(screen.getByText(/add them with Add selected\./)).toBeInTheDocument();
    const user = userEvent.setup();
    const box = screen.getByRole("searchbox", { name: "Find songs to add" });
    await user.type(box, "bpm:120-130");
    const results = await screen.findByRole("list", { name: "Search results" });
    const tempos = within(results).getAllByRole("listitem").map((item) => Number(item.querySelector(".set-result-bpm")!.textContent));
    expect(tempos.length).toBeGreaterThan(0);
    for (const bpm of tempos) expect(bpm).toBeGreaterThanOrEqual(120), expect(bpm).toBeLessThanOrEqual(130);
    await user.clear(box);
    await user.type(box, "bpm:fast");
    expect(await screen.findByText(/^bpm: needs a number/)).toBeInTheDocument();
  });

  it("sets a change's length and start bar from the inspector as locked edits, and names songs by title in the scenes row", async () => {
    const services = demoServices();
    show(services);
    const uids = await demoTracks(services, true, 3);
    await act(() => setControllerFor(services).addTracks(uids));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: /Plan the set/ }));
    const timeline = await screen.findByRole("group", { name: /Set timeline, 3 songs/ });
    const arrangement = setControllerFor(services).arrangement!;
    const first = [...arrangement.songs].sort((a, b) => a.at_beat - b.at_beat)[0]!;
    const title = setControllerFor(services).state.get().lineup.find((one) => one.track_id === first.track.track_id)!.title;
    expect(within(timeline).getByText(title, { selector: ".tl-scene" })).toBeInTheDocument();

    await user.click(within(timeline).getAllByRole("button", { name: /^(Swap|Tease|Drop|Fade|Cut) into / })[0]!);
    const inspector = screen.getByRole("region", { name: "Selected change" });
    const length = within(inspector).getByRole("group", { name: "Length of the change" });
    const before = within(length).getByRole("status").textContent;
    const longer = within(length).getByRole("button", { name: /^Longer/ });
    const shorter = within(length).getByRole("button", { name: /^Shorter/ });
    const step = longer.hasAttribute("disabled") ? shorter : longer;
    expect(step).toBeEnabled();
    const bars = /(\d+) bars?$/.exec(step.getAttribute("aria-label")!)![1];
    await user.click(step);
    expect(within(length).getByRole("status")).toHaveTextContent(`${bars} ${bars === "1" ? "bar" : "bars"}`);
    expect(within(length).getByRole("status").textContent).not.toBe(before);
    const revisions = screen.getByRole("list", { name: "Revisions" });
    expect(within(revisions).getByRole("button", { current: true })).toHaveTextContent(new RegExp(`${bars} bars? long`));
    expect(within(timeline).getAllByRole("button", { name: /^(Swap|Tease|Drop|Fade) into .*locked/ })).toHaveLength(1);

    const start = within(inspector).getByRole("group", { name: "Start of the change" });
    const bar = Number(/bar (\d+)/.exec(within(start).getByRole("status").textContent!)![1]);
    const earlier = within(start).getByRole("button", { name: "Start one bar earlier" });
    const later = within(start).getByRole("button", { name: "Start one bar later" });
    const nudge = later.hasAttribute("disabled") ? earlier : later;
    await user.click(nudge);
    expect(within(start).getByRole("status")).toHaveTextContent(`bar ${nudge === later ? bar + 1 : bar - 1}`);
    expect(within(revisions).getByRole("button", { current: true })).toHaveTextContent(/1 bar (later|earlier)/);
  });

  it("keeps the unsaved set for next launch: lineup, name and the planned arrangement come back", async () => {
    const services = demoServices();
    const first = setControllerFor(services);
    const uids = await demoTracks(services, true, 3);
    await act(() => first.addTracks(uids));
    first.setName("Friday warm-up");
    await act(() => first.plan("fresh"));
    const planned = first.arrangement!;
    expect(planned.songs.length).toBeGreaterThan(0);
    await waitFor(async () => expect(JSON.parse((await services.documents.read("settings", DRAFT_NAME))!)).toMatchObject({ name: "Friday warm-up", lineup: uids, dirty: true }));
    first.dispose();

    const next = new SetController(services);
    disposers.push(() => next.dispose());
    await waitFor(() => expect(next.state.get().lineup.map((song) => song.uid)).toEqual(uids));
    expect(next.state.get()).toMatchObject({ name: "Friday warm-up", saved: null, dirty: true, current: 0 });
    expect(next.arrangement).toEqual(planned);
    expect(next.state.get().revisions[0]!.label).toBe("Kept from last time");
  });

  it("does not let last launch's set replace a lineup already started", async () => {
    const services = demoServices();
    const [kept, fresh] = await demoTracks(services, true, 2);
    await services.documents.write("settings", DRAFT_NAME, JSON.stringify({ v: 1, lineup: [kept], options: {}, seed: 7, name: "Old", saved: null, dirty: true, arrangement: null }));
    const controller = new SetController(services);
    disposers.push(() => controller.dispose());
    await act(() => controller.addTracks([fresh!]));
    await waitFor(async () => expect(JSON.parse((await services.documents.read("settings", DRAFT_NAME))!)).toMatchObject({ lineup: [fresh], name: "" }));
    expect(controller.state.get().lineup.map((song) => song.uid)).toEqual([fresh]);
  });
});
