import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { LibraryTrack, Uid } from "../../bridge/library";
import { KeyCell } from "./cells";
import { BOOTH_COLUMNS, columnSpec, DEFAULT_COLUMNS } from "./columns";
import { fitColumns, revealTop, shrinkColumns, TrackTable, type TableEdits } from "./TrackTable";
import type { PagedTracks } from "./usePagedTracks";
import type { LibraryActions } from "./useLibraryActions";

const TOTAL = 100_000;

/** A fictional track; most fields empty, enough for every column to render. */
const track = (index: number): LibraryTrack => ({
  uid: `t${index}` as Uid, identity: "content", content_hash: null,
  locations: [{ plugin_id: "org.mint.source.local-files", track_id: `/music/${index}.flac`, status: "ok", seen_at: "2026-01-01T00:00:00Z" }],
  meta: { title: `Song ${index}`, artist: `Artist ${index % 97}`, bpm: 120 + (index % 9), key: { tonic: index % 12, mode: "minor" }, duration_ms: 300_000 },
  overrides: [], analysis: null, user: { rating: 0, colour: null, comment: "", tags: [] }, stats: { play_count: 0, last_played_at: null },
  flags: { has_stems: false, has_cues: false, has_edits: false, grid_locked: false, missing: false },
  added_at: "2026-01-01T00:00:00Z", updated_at: "2026-01-01T00:00:00Z",
} as unknown as LibraryTrack);

function setup(loaded = TOTAL, change: (track: LibraryTrack) => LibraryTrack = (same) => same) {
  const rows = Array.from({ length: loaded }, (_, index) => change(track(index)));
  const reach = vi.fn();
  const paged: PagedTracks = {
    status: { kind: "ready" }, total: TOTAL, rows, facets: {}, reach, retry: () => undefined, indexOf: (uid) => rows.findIndex((row) => row.uid === uid),
  };
  const onSelect = vi.fn();
  const onScrollTop = vi.fn();
  const actions = { pair: () => [1, 2], freeDeck: () => 1, say: vi.fn(), load: vi.fn(async () => undefined), relocate: vi.fn(), holdOnto: vi.fn() } as unknown as LibraryActions;
  const edits: TableEdits = { rate: vi.fn(), openRating: vi.fn(), openColour: vi.fn(), openTags: vi.fn(), comment: vi.fn() };
  const view = render(
    <TrackTable variant="studio" label="Tracks" paged={paged} columns={DEFAULT_COLUMNS} sort={[]} onSort={vi.fn()} selected={[]} active={0} onSelect={onSelect}
      scrollTop={0} onScrollTop={onScrollTop} notation="camelot" reference={{ key: null, bpm: null, name: null, uid: null }} catalog={null} plugins={[]}
      jobs={{ analysis: {}, stems: {}, deckJobs: 0 }} decks={[1, 2]} audible={new Set()} actions={actions} edits={edits} onMenu={vi.fn()} />,
  );
  /** The next pages arrive: the table is drawn again over every row. */
  const arrive = () => {
    const all = Array.from({ length: TOTAL }, (_, index) => track(index));
    view.rerender(
      <TrackTable variant="studio" label="Tracks" paged={{ ...paged, rows: all }} columns={DEFAULT_COLUMNS} sort={[]} onSort={vi.fn()} selected={[]} active={0} onSelect={onSelect}
        scrollTop={0} onScrollTop={onScrollTop} notation="camelot" reference={{ key: null, bpm: null, name: null, uid: null }} catalog={null} plugins={[]}
        jobs={{ analysis: {}, stems: {}, deckJobs: 0 }} decks={[1, 2]} audible={new Set()} actions={actions} edits={edits} onMenu={vi.fn()} />,
    );
  };
  return { ...view, rows, reach, onSelect, onScrollTop, edits, actions, arrive };
}

const shownRows = (grid: HTMLElement) => within(grid).queryAllByRole("row").filter((row) => row.getAttribute("aria-rowindex") !== "1");

describe("track table at 100,000 rows", () => {
  it("renders only the rows in view and says how many there are", () => {
    const { reach } = setup();
    const grid = screen.getByRole("grid", { name: "Tracks" });
    expect(grid).toHaveAttribute("aria-rowcount", String(TOTAL + 1));
    expect(shownRows(grid).length).toBeLessThan(60);
    expect(reach).toHaveBeenCalled();
  });

  it("scrolled to the middle, draws the rows there and asks for the pages ahead", () => {
    const { reach } = setup();
    const grid = screen.getByRole("grid", { name: "Tracks" });
    grid.scrollTop = 50_000 * 32;
    fireEvent.scroll(grid);
    const rows = shownRows(grid);
    expect(rows.length).toBeLessThan(60);
    expect(rows.some((row) => row.getAttribute("aria-rowindex") === String(50_000 + 2))).toBe(true);
    expect(within(grid).getByText("Song 50000")).toBeInTheDocument();
    expect(Math.max(...reach.mock.calls.map(([index]) => index as number))).toBeGreaterThan(50_000);
  });

  it("keeps the scroll position for the other workspace once scrolling rests, not on every scroll event", () => {
    vi.useFakeTimers();
    try {
      const { onScrollTop, unmount } = setup();
      const grid = screen.getByRole("grid", { name: "Tracks" });
      for (const top of [320, 640, 960]) {
        grid.scrollTop = top;
        fireEvent.scroll(grid);
      }
      expect(onScrollTop).not.toHaveBeenCalled();
      vi.advanceTimersByTime(250);
      expect(onScrollTop).toHaveBeenCalledTimes(1);
      expect(onScrollTop).toHaveBeenLastCalledWith(960);
      grid.scrollTop = 1280;
      fireEvent.scroll(grid);
      unmount();
      expect(onScrollTop).toHaveBeenLastCalledWith(1280);
    } finally {
      vi.useRealTimers();
    }
  });

  it("extends the selection with Shift and jumps to the last row with Ctrl+End", () => {
    const { onSelect } = setup();
    const grid = screen.getByRole("grid", { name: "Tracks" });
    fireEvent.keyDown(grid, { key: "ArrowDown", shiftKey: true });
    expect(onSelect).toHaveBeenLastCalledWith(["t0", "t1"], 1);
    fireEvent.keyDown(grid, { key: "End", ctrlKey: true });
    expect(onSelect).toHaveBeenLastCalledWith([`t${TOTAL - 1}`], TOTAL - 1);
  });

  it("Ctrl+End past the loaded pages walks to the last of all the tracks, not the last loaded", () => {
    const { onSelect, reach, arrive } = setup(400);
    const grid = screen.getByRole("grid", { name: "Tracks" });
    fireEvent.keyDown(grid, { key: "End", ctrlKey: true });
    expect(reach).toHaveBeenLastCalledWith(TOTAL);
    expect(onSelect).not.toHaveBeenCalledWith(["t399"], 399);
    arrive();
    expect(onSelect).toHaveBeenLastCalledWith([`t${TOTAL - 1}`], TOTAL - 1);
  });

  it("Enter on a Rating cell in Studio opens the rating choices instead of loading", () => {
    const { edits, actions } = setup();
    const grid = screen.getByRole("grid", { name: "Tracks" });
    const rating = DEFAULT_COLUMNS.findIndex((column) => column.id === "rating");
    for (let column = 1; column < rating; column += 1) fireEvent.keyDown(grid, { key: "ArrowRight" });
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(edits.openRating).toHaveBeenCalledWith(["t0"], expect.any(HTMLElement));
    expect(actions.load).not.toHaveBeenCalled();
  });

  it("drops Booth's time, then rating, when the panel is narrow, and never BPM or key", () => {
    const ids = (room: number) => fitColumns(BOOTH_COLUMNS, room).map((column) => column.id);
    expect(ids(0)).toEqual(["status", "title", "bpm", "key", "time", "rating"]);
    expect(ids(1000)).toEqual(["status", "title", "bpm", "key", "time", "rating"]);
    expect(ids(450)).toEqual(["status", "title", "bpm", "key", "rating"]);
    expect(ids(300)).toEqual(["status", "title", "bpm", "key"]);
  });
  it("shows an artist the source left empty as Unknown artist, apart from a real name", () => {
    setup(3, (one) => (one.uid === "t1" ? { ...one, meta: { ...one.meta, artist: "" } } : one));
    const grid = screen.getByRole("grid", { name: "Tracks" });
    const row = within(grid).getByRole("row", { name: /^Song 1,/ });
    expect(row).toHaveAccessibleName(/^Song 1, Unknown artist, /);
    const cell = row.querySelector("[data-col=artist] .lib-text")!;
    expect(cell).toHaveTextContent("Unknown artist");
    expect(cell).toHaveAttribute("data-unknown");
    expect(within(grid).getByRole("row", { name: /^Song 2,/ }).querySelector("[data-col=artist] .lib-text")).not.toHaveAttribute("data-unknown");
  });
  it("marks an analysed key below the confidence floor as unsure, but never a key the user set", () => {
    const analysis = (key_confidence: number) => ({ bpm: 120, key: { tonic: 9, mode: "minor" }, key_confidence, energy: 0.5, loudness_lufs: -9, grid_trust: 0.9, beats_per_bar: 4, downbeat_index: 0, analyzed_at: "2026-01-01T00:00:00Z", analysis_version: 6 });
    setup(4, (one) => (one.uid === "t1" ? { ...one, analysis: analysis(0.08) } as LibraryTrack
      : one.uid === "t2" ? { ...one, analysis: analysis(0.08), overrides: ["key"] } as LibraryTrack
      : one.uid === "t3" ? { ...one, analysis: analysis(0.7) } as LibraryTrack : one));
    const key = (title: string) => screen.getByRole("row", { name: new RegExp(`^${title},`) }).querySelector("[data-col=key] .lib-key")!;
    expect(key("Song 1")).toHaveAttribute("data-unsure");
    expect(key("Song 1")).toHaveTextContent(/unsure/);
    expect(key("Song 2")).not.toHaveAttribute("data-unsure");
    expect(key("Song 3")).not.toHaveAttribute("data-unsure");
  });
  it("never measures the master deck's own track against itself", () => {
    const rows = [track(0), track(1)];
    const master = rows[0]!;
    render(
      <TrackTable variant="studio" label="Self" paged={{ status: { kind: "ready" }, total: 2, rows, facets: {}, reach: vi.fn(), retry: () => undefined, indexOf: () => 0 }}
        columns={DEFAULT_COLUMNS} sort={[]} onSort={vi.fn()} selected={[]} active={0} onSelect={vi.fn()} scrollTop={0} onScrollTop={vi.fn()} notation="camelot"
        reference={{ key: master.meta.key, bpm: master.meta.bpm, name: "deck A", uid: master.uid }} catalog={null} plugins={[]} jobs={{ analysis: {}, stems: {}, deckJobs: 0 }}
        decks={[1, 2]} audible={new Set()} actions={{ pair: () => [1, 2], freeDeck: () => 1, say: vi.fn(), holdOnto: vi.fn() } as unknown as LibraryActions}
        edits={{ rate: vi.fn(), openRating: vi.fn(), openColour: vi.fn(), openTags: vi.fn(), comment: vi.fn() }} onMenu={vi.fn()} />,
    );
    const own = screen.getByRole("row", { name: /^Song 0,/ });
    expect(own.querySelector("[data-col=bpm]")).not.toHaveTextContent(/near the master tempo/);
    expect(own.querySelector("[data-col=key]")).not.toHaveTextContent(/fits deck A/);
  });
  it("gives Booth a 44 px header row, so its sort buttons are Booth targets", () => {
    const { container } = render(
      <TrackTable variant="booth" label="Booth tracks" paged={{ status: { kind: "ready" }, total: 1, rows: [track(0)], facets: {}, reach: vi.fn(), retry: () => undefined, indexOf: () => 0 }}
        columns={BOOTH_COLUMNS} sort={[]} onSort={vi.fn()} selected={[]} active={0} onSelect={vi.fn()} scrollTop={0} onScrollTop={vi.fn()} notation="camelot"
        reference={{ key: null, bpm: null, name: null, uid: null }} catalog={null} plugins={[]} jobs={{ analysis: {}, stems: {}, deckJobs: 0 }} decks={[1, 2]} audible={new Set()}
        actions={{ pair: () => [1, 2], say: vi.fn(), holdOnto: vi.fn() } as unknown as LibraryActions} edits={{ rate: vi.fn(), openRating: vi.fn(), openColour: vi.fn(), openTags: vi.fn(), comment: vi.fn() }} onMenu={vi.fn()} />,
    );
    const table = container.querySelector<HTMLElement>(".lib-table")!;
    expect(table.style.getPropertyValue("--lib-head")).toBe("44px");
    expect(table.style.getPropertyValue("--lib-row")).toBe("48px");
  });
});

describe("studio columns in a narrow panel", () => {
  it("narrows the text columns toward their minimum before anything scrolls under the load buttons, never the numbers", () => {
    const total = DEFAULT_COLUMNS.reduce((sum, column) => sum + column.width, 0);
    const shown = shrinkColumns(DEFAULT_COLUMNS, total - 120);
    expect(shown.reduce((sum, column) => sum + column.width, 0)).toBeLessThanOrEqual(total - 120);
    // The title keeps its width while the other text columns can still give.
    expect(shown.find((one) => one.id === "title")!.width).toBe(columnSpec("title").width);
    for (const column of shown) {
      expect(column.width).toBeGreaterThanOrEqual(columnSpec(column.id).min);
      if (["bpm", "key", "time", "energy", "rating", "colour"].includes(column.id)) expect(column.width).toBe(DEFAULT_COLUMNS.find((one) => one.id === column.id)!.width);
    }
    expect(shrinkColumns(DEFAULT_COLUMNS, total + 10)).toBe(DEFAULT_COLUMNS);
    // Too narrow even at the minimums: every text column at its minimum, and the rest scrolls.
    const floor = shrinkColumns(DEFAULT_COLUMNS, 200);
    expect(floor.find((one) => one.id === "artist")!.width).toBe(columnSpec("artist").min);
  });
});

describe("revealing a row", () => {
  it("scrolls down onto a row boundary, so the first row in view is whole and not half under the header", () => {
    // Booth: 48 px rows under a 44 px header in a 220 px view; row 5 is below the view.
    const top = revealTop(5, 48, 44, 0, 220);
    expect(top % 48).toBe(0);
    expect(5 * 48 + 48 + 44).toBeLessThanOrEqual(top + 220);
    expect(revealTop(1, 48, 44, 96, 220)).toBe(48);
    expect(revealTop(2, 48, 44, 48, 220)).toBe(48);
  });
});

describe("key cell", () => {
  it("shows ? for an analysed track whose analysis found no key, and nothing before analysis", () => {
    const keyless = (analysed: boolean) => ({ ...track(1), meta: { ...track(1).meta, key: null }, analysis: analysed ? { key_confidence: null } : null } as unknown as LibraryTrack);
    const { container, rerender } = render(<KeyCell track={keyless(true)} notation="camelot" fit={null} against={null} />);
    expect(container.querySelector(".lib-key")).toHaveTextContent("?No key found");
    rerender(<KeyCell track={keyless(false)} notation="camelot" fit={null} against={null} />);
    expect(container.querySelector(".lib-key")).toHaveTextContent("");
  });
});
