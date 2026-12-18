import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { LibraryTrack, Uid } from "../../bridge/library";
import { BOOTH_COLUMNS, DEFAULT_COLUMNS } from "./columns";
import { fitColumns, TrackTable, type TableEdits } from "./TrackTable";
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

function setup(loaded = TOTAL) {
  const rows = Array.from({ length: loaded }, (_, index) => track(index));
  const reach = vi.fn();
  const paged: PagedTracks = {
    status: { kind: "ready" }, total: TOTAL, rows, facets: {}, reach, retry: () => undefined, indexOf: (uid) => rows.findIndex((row) => row.uid === uid),
  };
  const onSelect = vi.fn();
  const onScrollTop = vi.fn();
  const actions = { pair: () => [1, 2], freeDeck: () => 1, say: vi.fn(), load: vi.fn(async () => undefined), relocate: vi.fn() } as unknown as LibraryActions;
  const edits: TableEdits = { rate: vi.fn(), openRating: vi.fn(), openColour: vi.fn(), openTags: vi.fn(), comment: vi.fn() };
  const view = render(
    <TrackTable variant="studio" label="Tracks" paged={paged} columns={DEFAULT_COLUMNS} sort={[]} onSort={vi.fn()} selected={[]} active={0} onSelect={onSelect}
      scrollTop={0} onScrollTop={onScrollTop} notation="camelot" reference={{ key: null, bpm: null, name: null }} catalog={null} plugins={[]}
      jobs={{ analysis: {}, stems: {}, deckJobs: 0 }} decks={[1, 2]} audible={new Set()} actions={actions} edits={edits} onMenu={vi.fn()} />,
  );
  /** The next pages arrive: the table is drawn again over every row. */
  const arrive = () => {
    const all = Array.from({ length: TOTAL }, (_, index) => track(index));
    view.rerender(
      <TrackTable variant="studio" label="Tracks" paged={{ ...paged, rows: all }} columns={DEFAULT_COLUMNS} sort={[]} onSort={vi.fn()} selected={[]} active={0} onSelect={onSelect}
        scrollTop={0} onScrollTop={onScrollTop} notation="camelot" reference={{ key: null, bpm: null, name: null }} catalog={null} plugins={[]}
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
});
