import { act, createEvent, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import {
  EMPTY_SELECTION, TreeView, VirtualTable, applySelection, type Selection, type SortKey, type TableColumn, type TreeNode,
} from "@mint-studio/ui";

interface Track { readonly id: string; readonly title: string; readonly bpm: number }
const TRACKS: Track[] = Array.from({ length: 10_000 }, (_, at) => ({ id: `t${at}`, title: `Track ${at}`, bpm: 120 + (at % 10) }));
const COLUMNS: readonly TableColumn<Track>[] = [
  { id: "title", title: "Title", width: 240, sortable: true, cell: (track) => track.title },
  { id: "bpm", title: "BPM", width: 80, align: "end", sortable: true, cell: (track) => track.bpm },
  ...Array.from({ length: 40 }, (_, at): TableColumn<Track> => ({ id: `extra${at}`, title: `Extra ${at}`, width: 120, cell: () => at })),
];

function Table({ loaded = TRACKS.length, onRange, onActivate, onResize }: { loaded?: number; onRange?: (first: number, last: number) => void; onActivate?: (track: Track) => void; onResize?: (column: string, width: number) => void }) {
  const [selection, setSelection] = useState<Selection>(EMPTY_SELECTION);
  const [sort, setSort] = useState<readonly SortKey[]>([]);
  return (
    <>
      <VirtualTable
        label="Tracks" columns={COLUMNS} rowCount={TRACKS.length} rowAt={(index) => (index < loaded ? TRACKS[index] : undefined)} rowKey={(track) => track.id}
        selection={selection} onSelectionChange={setSelection} sort={sort} onSortChange={setSort}
        {...(onRange ? { onRangeNeeded: onRange } : {})} {...(onActivate ? { onRowActivate: onActivate } : {})} {...(onResize ? { onColumnResize: onResize } : {})}
      />
      <output aria-label="Selected">{[...selection.keys].join(",")}</output>
      <output aria-label="Sort">{sort.map((key) => `${key.column}:${key.direction}`).join(",")}</output>
    </>
  );
}

describe("VirtualTable", () => {
  it("is an aria grid that renders only the rows and columns in view", () => {
    render(<Table />);
    const grid = screen.getByRole("grid", { name: "Tracks" });
    expect(grid).toHaveAttribute("aria-rowcount", "10001");
    expect(grid).toHaveAttribute("aria-colcount", "42");
    const rows = within(grid).getAllByRole("row");
    expect(rows.length).toBeGreaterThan(10);
    expect(rows.length).toBeLessThan(60);
    expect(within(grid).getAllByRole("columnheader").length).toBeLessThan(COLUMNS.length);
    expect(rows[1]).toHaveAttribute("aria-rowindex", "2");
  });

  it("selects with Space, extends with Shift+↓, and selects all with Ctrl+A", async () => {
    const user = userEvent.setup();
    render(<Table />);
    const grid = screen.getByRole("grid", { name: "Tracks" });
    grid.focus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByLabelText("Selected")).toHaveTextContent("t1");
    expect(grid.getAttribute("aria-activedescendant")).toBe(within(grid).getByText("Track 1").closest("[role=gridcell]")!.id);
    await user.keyboard("{Shift>}{ArrowDown}{ArrowDown}{/Shift}");
    expect(screen.getByLabelText("Selected")).toHaveTextContent("t1,t2,t3");
    expect(within(grid).getByText("Track 2").closest("[role=row]")).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{Control>}{ArrowDown}{/Control}{Control>} {/Control}");
    expect(screen.getByLabelText("Selected")).toHaveTextContent("t1,t2,t3,t4");
    await user.keyboard("{Control>}a{/Control}");
    expect(screen.getByLabelText("Selected").textContent!.split(",")).toHaveLength(10_000);
    await user.keyboard("{Escape}");
    expect(screen.getByLabelText("Selected")).toHaveTextContent("");
  });

  it("clicks select, Ctrl+click toggles, Shift+click ranges, double click activates", async () => {
    const user = userEvent.setup();
    const activated: string[] = [];
    render(<Table onActivate={(track) => activated.push(track.id)} />);
    await user.click(screen.getByText("Track 2"));
    await user.keyboard("{Control>}");
    await user.click(screen.getByText("Track 5"));
    await user.keyboard("{/Control}{Shift>}");
    await user.click(screen.getByText("Track 7"));
    await user.keyboard("{/Shift}");
    expect(screen.getByLabelText("Selected")).toHaveTextContent("t5,t6,t7");
    await user.dblClick(screen.getByText("Track 3"));
    expect(activated).toEqual(["t3"]);
    await user.keyboard("{Enter}");
    expect(activated).toEqual(["t3", "t3"]);
  });

  it("sorts from a header click, adds a key with Shift, and from the keyboard on the header row", async () => {
    const user = userEvent.setup();
    render(<Table />);
    await user.click(screen.getByRole("columnheader", { name: /BPM/ }));
    expect(screen.getByLabelText("Sort")).toHaveTextContent("bpm:ascending");
    expect(screen.getByRole("columnheader", { name: /BPM/ })).toHaveAttribute("aria-sort", "ascending");
    await user.keyboard("{Shift>}");
    await user.click(screen.getByRole("columnheader", { name: /Title/ }));
    await user.keyboard("{/Shift}");
    expect(screen.getByLabelText("Sort")).toHaveTextContent("bpm:ascending,title:ascending");
    const grid = screen.getByRole("grid", { name: "Tracks" });
    grid.focus();
    await user.keyboard("{Home}{Enter}");
    expect(screen.getByLabelText("Sort")).toHaveTextContent("title:descending");
  });

  it("resizes the active header column with Alt+→", async () => {
    const user = userEvent.setup();
    const resized: [string, number][] = [];
    render(<Table onResize={(column, width) => resized.push([column, width])} />);
    const grid = screen.getByRole("grid", { name: "Tracks" });
    grid.focus();
    await user.keyboard("{ArrowUp}{Alt>}{ArrowRight}{/Alt}");
    expect(resized).toEqual([["title", 248]]);
    expect(screen.getByRole("separator", { name: "Resize Title" })).toHaveAttribute("aria-valuenow", "248");
  });

  it("draws unloaded rows as skeletons and asks for their range", () => {
    const ranges: [number, number][] = [];
    render(<Table loaded={5} onRange={(first, last) => ranges.push([first, last])} />);
    const busy = screen.getByRole("grid").querySelectorAll("[role=row][aria-busy=true]");
    expect(busy.length).toBeGreaterThan(0);
    expect(ranges[0]![0]).toBe(5);
  });
});

describe("applySelection", () => {
  const keyAt = (index: number) => (index === 3 ? undefined : `k${index}`);
  it("ranges from the anchor, skipping unloaded rows, and toggles", () => {
    let selection = applySelection(EMPTY_SELECTION, { kind: "only", index: 1 }, keyAt);
    selection = applySelection(selection, { kind: "range", index: 4 }, keyAt);
    expect([...selection.keys]).toEqual(["k1", "k2", "k4"]);
    selection = applySelection(selection, { kind: "toggle", index: 2 }, keyAt);
    expect([...selection.keys]).toEqual(["k1", "k4"]);
    expect(selection.anchor).toBe(2);
    selection = applySelection(selection, { kind: "range", index: 0, keep: true }, keyAt);
    expect([...selection.keys].sort()).toEqual(["k0", "k1", "k2", "k4"]);
    expect(applySelection(selection, { kind: "none" }, keyAt).keys.size).toBe(0);
  });
});

const NODES: readonly TreeNode[] = [
  { id: "local", label: "Local files", icon: "folder" },
  { id: "lib", label: "Library", icon: "folder", children: [
    { id: "warm", label: "Warm-up", icon: "crate", detail: "42" },
    { id: "smart", label: "New this month", icon: "smart" },
  ] },
  { id: "history", label: "History", icon: "history" },
];

function Tree({ onDrop, refusals }: { onDrop?: (id: string) => void; refusals?: string[] }) {
  const [selected, setSelected] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  return (
    <TreeView
      label="Library" nodes={NODES} selected={selected} onSelect={(node) => setSelected(node.id)} expanded={expanded} onExpandedChange={setExpanded}
      canDrop={(node) => (node.icon === "crate" ? true : { refused: `${node.label} is not a crate` })}
      onDrop={(node) => onDrop?.(node.id)} onDropRefused={(reason) => refusals?.push(reason)}
    />
  );
}

describe("TreeView", () => {
  it("moves with arrows, opens and closes branches, and selects with Enter", async () => {
    const user = userEvent.setup();
    render(<Tree />);
    const tree = screen.getByRole("tree", { name: "Library" });
    expect(within(tree).getAllByRole("treeitem")).toHaveLength(3);
    const local = screen.getByRole("treeitem", { name: /Local files/ });
    expect(local).toHaveAttribute("tabindex", "0");
    local.focus();
    await user.keyboard("{ArrowDown}");
    const library = screen.getByRole("treeitem", { name: /Library/ });
    expect(library).toHaveFocus();
    expect(library).toHaveAttribute("aria-expanded", "false");
    await user.keyboard("{ArrowRight}");
    expect(library).toHaveAttribute("aria-expanded", "true");
    await user.keyboard("{ArrowRight}");
    const warm = screen.getByRole("treeitem", { name: /Warm-up/ });
    expect(warm).toHaveFocus();
    expect(warm).toHaveAttribute("aria-level", "2");
    expect(warm).toHaveAttribute("aria-setsize", "2");
    await user.keyboard("{Enter}");
    expect(warm).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{ArrowLeft}");
    expect(library).toHaveFocus();
    await user.keyboard("{ArrowLeft}");
    expect(library).toHaveAttribute("aria-expanded", "false");
    await user.keyboard("h");
    expect(screen.getByRole("treeitem", { name: /History/ })).toHaveFocus();
  });

  it("takes drops on crates and refuses others with a reason", () => {
    const dropped: string[] = [];
    const refusals: string[] = [];
    render(<Tree onDrop={(id) => dropped.push(id)} refusals={refusals} />);
    fireEvent.click(screen.getByRole("treeitem", { name: /Library/ }).querySelector(".studio-tree-twisty")!);
    const warm = screen.getByRole("treeitem", { name: /Warm-up/ });
    const over = createEvent.dragOver(warm, { dataTransfer: { types: ["text/plain"], dropEffect: "none" } });
    act(() => { fireEvent(warm, over); });
    expect(over.defaultPrevented).toBe(true);
    expect(warm).toHaveAttribute("data-drop", "ok");
    fireEvent.drop(warm, { dataTransfer: { types: ["text/plain"] } });
    expect(dropped).toEqual(["warm"]);
    const smart = screen.getByRole("treeitem", { name: /New this month/ });
    fireEvent.dragOver(smart, { dataTransfer: { types: ["text/plain"], dropEffect: "none" } });
    expect(smart).toHaveAttribute("data-drop", "refused");
    expect(refusals).toEqual(["New this month is not a crate"]);
    fireEvent.drop(smart, { dataTransfer: { types: ["text/plain"] } });
    expect(dropped).toEqual(["warm"]);
  });
});
