import { HOLD_MS, HoldButton, HoldRing } from "@mint-studio/ui";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type DragEvent, type KeyboardEvent, type MouseEvent, type PointerEvent, type ReactNode } from "react";
import type { DeckId } from "../../bridge/engine";
import type { PluginInfo } from "../../bridge/host";
import { primaryLocation, type LibraryTrack, type Rating, type SortField, type SortKey, type TagCatalog, type Uid } from "../../bridge/library";
import { DECK_LETTER, UNKNOWN_ARTIST } from "../../components/format";
import { LIBRARY_TRACKS_MIME, type DraggedLibraryTracks } from "../../components/libraryDrag";
import { TRACK_MIME, type DraggedTrack } from "../../components/trackDrag";
import { AnalysisBadge, ArtistText, BpmCell, ColourCell, CommentEditor, EnergyCell, KeyCell, RatingCell, StatusCell, TAG_WORDS, TagsCell, duration, shortDate } from "./cells";
import { columnSpec, type ColumnId, type ColumnState } from "./columns";
import type { RowJob, RowJobs } from "./jobs";
import { keyFit, keyText, type KeyNotation } from "./keys";
import { BPM_NEAR_PCT, type Reference } from "./query";
import type { PagedTracks } from "./usePagedTracks";
import { parseKey } from "./search";
import { browseOnly, fileMissing, loadBlocker, type LibraryActions } from "./useLibraryActions";

export type Variant = "studio" | "booth";

export const ROW_HEIGHT: Readonly<Record<Variant, number>> = { studio: 32, booth: 48 };
/** The header row: as tall as a Studio row; in Booth its sort buttons are 44 px targets like every other (DESIGN.md, Booth rules). */
const HEAD_HEIGHT: Readonly<Record<Variant, number>> = { studio: 32, booth: 44 };
const OVERSCAN = 8;
/** Rows asked for beyond the last one on screen, so scrolling meets loaded rows. */
const AHEAD = 120;
/** How long scrolling rests before its position is saved. */
const SCROLL_SAVE_MS = 200;

/** The master deck as rows are measured against it. */
export interface TableReference extends Reference {
  /** "Deck A", for the words of a fit. */
  readonly name: string | null;
  /** The master deck's own track: its row is not measured against itself. */
  readonly uid: Uid | null;
}

export interface TableEdits {
  rate(tracks: readonly Uid[], rating: Rating): void;
  /** Booth: the rating as one large target that opens the six choices. */
  openRating(tracks: readonly Uid[], anchor: HTMLElement): void;
  openColour(tracks: readonly LibraryTrack[], anchor: HTMLElement): void;
  openTags(tracks: readonly LibraryTrack[], anchor: HTMLElement): void;
  comment(track: LibraryTrack, comment: string): void;
}

export interface TrackTableProps {
  readonly variant: Variant;
  readonly label: string;
  readonly paged: PagedTracks;
  readonly columns: readonly ColumnState[];
  readonly onResize?: (id: ColumnId, width: number) => void;
  readonly sort: readonly SortKey[];
  readonly onSort: (field: SortField, additive: boolean) => void;
  readonly selected: readonly Uid[];
  readonly active: number;
  readonly onSelect: (selected: readonly Uid[], active: number) => void;
  readonly scrollTop: number;
  readonly onScrollTop: (top: number) => void;
  readonly notation: KeyNotation;
  readonly reference: TableReference;
  readonly catalog: TagCatalog | null;
  readonly plugins: readonly PluginInfo[] | null;
  readonly jobs: RowJobs;
  readonly decks: readonly DeckId[];
  readonly audible: ReadonlySet<DeckId>;
  readonly actions: LibraryActions;
  readonly edits: TableEdits;
  /** Opens the row menu (context menu, or "Send to…" with `send`) for these rows at a point. */
  readonly onMenu: (rows: readonly LibraryTrack[], at: { readonly x: number; readonly y: number }, send: boolean) => void;
}

/** What a header's tooltip says about how its cells read: italic and green are explained there, not left to colour. */
const HEADER_HINT: Readonly<Partial<Record<ColumnId, string>>> = {
  bpm: `Italic: ${TAG_WORDS}. Green with ≈: near the master deck's tempo`,
  key: `Italic: ${TAG_WORDS}. Green with =, ⇅ or ±: mixes with the master deck's key`,
};

/** What Booth lets a row edit (DESIGN.md, What each shows: inline rating and colour only). */
const BOOTH_EDITS: ReadonlySet<ColumnId> = new Set(["rating", "colour"]);

const ariaSort = (sort: readonly SortKey[], field: SortField | null): "ascending" | "descending" | undefined => {
  const key = field ? sort.find((one) => one.field === field) : undefined;
  return key ? (key.dir === "asc" ? "ascending" : "descending") : undefined;
};

/** What every row shares; stable while the table's look and data sources stay, so a row redraws only when its own props change. */
interface RowContext {
  readonly variant: Variant;
  readonly columns: readonly ColumnState[];
  readonly columnCount: number;
  readonly cellId: (index: number, column: number) => string;
  readonly rowId: (index: number) => string;
  readonly pinned: ReadonlyMap<ColumnId, number>;
  readonly renderCell: (track: LibraryTrack, id: ColumnId, editing: boolean, jobs: { readonly analysis: RowJob | undefined; readonly stems: RowJob | undefined }) => ReactNode;
  /** `holding`: the deck a held key is loading the row onto, whose button shows the hold filling. */
  readonly loadCell: (track: LibraryTrack, holding: DeckId | null) => ReactNode;
  readonly rowName: (track: LibraryTrack) => string;
  readonly onRowClick: (event: MouseEvent, index: number) => void;
  readonly onRowContext: (event: MouseEvent, index: number) => void;
  readonly onDoubleClick: (index: number) => void;
  readonly onDragStart: (event: DragEvent, index: number) => void;
}

/** What Booth drops first when its panel is too narrow for every column (title at its minimum): time, then rating. */
const BOOTH_DROPS: readonly ColumnId[] = ["time", "rating"];

/** Booth's columns that fit `room` px (unmeasured, 0: all), so BPM and key never sit under the load buttons. */
export function fitColumns(columns: readonly ColumnState[], room: number): readonly ColumnState[] {
  if (room <= 0) return columns;
  const need = (list: readonly ColumnState[]) => list.reduce((sum, column) => sum + (column.id === "title" ? columnSpec("title").min : column.width), 0);
  let shown = columns;
  for (const drop of BOOTH_DROPS) {
    if (need(shown) <= room) break;
    shown = shown.filter((column) => column.id !== drop);
  }
  return shown;
}

/** How much of the column cut by the load buttons' edge shows (0 when a column ends right there), from the header cells' boxes. */
function edgeSliver(table: HTMLElement): number {
  const load = table.querySelector<HTMLElement>(".lib-th[data-col=load]");
  if (!load) return 0;
  const edge = load.getBoundingClientRect().left;
  for (const cell of table.querySelectorAll<HTMLElement>(".lib-th:not([data-col=load])")) {
    const box = cell.getBoundingClientRect();
    if (box.left < edge && box.right > edge + 1) return Math.round(edge - box.left);
  }
  return 0;
}

/**
 * The scroll position that shows row `index` whole: unchanged when it already is; scrolling down, it lands on a row boundary, so the
 * first row in view is whole too and never half under the sticky header (a short panel then leaves its part row at the bottom).
 */
export function revealTop(index: number, rowHeight: number, header: number, scrollTop: number, viewHeight: number): number {
  const top = index * rowHeight;
  if (top < scrollTop) return top;
  const bottom = top + rowHeight + header - viewHeight;
  if (bottom <= scrollTop) return scrollTop;
  return Math.min(top, Math.ceil(bottom / rowHeight) * rowHeight);
}

/** Studio's text columns, which give up width (down to their minimum, with an ellipsis) before the table scrolls sideways; the title last. */
const GIVING: readonly (ReadonlySet<ColumnId>)[] = [new Set(["artist", "album", "genre", "label", "tags", "comment", "source", "analysis"]), new Set(["title"])];

/**
 * Studio's columns narrowed to `room` px (unmeasured, 0: as saved): the text columns give up width in proportion to what they have above
 * their minimum, the title only once the others are at theirs, so a cell ends in an ellipsis inside its column instead of being cut
 * mid-letter by the panel's edge. Only when every text column is at its minimum does the table scroll sideways (and fade under the
 * load buttons).
 */
export function shrinkColumns(columns: readonly ColumnState[], room: number): readonly ColumnState[] {
  if (room <= 0) return columns;
  let shown = columns;
  for (const giving of GIVING) {
    const total = shown.reduce((sum, column) => sum + column.width, 0);
    if (total <= room) break;
    const spare = shown.reduce((sum, column) => sum + (giving.has(column.id) ? Math.max(0, column.width - columnSpec(column.id).min) : 0), 0);
    if (spare <= 0) continue;
    const share = Math.min(1, (total - room) / spare);
    shown = shown.map((column) => {
      const give = giving.has(column.id) ? Math.max(0, column.width - columnSpec(column.id).min) : 0;
      return give === 0 ? column : { ...column, width: Math.floor(column.width - give * share) };
    });
  }
  return shown;
}

/** Columns pinned to the left (art and title, when they lead) with their offsets, so the row stays named while the table scrolls sideways. */
function pinnedColumns(columns: readonly ColumnState[]): ReadonlyMap<ColumnId, number> {
  const pinned = new Map<ColumnId, number>();
  let left = 0;
  for (const column of columns) {
    if (column.id !== "status" && column.id !== "title") break;
    pinned.set(column.id, left);
    left += column.width;
  }
  return pinned;
}

/**
 * The library table (DESIGN.md, Library: rows): a `grid` that renders only the rows on screen over keyset pages, with sortable,
 * resizable column headers, multi-select, inline edits, drag to decks and crates, and every action on the keyboard. One Tab stop: the
 * arrows move the active cell, ArrowUp from the first row reaches the header row (Enter sorts there). Art and title stay pinned at the
 * left and the load buttons at the right while the other columns scroll.
 */
export function TrackTable(props: TrackTableProps) {
  const { variant, label, paged, sort, onSort, selected, active, onSelect, notation, reference, catalog, plugins, jobs, decks, audible, actions, edits, onMenu } = props;
  const scroller = useRef<HTMLDivElement>(null);
  const rowHeight = ROW_HEIGHT[variant];
  const [view, setView] = useState({ top: props.scrollTop, height: 600, width: 0 });
  // The saved scroll is applied once, when the table mounts (a workspace switch remounts it).
  const initialTop = useRef(props.scrollTop);
  const [activeColumn, setActiveColumn] = useState(1);
  const [inHeader, setInHeader] = useState(false);
  const [editing, setEditing] = useState<Uid | null>(null);
  const [holding, setHolding] = useState<DeckId | null>(null);
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // The target deck draws the hold too, until it is released, cancelled or the table loses focus or goes away.
  useEffect(() => {
    actions.holdOnto(holding);
    return () => actions.holdOnto(null);
  }, [actions, holding]);
  /** The row a Shift range starts from, by uid so a reload or re-sort keeps it. */
  const anchor = useRef<Uid | null>(null);
  /** Ctrl+End past the loaded pages: the row to move to once its page arrives. */
  const jump = useRef<{ readonly index: number; readonly extend: boolean } | null>(null);
  const selectedSet = useMemo(() => new Set(selected), [selected]);
  const { rows, total, reach } = paged;
  // What the handlers read at the moment they run, so the shared row context need not change with the selection.
  const live = useRef({ rows, selected, selectedSet, active, edits, actions, onSelect, onMenu, plugins, audible });
  live.current = { rows, selected, selectedSet, active, edits, actions, onSelect, onMenu, plugins, audible };

  // Redraws only when the first row on screen or the height changes, not on every scroll pixel.
  const measure = useCallback(() => {
    const element = scroller.current;
    if (!element) return;
    const top = element.scrollTop;
    const height = element.clientHeight;
    const width = element.clientWidth;
    // Columns running on under the pinned load buttons fade there instead of being cut mid-letter: the fade covers the whole sliver of
    // the column cut by the edge, so no part of a letter shows at full strength.
    const clipped = element.scrollLeft + element.clientWidth < element.scrollWidth - 1;
    element.toggleAttribute("data-clipped", clipped);
    if (clipped) element.style.setProperty("--lib-sliver", `${edgeSliver(element)}px`);
    setView((now) => (Math.floor(now.top / rowHeight) === Math.floor(top / rowHeight) && now.height === height && now.width === width ? now : { top, height, width }));
  }, [rowHeight]);

  // The scroll position is kept in the store for the other workspace once scrolling pauses, so the panel around the table does not
  // redraw on every scroll event; a remount (workspace switch) saves it at once.
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const saveScroll = useRef(props.onScrollTop);
  saveScroll.current = props.onScrollTop;
  const scrolledTo = useRef(props.scrollTop);
  const flushScroll = useCallback(() => {
    if (saveTimer.current) clearTimeout(saveTimer.current);
    saveTimer.current = null;
    saveScroll.current(scrolledTo.current);
  }, []);
  useEffect(() => () => { if (saveTimer.current) flushScroll(); }, [flushScroll]);

  useLayoutEffect(() => {
    const element = scroller.current;
    if (!element) return;
    element.scrollTop = initialTop.current;
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [measure]);

  useEffect(() => () => { if (holdTimer.current) clearTimeout(holdTimer.current); }, []);

  const first = Math.max(0, Math.floor(view.top / rowHeight) - OVERSCAN);
  const last = Math.min(total, Math.ceil((view.top + view.height) / rowHeight) + OVERSCAN);
  useEffect(() => { reach(last + AHEAD); }, [last, reach]);

  const rowId = useCallback((index: number) => `lib-row-${variant}-${index}`, [variant]);
  const cellId = useCallback((index: number, column: number) => `lib-row-${variant}-${index}-c${column}`, [variant]);
  const headId = (column: number) => `lib-head-${variant}-c${column}`;
  const activeTrack = rows[active];
  const loadWidth = variant === "booth" ? decks.length * 52 + 12 : decks.length * 30 + 12;
  const columns = useMemo(() => (variant === "booth" ? fitColumns(props.columns, view.width - loadWidth) : shrinkColumns(props.columns, view.width - loadWidth)), [loadWidth, props.columns, variant, view.width]);
  const pinned = useMemo(() => pinnedColumns(columns), [columns]);

  /** Scrolls only vertically to the row; the columns stay where they are. */
  const reveal = (index: number) => {
    const element = scroller.current;
    if (!element) return;
    element.scrollTop = revealTop(index, rowHeight, HEAD_HEIGHT[variant], element.scrollTop, element.clientHeight);
  };

  /** Brings a column into view between the pinned columns and the load buttons, without moving the rows. */
  const revealColumn = (column: number) => {
    const element = scroller.current;
    const id = columns[column]?.id;
    if (!element || !id || pinned.has(id)) return;
    let left = 0;
    for (const one of columns.slice(0, column)) left += one.width;
    const pinnedWidth = [...pinned.keys()].reduce((sum, key) => sum + (columns.find((one) => one.id === key)?.width ?? 0), 0);
    const width = columns[column]!.width;
    if (left - pinnedWidth < element.scrollLeft) element.scrollLeft = left - pinnedWidth;
    else if (left + width > element.scrollLeft + element.clientWidth - loadWidth) element.scrollLeft = left + width - element.clientWidth + loadWidth;
  };

  const indexOfUid = (uid: Uid | null) => (uid ? rows.findIndex((row) => row.uid === uid) : -1);

  const selectRange = (from: number, to: number) => {
    const [low, high] = from <= to ? [from, to] : [to, from];
    return rows.slice(Math.max(0, low), Math.min(high, rows.length - 1) + 1).map((row) => row.uid);
  };

  const moveTo = (index: number, extend: boolean) => {
    const limit = Math.max(0, Math.min(rows.length - 1, index));
    if (rows.length === 0) return;
    if (extend) {
      const from = indexOfUid(anchor.current);
      onSelect(selectRange(from < 0 ? active : from, limit), limit);
      if (from < 0) anchor.current = rows[active]?.uid ?? null;
    } else {
      anchor.current = rows[limit]!.uid;
      onSelect([rows[limit]!.uid], limit);
    }
    reach(limit + AHEAD);
    reveal(limit);
  };

  /** Moves to a row that may not be loaded yet (Ctrl+End over 2,000 tracks): its pages are walked, then the cursor lands on it. */
  const jumpTo = (index: number, extend: boolean) => {
    const target = Math.max(0, Math.min(total - 1, index));
    if (target < rows.length) {
      jump.current = null;
      return moveTo(target, extend);
    }
    jump.current = { index: target, extend };
    reach(target + 1);
    const element = scroller.current;
    if (element) element.scrollTop = target * rowHeight;
  };
  const moveLive = useRef(moveTo);
  moveLive.current = moveTo;
  useEffect(() => {
    const pending = jump.current;
    if (!pending || rows.length <= pending.index) return;
    jump.current = null;
    moveLive.current(pending.index, pending.extend);
  }, [rows]);

  const selection = (): readonly LibraryTrack[] => {
    const chosen = rows.filter((row) => selectedSet.has(row.uid));
    return chosen.length > 0 ? chosen : activeTrack ? [activeTrack] : [];
  };

  /** Loads a track; onto an audible deck only after a hold (the hold is the caller's). */
  const loadNow = useCallback((deck: DeckId, track: LibraryTrack) => {
    const { plugins: now, actions: act } = live.current;
    const blocker = loadBlocker(now, track);
    if (blocker) {
      act.say(blocker);
      return;
    }
    void act.load(deck, track);
  }, []);

  const cancelHold = (spoken: boolean) => {
    if (holdTimer.current) clearTimeout(holdTimer.current);
    holdTimer.current = null;
    if (spoken && holding !== null) actions.say(`Hold to load onto deck ${DECK_LETTER[holding]}`);
    setHolding(null);
  };

  /** Enter or Shift+←/→: immediate on a quiet deck, a hold of the key on an audible one. */
  const keyLoad = (deck: DeckId | null, repeat: boolean) => {
    if (repeat || !activeTrack) return;
    if (deck === null) {
      actions.say("Every deck is playing: use Shift+← or Shift+→, or Send to…");
      return;
    }
    const blocker = loadBlocker(plugins, activeTrack);
    if (blocker) return actions.say(blocker);
    if (!audible.has(deck)) return loadNow(deck, activeTrack);
    const track = activeTrack;
    setHolding(deck);
    holdTimer.current = setTimeout(() => {
      holdTimer.current = null;
      setHolding(null);
      loadNow(deck, track);
    }, HOLD_MS);
  };

  const columnCount = columns.length + 1;
  const editable = useCallback((id: ColumnId) => variant === "studio" || BOOTH_EDITS.has(id), [variant]);

  const moveColumn = (to: number) => {
    const next = Math.max(0, Math.min(columnCount - 1, to));
    setActiveColumn(next);
    revealColumn(next);
  };

  const sortColumn = (column: number, additive: boolean) => {
    const spec = columns[column] ? columnSpec(columns[column]!.id) : null;
    if (spec?.sort) onSort(spec.sort, additive);
  };

  const onHeaderKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const handled = () => event.preventDefault();
    switch (event.key) {
      case "ArrowDown": handled(); setInHeader(false); return;
      case "ArrowLeft":
      case "ArrowRight": {
        handled();
        const by = event.key === "ArrowLeft" ? -1 : 1;
        const column = columns[activeColumn];
        if (event.altKey && props.onResize && column) {
          const spec = columnSpec(column.id);
          return props.onResize(column.id, Math.max(spec.min, Math.min(640, column.width + by * (event.shiftKey ? 32 : 8))));
        }
        return moveColumn(activeColumn + by);
      }
      case "Home": handled(); return moveColumn(0);
      case "End": handled(); return moveColumn(columnCount - 1);
      case "Enter":
      case " ": handled(); return sortColumn(activeColumn, event.shiftKey);
      case "Escape": handled(); setInHeader(false); return;
      default: return undefined;
    }
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget) return;
    if (inHeader) return onHeaderKey(event);
    const page = Math.max(1, Math.floor(view.height / rowHeight) - 2);
    const mod = event.ctrlKey || event.metaKey;
    const handled = () => event.preventDefault();
    switch (event.key) {
      case "ArrowDown": handled(); return moveTo(active + 1, event.shiftKey);
      case "ArrowUp":
        handled();
        if (active === 0 && !event.shiftKey) {
          setInHeader(true);
          if (scroller.current) scroller.current.scrollTop = 0;
          return undefined;
        }
        return moveTo(active - 1, event.shiftKey);
      case "PageDown": handled(); return moveTo(active + page, event.shiftKey);
      case "PageUp": handled(); return moveTo(active - page, event.shiftKey);
      case "Home": handled(); return mod ? moveTo(0, event.shiftKey) : moveColumn(0);
      case "End": handled(); return mod ? jumpTo(total - 1, event.shiftKey) : moveColumn(columnCount - 1);
      case "ArrowLeft":
      case "ArrowRight": {
        handled();
        if (event.shiftKey) {
          const [left, right] = actions.pair();
          return keyLoad(event.key === "ArrowLeft" ? left : right, event.repeat);
        }
        return moveColumn(activeColumn + (event.key === "ArrowLeft" ? -1 : 1));
      }
      case " ":
        handled();
        if (!activeTrack) return;
        if (mod) return onSelect(selectedSet.has(activeTrack.uid) ? selected.filter((uid) => uid !== activeTrack.uid) : [...selected, activeTrack.uid], active);
        anchor.current = activeTrack.uid;
        return onSelect([activeTrack.uid], active);
      case "a":
      case "A":
        if (!mod) return;
        handled();
        return onSelect(rows.map((row) => row.uid), active);
      case "Escape":
        if (selected.length === 0) return;
        handled();
        return onSelect([], active);
      case "ContextMenu":
      case "F10":
        if (event.key === "F10" && !event.shiftKey) return;
        handled();
        return openMenuAt(active, false);
      case "Enter": {
        handled();
        if (!activeTrack) return;
        if (mod) return openMenuAt(active, true);
        const column = columns[activeColumn]?.id;
        const anchorCell = document.getElementById(cellId(active, activeColumn)) ?? event.currentTarget;
        if (column === "comment" && editable("comment")) return setEditing(activeTrack.uid);
        if (column === "tags" && editable("tags")) return edits.openTags(selection(), anchorCell);
        if (column === "colour" && editable("colour")) return edits.openColour(selection(), anchorCell);
        if (column === "rating" && editable("rating")) return edits.openRating(selection().map((track) => track.uid), anchorCell);
        return keyLoad(actions.freeDeck(), event.repeat);
      }
      default:
        return undefined;
    }
  };

  const onKeyUp = (event: KeyboardEvent<HTMLDivElement>) => {
    if (holding === null) return;
    if (event.key === "Enter" || event.key === "ArrowLeft" || event.key === "ArrowRight" || event.key === "Shift") cancelHold(true);
  };

  const openMenuAt = (index: number, send: boolean) => {
    const cell = document.getElementById(cellId(index, 1));
    const box = cell?.getBoundingClientRect();
    onMenu(selection(), { x: box ? box.left + 24 : 80, y: box ? box.bottom : 80 }, send);
  };

  // Shared by every row; reads the selection and callbacks through `live`, so it changes only with what rows draw.
  const context = useMemo((): RowContext => {
    const chosen = (track: LibraryTrack): readonly LibraryTrack[] => {
      const { rows: now, selectedSet: set } = live.current;
      return set.has(track.uid) ? now.filter((row) => set.has(row.uid)) : [track];
    };
    const fitOf = (track: LibraryTrack) => (track.uid === reference.uid ? null : keyFit(track.meta.key, reference.key));
    const nearOf = (track: LibraryTrack) => {
      if (track.uid === reference.uid) return false;
      const bpm = track.meta.bpm;
      if (bpm === null || !reference.bpm) return false;
      return [1, 0.5, 2].some((times) => Math.abs((bpm * times) / reference.bpm! - 1) * 100 <= BPM_NEAR_PCT / 2);
    };

    const renderCell = (track: LibraryTrack, id: ColumnId, editingRow: boolean, rowJobs: { readonly analysis: RowJob | undefined; readonly stems: RowJob | undefined }): ReactNode => {
      const title = track.meta.title;
      const { edits: edit } = live.current;
      switch (id) {
        case "status": return <StatusCell track={track} analysis={rowJobs.analysis} stems={rowJobs.stems} />;
        case "title": {
          const missing = fileMissing(track);
          const browse = browseOnly(plugins, track);
          return (
            <span className="lib-title-cell">
              <span className="lib-title" title={title}>{title}</span>
              {variant === "booth" ? <ArtistText className="lib-subtitle" artist={track.meta.artist} /> : null}
              {missing ? (
                <span className="lib-missing" title="The file is not where the library last saw it"><span aria-hidden="true">!</span> Missing</span>
              ) : browse ? (
                <span className="lib-source-flag" title={`${browse.name} is browse-only here: its songs cannot be loaded on a deck`}>{browse.name} · browse only</span>
              ) : null}
            </span>
          );
        }
        case "artist": return <ArtistText className="lib-text" artist={track.meta.artist} />;
        case "album": return <span className="lib-text" title={track.meta.album}>{track.meta.album ?? ""}</span>;
        case "genre": return <span className="lib-text" title={track.meta.genre}>{track.meta.genre ?? ""}</span>;
        case "label": return <span className="lib-text" title={track.meta.label}>{track.meta.label ?? ""}</span>;
        case "year": return <span className="lib-num">{track.meta.year ?? ""}</span>;
        case "bpm": return <BpmCell track={track} near={nearOf(track)} />;
        case "key": return <KeyCell track={track} notation={notation} fit={fitOf(track)} against={reference.name} />;
        case "time": return <span className="lib-num">{duration(track)}</span>;
        case "energy": return <EnergyCell energy={track.analysis?.energy ?? null} />;
        case "lufs": return <span className="lib-num">{track.analysis?.loudness_lufs != null ? track.analysis.loudness_lufs.toFixed(1) : ""}</span>;
        case "rating":
          if (variant === "booth") {
            return (
              <button type="button" tabIndex={-1} className="lib-cell-button lib-rating-button" aria-label={`Rating of ${title}: ${track.user.rating === 0 ? "unrated" : `${track.user.rating} of 5`}. Change`}
                onClick={(event) => { event.stopPropagation(); edit.openRating(chosen(track).map((one) => one.uid), event.currentTarget); }}>
                <span aria-hidden="true">★</span> {track.user.rating === 0 ? "–" : track.user.rating}
              </button>
            );
          }
          return <RatingCell rating={track.user.rating} title={title} onRate={(rating) => live.current.edits.rate(chosen(track).map((one) => one.uid), rating)} />;
        case "colour": return <ColourCell colour={track.user.colour} title={title} onOpen={(anchorCell) => live.current.edits.openColour(chosen(track), anchorCell)} />;
        case "tags": return <TagsCell track={track} catalog={catalog} title={title} onOpen={editable("tags") ? (anchorCell) => live.current.edits.openTags(chosen(track), anchorCell) : null} />;
        case "comment":
          return editingRow ? (
            <CommentEditor value={track.user.comment} title={title} onSave={(comment) => live.current.edits.comment(track, comment)} onDone={() => { setEditing(null); scroller.current?.focus({ preventScroll: true }); }} />
          ) : <span className="lib-text lib-comment" title={track.user.comment} onDoubleClick={(event) => { if (editable("comment")) { event.stopPropagation(); setEditing(track.uid); } }}>{track.user.comment}</span>;
        case "added": return <span className="lib-num">{shortDate(track.added_at)}</span>;
        case "plays": return <span className="lib-num">{track.stats.play_count || ""}</span>;
        case "played": return <span className="lib-num">{shortDate(track.stats.last_played_at)}</span>;
        case "source": {
          const plugin = plugins?.find((one) => one.id === primaryLocation(track).plugin_id);
          return <span className="lib-text">{plugin?.name ?? primaryLocation(track).plugin_id}</span>;
        }
        case "analysis": return <AnalysisBadge track={track} job={rowJobs.analysis} />;
      }
    };

    const loadCell = (track: LibraryTrack, holdingDeck: DeckId | null): ReactNode => {
      // A missing file cannot load: Studio offers what fixes it in the load buttons' place.
      if (fileMissing(track) && variant === "studio") {
        return (
          <span className="lib-load">
            <button type="button" tabIndex={-1} className="lib-relocate" aria-label={`Relocate ${track.meta.title}`} title={`Find the file of “${track.meta.title}”`}
              onClick={(event) => { event.stopPropagation(); void live.current.actions.relocate(track); }}>
              Relocate…
            </button>
          </span>
        );
      }
      const blocker = loadBlocker(plugins, track);
      return (
        <span className="lib-load">
          {decks.map((deck) => (
            <span key={deck} className="lib-load-slot" data-holding={holdingDeck === deck || undefined}>
              <HoldButton
                required={blocker === null && audible.has(deck)}
                tabIndex={-1}
                className="lib-load-button"
                data-deck={deck}
                aria-disabled={blocker !== null || undefined}
                title={blocker ?? (audible.has(deck) ? `Deck ${DECK_LETTER[deck]} is playing: hold to replace` : `Load to deck ${DECK_LETTER[deck]}`)}
                aria-label={blocker ? `Load ${track.meta.title} to deck ${DECK_LETTER[deck]}: not possible, ${blocker}` : `Load ${track.meta.title} to deck ${DECK_LETTER[deck]}`}
                onConfirm={() => loadNow(deck, track)}
                onCancel={() => live.current.actions.say(`Hold to load onto deck ${DECK_LETTER[deck]}`)}
              >
                {DECK_LETTER[deck]}
              </HoldButton>
              {holdingDeck === deck ? <HoldRing /> : null}
            </span>
          ))}
        </span>
      );
    };

    const rowName = (track: LibraryTrack): string => {
      const bpm = track.meta.bpm ?? track.meta.bpm_hint ?? null;
      const key = keyText(track.meta.key, notation) || (track.meta.key_hint ? keyText(parseKey(track.meta.key_hint), notation) || track.meta.key_hint : "");
      const parts = [track.meta.title, track.meta.artist || UNKNOWN_ARTIST];
      if (bpm !== null) parts.push(`${bpm.toFixed(bpm % 1 === 0 ? 0 : 1)} BPM`);
      if (key) parts.push(key);
      if (!track.analysis && (track.meta.bpm_hint || track.meta.key_hint)) parts.push("not analysed");
      if (fileMissing(track)) parts.push("file missing");
      else if (browseOnly(plugins, track)) parts.push("browse only");
      return parts.join(", ");
    };

    const onRowClick = (event: MouseEvent, index: number) => {
      const { rows: now, selected: chosenNow, selectedSet: set, onSelect: select, active: activeNow } = live.current;
      const track = now[index];
      if (!track) return;
      if (event.shiftKey) {
        const from = now.findIndex((row) => row.uid === anchor.current);
        const start = from < 0 ? activeNow : from;
        const [low, high] = start <= index ? [start, index] : [index, start];
        if (from < 0) anchor.current = now[start]?.uid ?? track.uid;
        select(now.slice(Math.max(0, low), high + 1).map((row) => row.uid), index);
      } else if (event.ctrlKey || event.metaKey) {
        anchor.current = track.uid;
        select(set.has(track.uid) ? chosenNow.filter((uid) => uid !== track.uid) : [...chosenNow, track.uid], index);
      } else {
        anchor.current = track.uid;
        select([track.uid], index);
      }
      scroller.current?.focus({ preventScroll: true });
    };

    const onRowContext = (event: MouseEvent, index: number) => {
      event.preventDefault();
      const { rows: now, selectedSet: set, onSelect: select, onMenu: menu } = live.current;
      const track = now[index];
      if (!track) return;
      const picked = set.has(track.uid) ? now.filter((row) => set.has(row.uid)) : [track];
      if (!set.has(track.uid)) {
        anchor.current = track.uid;
        select([track.uid], index);
      }
      menu(picked, { x: event.clientX, y: event.clientY }, false);
    };

    const onDoubleClick = (index: number) => {
      const { rows: now, actions: act, audible: playing } = live.current;
      const track = now[index];
      if (!track || variant === "booth") return;
      const deck = act.freeDeck();
      if (deck === null) return act.say("Every deck is playing: drag the song onto one, or use its menu");
      if (playing.has(deck)) return act.say(`Deck ${DECK_LETTER[deck]} is playing: hold Enter or its load button to replace it`);
      loadNow(deck, track);
    };

    const onDragStart = (event: DragEvent, index: number) => {
      const { rows: now, selectedSet: set, onSelect: select } = live.current;
      const track = now[index];
      if (!track) return;
      const dragged = set.has(track.uid) ? now.filter((row) => set.has(row.uid)) : [track];
      if (!set.has(track.uid)) {
        anchor.current = track.uid;
        select([track.uid], index);
      }
      const location = primaryLocation(track);
      event.dataTransfer.effectAllowed = "copy";
      event.dataTransfer.setData(LIBRARY_TRACKS_MIME, JSON.stringify({ tracks: dragged.map((row) => row.uid) } satisfies DraggedLibraryTracks));
      if (!loadBlocker(plugins, track)) {
        event.dataTransfer.setData(TRACK_MIME, JSON.stringify({
          pluginId: location.plugin_id,
          track: { id: location.track_id, title: track.meta.title, artist: track.meta.artist, ...(track.meta.duration_ms ? { durationSec: track.meta.duration_ms / 1000 } : {}) },
        } satisfies DraggedTrack));
      }
      event.dataTransfer.setData("text/plain", dragged.map((row) => `${row.meta.artist} – ${row.meta.title}`).join("\n"));
    };

    return { variant, columns, columnCount, cellId, rowId, pinned, renderCell, loadCell, rowName, onRowClick, onRowContext, onDoubleClick, onDragStart };
  }, [audible, catalog, cellId, columnCount, columns, decks, editable, loadNow, notation, pinned, plugins, reference, rowId, variant]);

  // Booth's title gives way to its narrow panel (down to its minimum, with an ellipsis), so BPM and key never scroll under the load buttons.
  const titleMin = variant === "booth" ? columnSpec("title").min : null;
  const template = [...columns.map((column) => (column.id === "title" ? `minmax(${titleMin ?? column.width}px, 1fr)` : `${column.width}px`)), `${loadWidth}px`].join(" ");
  const width = columns.reduce((sum, column) => sum + (column.id === "title" && titleMin !== null ? titleMin : column.width), loadWidth);
  useLayoutEffect(measure, [measure, width]);
  const style = { "--lib-cols": template, "--lib-row": `${rowHeight}px`, "--lib-head": `${HEAD_HEIGHT[variant]}px`, "--lib-width": `${width}px` } as CSSProperties;
  const focusColumn = Math.min(activeColumn, columnCount - 1);
  const activeId = inHeader ? headId(focusColumn) : activeTrack ? cellId(active, focusColumn) : undefined;

  return (
    <div
      ref={scroller}
      className="lib-table"
      data-variant={variant}
      role="grid"
      aria-label={label}
      aria-rowcount={total + 1}
      aria-colcount={columnCount}
      aria-multiselectable="true"
      aria-activedescendant={activeId}
      tabIndex={0}
      style={style}
      onKeyDown={onKeyDown}
      onKeyUp={onKeyUp}
      onBlur={() => { if (holding !== null) cancelHold(true); }}
      onScroll={(event) => {
        measure();
        scrolledTo.current = event.currentTarget.scrollTop;
        if (saveTimer.current) clearTimeout(saveTimer.current);
        saveTimer.current = setTimeout(flushScroll, SCROLL_SAVE_MS);
      }}
    >
      <div className="lib-thead" role="rowgroup">
        <div className="lib-row lib-head-row" role="row" aria-rowindex={1}>
          {columns.map((column, at) => {
            const spec = columnSpec(column.id);
            return (
              <div key={column.id} id={headId(at)} className="lib-th" role="columnheader" aria-sort={ariaSort(sort, spec.sort)} aria-colindex={at + 1} data-align={spec.align}
                data-col={column.id} data-pinned={pinned.has(column.id) || undefined} style={pinned.has(column.id) ? { left: pinned.get(column.id) } : undefined}
                data-focus={inHeader && focusColumn === at ? true : undefined}>
                <HeaderButton
                  label={spec.label}
                  short={spec.short}
                  sortable={spec.sort !== null}
                  order={sort.findIndex((key) => key.field === spec.sort)}
                  dir={ariaSort(sort, spec.sort)}
                  hint={HEADER_HINT[column.id] ?? null}
                  onSort={(additive) => { if (spec.sort) onSort(spec.sort, additive); }}
                />
                {props.onResize ? <ResizeHandle label={spec.label} width={column.width} min={spec.min} onResize={(next) => props.onResize!(column.id, next)} /> : null}
              </div>
            );
          })}
          <div id={headId(columns.length)} className="lib-th" role="columnheader" aria-colindex={columnCount} data-col="load" data-focus={inHeader && focusColumn === columns.length ? true : undefined}>
            <span className="lib-th-label lib-th-static">Load</span>
          </div>
        </div>
      </div>
      <div className="lib-tbody" role="rowgroup" style={{ height: total * rowHeight }}>
        {Array.from({ length: Math.max(0, last - first) }, (_, offset) => {
          const index = first + offset;
          const track = rows[index];
          const top = index * rowHeight;
          if (!track) {
            return (
              <div key={`pending-${index}`} className="lib-row lib-row-pending" role="row" aria-rowindex={index + 2} aria-busy="true" style={{ top }}>
                <div role="gridcell" className="lib-td" aria-colspan={columnCount}><span className="studio-skeleton studio-skeleton-line" aria-hidden="true" /><span className="visually-hidden">Loading</span></div>
              </div>
            );
          }
          const isActive = index === active;
          return (
            <TrackRow
              key={track.uid}
              track={track}
              index={index}
              top={top}
              selected={selectedSet.has(track.uid)}
              active={isActive}
              focusColumn={isActive && !inHeader ? focusColumn : -1}
              holding={isActive ? holding : null}
              editing={editing === track.uid}
              analysisJob={jobs.analysis[track.uid]}
              stemsJob={jobs.stems[track.uid]}
              context={context}
            />
          );
        })}
      </div>
    </div>
  );
}

/** One row; memoised, so scrolling and selecting redraw only the rows whose own props changed. */
const TrackRow = memo(function TrackRow({ track, index, top, selected, active, focusColumn, holding, editing, analysisJob, stemsJob, context }: {
  track: LibraryTrack; index: number; top: number; selected: boolean; active: boolean; focusColumn: number;
  /** The deck a held key is loading this row onto. */
  holding: DeckId | null; editing: boolean;
  /** The row's jobs: compared by the memo so a job's progress redraws its own row only. */
  analysisJob: RowJob | undefined; stemsJob: RowJob | undefined; context: RowContext;
}) {
  const { columns, columnCount, cellId, rowId, pinned } = context;
  return (
    <div
      id={rowId(index)}
      className="lib-row"
      role="row"
      aria-rowindex={index + 2}
      aria-selected={selected}
      aria-label={context.rowName(track)}
      data-active={active || undefined}
      data-missing={fileMissing(track) || undefined}
      data-holding={holding !== null || undefined}
      style={{ top }}
      draggable
      onDragStart={(event) => context.onDragStart(event, index)}
      onClickCapture={(event) => {
        // Shift or Ctrl on any part of a row (a star, a colour, a tag) extends the selection rather than acting on that cell.
        if (!event.shiftKey && !event.ctrlKey && !event.metaKey) return;
        event.stopPropagation();
        event.preventDefault();
        context.onRowClick(event, index);
      }}
      onClick={(event) => context.onRowClick(event, index)}
      onDoubleClick={() => context.onDoubleClick(index)}
      onContextMenu={(event) => context.onRowContext(event, index)}
    >
      {columns.map((column, at) => (
        <div key={column.id} id={cellId(index, at)} role="gridcell" className="lib-td" data-col={column.id} data-align={columnSpec(column.id).align}
          data-pinned={pinned.has(column.id) || undefined} style={pinned.has(column.id) ? { left: pinned.get(column.id) } : undefined}
          data-focus={focusColumn === at ? true : undefined} aria-colindex={at + 1}>
          {context.renderCell(track, column.id, editing, { analysis: analysisJob, stems: stemsJob })}
        </div>
      ))}
      <div id={cellId(index, columns.length)} role="gridcell" className="lib-td" data-col="load" data-focus={focusColumn === columns.length ? true : undefined} aria-colindex={columnCount}>
        {context.loadCell(track, holding)}
      </div>
      {holding !== null ? <HoldRing /> : null}
    </div>
  );
});

/** A column header: click sorts (Shift adds a further order). Keyboard reaches it through the grid's header row, not by Tab. */
function HeaderButton({ label, short, sortable, order, dir, hint, onSort }: {
  label: string; short: string | undefined; sortable: boolean; order: number; dir: "ascending" | "descending" | undefined; hint: string | null; onSort: (additive: boolean) => void;
}) {
  const words = short === "" ? <span className="visually-hidden">{label}</span> : <><span className="lib-th-long">{label}</span>{short ? <span className="lib-th-short" aria-hidden="true">{short}</span> : null}</>;
  return (
    <button
      type="button"
      className="lib-th-label"
      tabIndex={-1}
      aria-disabled={!sortable || undefined}
      aria-label={sortable ? `${label}${dir ? `, sorted ${dir}` : ""}. Sort` : label}
      title={[sortable ? `${label}: click or Enter to sort, Shift to add a second order; Alt+←/→ resizes` : label, hint].filter(Boolean).join(". ")}
      onClick={(event) => { if (sortable) onSort(event.shiftKey); }}
    >
      {words}
      {dir ? <span className="lib-sort-mark" aria-hidden="true">{dir === "ascending" ? "▲" : "▼"}{order > 0 ? order + 1 : ""}</span> : null}
    </button>
  );
}

function ResizeHandle({ label, width, min, onResize }: { label: string; width: number; min: number; onResize: (width: number) => void }) {
  const start = useRef<{ x: number; width: number } | null>(null);
  return (
    <span
      className="lib-resize"
      aria-hidden="true"
      title={`Drag to resize ${label}`}
      onPointerDown={(event: PointerEvent<HTMLSpanElement>) => {
        event.preventDefault();
        event.stopPropagation();
        event.currentTarget.setPointerCapture?.(event.pointerId);
        start.current = { x: event.clientX, width };
      }}
      onPointerMove={(event) => {
        if (!start.current) return;
        onResize(Math.max(min, Math.min(640, Math.round(start.current.width + event.clientX - start.current.x))));
      }}
      onPointerUp={() => { start.current = null; }}
      onPointerCancel={() => { start.current = null; }}
      onClick={(event) => event.stopPropagation()}
    />
  );
}
