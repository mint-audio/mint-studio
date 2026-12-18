import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LibraryError, type HistorySession, type Uid } from "../../bridge/library";
import { ServicesProvider } from "../../services";
import { testServices } from "../../testServices";
import { HistoryPanel } from "./HistoryPanel";
import { sessionAsCsv, sessionAsText, visiblePlays } from "./historyText";

let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function setup() {
  const services = testServices();
  services.commands.start();
  disposers.push(services.dispose);
  const ensure = (id: string, title: string, artist: string) => services.library.tracksEnsure({ plugin_id: "org.mint.source.local-files", track: { id, title, artist } });
  const one = await ensure("a", "Night Drive", "Fictional Artist");
  const two = await ensure("b", "Morning, \"Light\"", "Other Person");
  const three = await ensure("c", "Short Skip", "Fictional Artist");
  return { services, tracks: [one.uid, two.uid, three.uid] as const };
}

async function record(services: Awaited<ReturnType<typeof setup>>["services"], plays: readonly { track: Uid; deck: 1 | 2 | 3 | 4; at: string; ms: number }[]) {
  for (const play of plays) await services.library.historyRecordPlay({ track: play.track, deck: play.deck, started_at: play.at, played_ms: play.ms, ended: true });
}

describe("History panel", () => {
  it("says there are no plays yet when the library has no sessions", async () => {
    const { services } = await setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    expect(screen.getByRole("status", { name: "Loading the history" })).toBeInTheDocument();
    expect(await screen.findByText("No plays yet")).toBeInTheDocument();
  });

  it("lists a session's plays with time, deck and played time, and hides uncounted plays behind a toggle", async () => {
    const { services, tracks } = await setup();
    await record(services, [
      { track: tracks[0], deck: 1, at: "2026-12-12T22:01:00.000Z", ms: 245_000 },
      { track: tracks[2], deck: 2, at: "2026-12-12T22:05:00.000Z", ms: 9_000 },
      { track: tracks[1], deck: 2, at: "2026-12-12T22:06:00.000Z", ms: 301_000 },
    ]);
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    const table = await screen.findByRole("table");
    expect(within(table).getByText("Night Drive")).toBeInTheDocument();
    expect(within(table).getByText("4:05")).toBeInTheDocument();
    expect(within(table).getByLabelText("Deck A")).toBeInTheDocument();
    expect(within(table).queryByText("Short Skip")).not.toBeInTheDocument();
    await user.click(screen.getByRole("checkbox", { name: /Show uncounted \(1\)/ }));
    expect(within(screen.getByRole("table")).getByText("Short Skip")).toBeInTheDocument();
    expect(within(screen.getByRole("table")).getByText("Not counted")).toBeInTheDocument();
  });

  it("searches plays by title or artist and offers to clear a search with no match", async () => {
    const { services, tracks } = await setup();
    await record(services, [
      { track: tracks[0], deck: 1, at: "2026-12-12T22:01:00.000Z", ms: 245_000 },
      { track: tracks[1], deck: 2, at: "2026-12-12T22:06:00.000Z", ms: 301_000 },
    ]);
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    await screen.findByRole("table");
    const search = screen.getByRole("searchbox", { name: "Search plays" });
    await user.type(search, "other");
    expect(within(screen.getByRole("table")).queryByText("Night Drive")).not.toBeInTheDocument();
    expect(within(screen.getByRole("table")).getByText(/Morning/)).toBeInTheDocument();
    await user.clear(search);
    await user.type(search, "zzz");
    expect(screen.getByText("No matching plays")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Clear search" }));
    expect(await screen.findByRole("table")).toBeInTheDocument();
  });

  it("updates live when a play is recorded, and makes a crate from the session", async () => {
    const { services, tracks } = await setup();
    await record(services, [{ track: tracks[0], deck: 1, at: "2026-12-12T22:01:00.000Z", ms: 245_000 }]);
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    await screen.findByRole("table");
    await record(services, [{ track: tracks[1], deck: 2, at: "2026-12-12T22:06:00.000Z", ms: 301_000 }]);
    expect(await within(screen.getByRole("table")).findByText(/Morning/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Make crate/ }));
    expect(await screen.findByText(/Made crate “Session .*” with 2 tracks\./)).toBeInTheDocument();
    const tree = await services.library.cratesTree();
    const crate = tree.nodes.find((node) => node.name.startsWith("Session "));
    expect(crate?.kind).toBe("crate");
    const page = await services.library.tracksQuery({ scope: { crate: crate!.uid }, limit: 10 });
    expect(page.tracks.map((track) => track.uid)).toEqual([tracks[0], tracks[1]]);
  });

  it("copies the session as text and as CSV", async () => {
    const { services, tracks } = await setup();
    await record(services, [{ track: tracks[1], deck: 2, at: "2026-12-12T22:06:00.000Z", ms: 301_000 }]);
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    await screen.findByRole("table");
    await user.click(screen.getByRole("button", { name: "Copy CSV" }));
    expect(await screen.findByText("Copied 1 play as CSV.")).toBeInTheDocument();
    const csv = await navigator.clipboard.readText();
    expect(csv.split("\r\n")[1]).toBe('1,2026-12-12T22:06:00.000Z,B,Other Person,"Morning, ""Light""",301,true');
    await user.click(screen.getByRole("button", { name: "Copy text" }));
    expect(await navigator.clipboard.readText()).toMatch(/1\. \d\d:\d\d {2}B {2}Other Person – Morning, "Light" {2}\(5:01\)/);
  });

  it("renames, ends and deletes a session with an inline confirmation", async () => {
    const { services, tracks } = await setup();
    await record(services, [{ track: tracks[0], deck: 1, at: "2026-12-12T22:01:00.000Z", ms: 245_000 }]);
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    await screen.findByRole("table");

    await user.click(screen.getByRole("button", { name: "Rename" }));
    const name = screen.getByRole("textbox", { name: "Session name" });
    await user.type(name, "Warehouse warm-up{Enter}");
    expect(await screen.findByRole("heading", { name: "Warehouse warm-up" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /Warehouse warm-up/ })).toHaveAttribute("aria-selected", "true");

    await user.click(screen.getByRole("button", { name: "End session" }));
    expect(await screen.findByText("Ended")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Delete…" }));
    const confirm = screen.getByRole("group", { name: "Confirm delete" });
    expect(within(confirm).getByRole("button", { name: "Keep it" })).toHaveFocus();
    await user.click(within(confirm).getByRole("button", { name: "Delete session" }));
    expect(await screen.findByText("No plays yet")).toBeInTheDocument();
  });

  it("moves between sessions with the arrow keys", async () => {
    const { services, tracks } = await setup();
    await record(services, [{ track: tracks[0], deck: 1, at: "2026-12-11T22:01:00.000Z", ms: 245_000 }]);
    await services.library.historyEndSession();
    await record(services, [{ track: tracks[1], deck: 2, at: "2026-12-12T22:06:00.000Z", ms: 301_000 }]);
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    await screen.findByRole("table");
    const options = screen.getAllByRole("option");
    expect(options).toHaveLength(2);
    expect(options[0]).toHaveAttribute("aria-selected", "true");
    options[0]!.focus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getAllByRole("option")[1]).toHaveAttribute("aria-selected", "true");
    expect(screen.getAllByRole("option")[1]).toHaveFocus();
    expect(await within(screen.getByRole("table")).findByText("Night Drive")).toBeInTheDocument();
  });

  it("turns writes off and says why when the library is read-only", async () => {
    const { services, tracks } = await setup();
    await record(services, [{ track: tracks[0], deck: 1, at: "2026-12-12T22:01:00.000Z", ms: 245_000 }]);
    vi.spyOn(services.library, "historyRename").mockRejectedValue(new LibraryError("read_only", "Another instance holds the library."));
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    await screen.findByRole("table");
    await user.click(screen.getByRole("button", { name: "Rename" }));
    await user.type(screen.getByRole("textbox", { name: "Session name" }), "X{Enter}");
    expect(await screen.findByText("History is read-only")).toBeInTheDocument();
    expect(screen.getByText(/Library: read_only/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Rename" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Delete…" })).toBeDisabled();
  });

  it("shows a failed history read by its library code, with Retry", async () => {
    const { services } = await setup();
    const read = vi.spyOn(services.library, "historySessions").mockRejectedValueOnce(new LibraryError("corrupt", "The database is damaged."));
    const user = userEvent.setup();
    render(<ServicesProvider services={services}><HistoryPanel /></ServicesProvider>);
    expect(await screen.findByRole("alert")).toHaveTextContent("Library: corrupt");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("No plays yet")).toBeInTheDocument();
    expect(read).toHaveBeenCalledTimes(2);
  });
});

describe("history text", () => {
  const session: HistorySession = {
    uid: "01JFAKE0000000000000000001", name: "", started_at: "2026-12-12T22:00:00.000Z", ended_at: null,
    plays: [
      { uid: "01JFAKE0000000000000000002", track: "01JFAKE0000000000000000009", deck: 3, started_at: "2026-12-12T22:00:00.000Z", played_ms: 3_900_000, counted: true },
    ],
  };

  it("names a removed track and keeps it out of nothing", () => {
    const rows = visiblePlays(session, new Map(), false);
    expect(sessionAsCsv(rows).split("\r\n")[1]).toBe("1,2026-12-12T22:00:00.000Z,C,,Removed track,3900,true");
    expect(sessionAsText(session, rows)).toContain("C  Removed track  (1:05:00)");
  });
});
