import { HOLD_MS, HoldButton, HoldRing } from "@mint-studio/ui";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type DragEvent, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import type { DeckId } from "../../bridge/engine";
import type { PluginInfo } from "../../bridge/host";
import { primaryLocation, type LibraryTrack, type Rating, type SortField, type SortKey, type TagCatalog, type Uid } from "../../bridge/library";
import { DECK_LETTER } from "../../components/format";
import { LIBRARY_TRACKS_MIME, type DraggedLibraryTracks } from "../../components/libraryDrag";
import { TRACK_MIME, type DraggedTrack } from "../../components/trackDrag";
import { AnalysisBadge, BpmCell, ColourCell, CommentEditor, EnergyCell, KeyCell, RatingCell, StatusCell, TagsCell, duration, shortDate } from "./cells";
import { columnSpec, type ColumnId, type ColumnState } from "./columns";
import type { RowJobs } from "./jobs";
import { keyFit, type KeyNotation } from "./keys";
import { BPM_NEAR_PCT, type Reference } from "./query";
import type { PagedTracks } from "./usePagedTracks";
import { loadBlocker, type LibraryActions } from "./useLibraryActions";

export type Variant = "studio" | "booth";

export const ROW_HEIGHT: Readonly<Record<Variant, number>> = { studio: 32, booth: 52 };
const OVERSCAN = 8;
/** Rows asked for beyond the last one on screen, so scrolling meets loaded rows. */
const AHEAD = 120;

/** The master deck as rows are measured against it. */
export interface TableReference extends Reference {
  /** "Deck A", for the words of a fit. */
  readonly name: string | null;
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

/** What Booth lets a row edit (DESIGN.md, What each shows: inline rating and colour only). */
const BOOTH_EDITS: ReadonlySet<ColumnId> = new Set(["rating", "colour"]);

const ariaSort = (sort: readonly SortKey[], field: SortField | null): "ascending" | "descending" | undefined => {
  const key = field ? sort.find((one) => one.field === field) : undefined;
  return key ? (key.dir === "asc" ? "ascending" : "descending") : undefined;
};

/**
 * The library table (DESIGN.md, Library: rows): a `grid` that renders only the rows on screen over keyset pages, with sortable,
 * resizable column headers, multi-select, inline edits, drag to decks and crates, and every action on the keyboard.
 */
export function TrackTable(props: TrackTableProps) {
  const { variant, label, paged, columns, sort, onSort, selected, active, onSelect, notation, reference, catalog, plugins, jobs, decks, audible, actions, edits, onMenu } = props;
  const scroller = useRef<HTMLDivElement>(null);
  const rowHeight = ROW_HEIGHT[variant];
  const [view, setView] = useState({ top: props.scrollTop, height: 600 });
  // The saved scroll is applied once, when the table mounts (a workspace switch remounts it).
  const initialTop = useRef(props.scrollTop);
  const [activeColumn, setActiveColumn] = useState(1);
  const [headerFocus, setHeaderFocus] = useState(1);
  const [editing, setEditing] = useState<Uid | null>(null);
  const [holding, setHolding] = useState<DeckId | null>(null);
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const anchor = useRef(active);
  const selectedSet = new Set(selected);
  const { rows, total, reach } = paged;

  const measure = useCallback(() => {
    const element = scroller.current;
    if (element) setView({ top: element.scrollTop, height: element.clientHeight });
  }, []);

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

  const rowId = (index: number) => `lib-row-${variant}-${index}`;
  const cellId = (index: number, column: number) => `${rowId(index)}-c${column}`;
  const activeTrack = rows[active];

  const reveal = (index: number) => {
    const element = scroller.current;
    if (!element) return;
    const header = rowHeight;
    const top = index * rowHeight;
    if (top < element.scrollTop) element.scrollTop = top;
    else if (top + rowHeight + header > element.scrollTop + element.clientHeight) element.scrollTop = top + rowHeight + header - element.clientHeight;
  };

  const selectRange = (from: number, to: number) => {
    const [low, high] = from <= to ? [from, to] : [to, from];
    return rows.slice(low, Math.min(high, rows.length - 1) + 1).map((row) => row.uid);
  };

  const moveTo = (index: number, extend: boolean) => {
    const limit = Math.max(0, Math.min(rows.length - 1, index));
    if (rows.length === 0) return;
    if (extend) onSelect(selectRange(anchor.current, limit), limit);
    else {
      anchor.current = limit;
      onSelect([rows[limit]!.uid], limit);
    }
    reach(limit + AHEAD);
    reveal(limit);
  };

  const selection = (): readonly LibraryTrack[] => {
    const chosen = rows.filter((row) => selectedSet.has(row.uid));
    return chosen.length > 0 ? chosen : activeTrack ? [activeTrack] : [];
  };

  /** Loads a track; onto an audible deck only after a hold (the hold is the caller's). */
  const loadNow = (deck: DeckId, track: LibraryTrack) => {
    const blocker = loadBlocker(plugins, track);
    if (blocker) {
      actions.say(blocker);
      return;
    }
    void actions.load(deck, track);
  };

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
  const editable = (id: ColumnId) => variant === "studio" || BOOTH_EDITS.has(id);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget) return;
    const page = Math.max(1, Math.floor(view.height / rowHeight) - 2);
    const mod = event.ctrlKey || event.metaKey;
    const handled = () => event.preventDefault();
    switch (event.key) {
      case "ArrowDown": handled(); return moveTo(active + 1, event.shiftKey);
      case "ArrowUp": handled(); return moveTo(active - 1, event.shiftKey);
      case "PageDown": handled(); return moveTo(active + page, event.shiftKey);
      case "PageUp": handled(); return moveTo(active - page, event.shiftKey);
      case "Home": handled(); return mod ? moveTo(0, event.shiftKey) : setActiveColumn(0);
      case "End": handled(); return mod ? moveTo(rows.length - 1, event.shiftKey) : setActiveColumn(columnCount - 1);
      case "ArrowLeft":
      case "ArrowRight": {
        handled();
        if (event.shiftKey) {
          const [left, right] = actions.pair();
          return keyLoad(event.key === "ArrowLeft" ? left : right, event.repeat);
        }
        return setActiveColumn((now) => Math.max(0, Math.min(columnCount - 1, now + (event.key === "ArrowLeft" ? -1 : 1))));
      }
      case " ":
        handled();
        if (!activeTrack) return;
        if (mod) return onSelect(selectedSet.has(activeTrack.uid) ? selected.filter((uid) => uid !== activeTrack.uid) : [...selected, activeTrack.uid], active);
        return onSelect([activeTrack.uid], active);
      case "a":
      case "A":
        if (!mod) return;
        handled();
        return onSelect(rows.map((row) => row.uid), active);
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

  const onRowClick = (event: MouseEvent, index: number) => {
    const track = rows[index];
    if (!track) return;
    if (event.shiftKey) onSelect(selectRange(anchor.current, index), index);
    else if (event.ctrlKey || event.metaKey) {
      anchor.current = index;
      onSelect(selectedSet.has(track.uid) ? selected.filter((uid) => uid !== track.uid) : [...selected, track.uid], index);
    } else {
      anchor.current = index;
      onSelect([track.uid], index);
    }
    scroller.current?.focus({ preventScroll: true });
  };

  const onRowContext = (event: MouseEvent, index: number) => {
    event.preventDefault();
    const track = rows[index];
    if (!track) return;
    const chosen = selectedSet.has(track.uid) ? rows.filter((row) => selectedSet.has(row.uid)) : [track];
    if (!selectedSet.has(track.uid)) {
      anchor.current = index;
      onSelect([track.uid], index);
    }
    onMenu(chosen, { x: event.clientX, y: event.clientY }, false);
  };

  const onDoubleClick = (index: number) => {
    const track = rows[index];
    if (!track || variant === "booth") return;
    const deck = actions.freeDeck();
    if (deck === null) return actions.say("Every deck is playing: drag the song onto one, or use its menu");
    if (audible.has(deck)) return actions.say(`Deck ${DECK_LETTER[deck]} is playing: hold Enter or its load button to replace it`);
    loadNow(deck, track);
  };

  const onDragStart = (event: DragEvent, index: number) => {
    const track = rows[index];
    if (!track) return;
    const dragged = selectedSet.has(track.uid) ? rows.filter((row) => selectedSet.has(row.uid)) : [track];
    if (!selectedSet.has(track.uid)) {
      anchor.current = index;
      onSelect([track.uid], index);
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

  const fitOf = (track: LibraryTrack) => keyFit(track.meta.key, reference.key);
  const nearOf = (track: LibraryTrack) => {
    const bpm = track.meta.bpm;
    if (bpm === null || !reference.bpm) return false;
    return [1, 0.5, 2].some((times) => Math.abs((bpm * times) / reference.bpm! - 1) * 100 <= BPM_NEAR_PCT / 2);
  };

  const renderCell = (track: LibraryTrack, id: ColumnId) => {
    const title = track.meta.title;
    switch (id) {
      case "status": return <StatusCell track={track} analysis={jobs.analysis[track.uid]} stems={jobs.stems[track.uid]} />;
      case "title": {
        const missing = track.flags.missing || primaryLocation(track).status === "missing";
        return (
          <span className="lib-title-cell">
            <span className="lib-title" title={title}>{title}</span>
            {variant === "booth" ? <span className="lib-subtitle" title={track.meta.artist}>{track.meta.artist}</span> : null}
            {missing ? (
              <>
                <span className="lib-missing"><span aria-hidden="true">!</span> Missing</span>
                {variant === "studio" ? <button type="button" tabIndex={-1} className="lib-inline-action" onClick={(event) => { event.stopPropagation(); void actions.relocate(track); }}>Relocate…</button> : null}
              </>
            ) : null}
          </span>
        );
      }
      case "artist": return <span className="lib-text" title={track.meta.artist}>{track.meta.artist}</span>;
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
              onClick={(event) => { event.stopPropagation(); edits.openRating(selectedSet.has(track.uid) ? selected : [track.uid], event.currentTarget); }}>
              <span aria-hidden="true">★</span> {track.user.rating === 0 ? "–" : track.user.rating}
            </button>
          );
        }
        return <RatingCell rating={track.user.rating} title={title} onRate={(rating) => edits.rate(selectedSet.has(track.uid) ? selected : [track.uid], rating)} />;
      case "colour": return <ColourCell colour={track.user.colour} title={title} onOpen={(anchorCell) => edits.openColour(selectedSet.has(track.uid) ? rows.filter((row) => selectedSet.has(row.uid)) : [track], anchorCell)} />;
      case "tags": return <TagsCell track={track} catalog={catalog} title={title} onOpen={editable("tags") ? (anchorCell) => edits.openTags(selectedSet.has(track.uid) ? rows.filter((row) => selectedSet.has(row.uid)) : [track], anchorCell) : null} />;
      case "comment":
        return editing === track.uid ? (
          <CommentEditor value={track.user.comment} title={title} onSave={(comment) => edits.comment(track, comment)} onDone={() => { setEditing(null); scroller.current?.focus({ preventScroll: true }); }} />
        ) : <span className="lib-text lib-comment" title={track.user.comment} onDoubleClick={(event) => { if (editable("comment")) { event.stopPropagation(); setEditing(track.uid); } }}>{track.user.comment}</span>;
      case "added": return <span className="lib-num">{shortDate(track.added_at)}</span>;
      case "plays": return <span className="lib-num">{track.stats.play_count || ""}</span>;
      case "played": return <span className="lib-num">{shortDate(track.stats.last_played_at)}</span>;
      case "source": {
        const plugin = plugins?.find((one) => one.id === primaryLocation(track).plugin_id);
        return <span className="lib-text">{plugin?.name ?? primaryLocation(track).plugin_id}</span>;
      }
      case "analysis": return <AnalysisBadge track={track} job={jobs.analysis[track.uid]} />;
    }
  };

  const loadCell = (track: LibraryTrack) => {
    const blocker = loadBlocker(plugins, track);
    return (
      <span className="lib-load">
        {decks.map((deck) => (
          <HoldButton
            key={deck}
            required={audible.has(deck)}
            tabIndex={-1}
            className="lib-load-button"
            data-deck={deck}
            disabled={blocker !== null}
            title={blocker ?? (audible.has(deck) ? `Deck ${DECK_LETTER[deck]} is playing: hold to replace` : `Load to deck ${DECK_LETTER[deck]}`)}
            aria-label={`Load ${track.meta.title} to deck ${DECK_LETTER[deck]}`}
            onConfirm={() => loadNow(deck, track)}
            onCancel={() => actions.say(`Hold to load onto deck ${DECK_LETTER[deck]}`)}
          >
            {DECK_LETTER[deck]}
          </HoldButton>
        ))}
      </span>
    );
  };

  const loadWidth = variant === "booth" ? decks.length * 52 + 12 : decks.length * 30 + 12;
  const template = [...columns.map((column) => (column.id === "title" ? `minmax(${column.width}px, 1fr)` : `${column.width}px`)), `${loadWidth}px`].join(" ");
  const width = columns.reduce((sum, column) => sum + column.width, loadWidth);
  const style = { "--lib-cols": template, "--lib-row": `${rowHeight}px`, "--lib-width": `${width}px` } as CSSProperties;
  const activeId = activeTrack ? cellId(active, Math.min(activeColumn, columnCount - 1)) : undefined;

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
        props.onScrollTop(event.currentTarget.scrollTop);
      }}
    >
      <div className="lib-thead" role="rowgroup">
        <div className="lib-row lib-head-row" role="row" aria-rowindex={1}>
          {columns.map((column, at) => {
            const spec = columnSpec(column.id);
            return (
              <div key={column.id} className="lib-th" role="columnheader" aria-sort={ariaSort(sort, spec.sort)} aria-colindex={at + 1} data-align={spec.align}>
                <HeaderButton
                  label={spec.label}
                  short={spec.short}
                  sortable={spec.sort !== null}
                  focus={headerFocus === at}
                  order={sort.findIndex((key) => key.field === spec.sort)}
                  dir={ariaSort(sort, spec.sort)}
                  onFocus={() => setHeaderFocus(at)}
                  onSort={(additive) => spec.sort && onSort(spec.sort, additive)}
                  onMove={(by) => setHeaderFocus(Math.max(0, Math.min(columns.length - 1, at + by)))}
                  onResize={props.onResize ? (by) => props.onResize!(column.id, Math.max(spec.min, Math.min(640, column.width + by))) : null}
                />
                {props.onResize ? <ResizeHandle label={spec.label} width={column.width} min={spec.min} onResize={(width) => props.onResize!(column.id, width)} /> : null}
              </div>
            );
          })}
          <div className="lib-th" role="columnheader" aria-colindex={columnCount}><span className="lib-th-label lib-th-static">Load</span></div>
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
          const missing = track.flags.missing || primaryLocation(track).status === "missing";
          return (
            <div
              key={track.uid}
              id={rowId(index)}
              className="lib-row"
              role="row"
              aria-rowindex={index + 2}
              aria-selected={selectedSet.has(track.uid)}
              data-active={isActive || undefined}
              data-missing={missing || undefined}
              data-holding={isActive && holding !== null ? true : undefined}
              style={{ top }}
              draggable
              onDragStart={(event) => onDragStart(event, index)}
              onClick={(event) => onRowClick(event, index)}
              onDoubleClick={() => onDoubleClick(index)}
              onContextMenu={(event) => onRowContext(event, index)}
            >
              {columns.map((column, at) => (
                <div key={column.id} id={cellId(index, at)} role="gridcell" className="lib-td" data-col={column.id} data-align={columnSpec(column.id).align} data-focus={isActive && activeColumn === at ? true : undefined} aria-colindex={at + 1}>
                  {renderCell(track, column.id)}
                </div>
              ))}
              <div id={cellId(index, columns.length)} role="gridcell" className="lib-td" data-col="load" data-focus={isActive && activeColumn === columns.length ? true : undefined} aria-colindex={columnCount}>
                {loadCell(track)}
              </div>
              {isActive && holding !== null ? <HoldRing /> : null}
            </div>
          );
        })}
      </div>
    </div>
  );
}

function HeaderButton({ label, short, sortable, focus, order, dir, onFocus, onSort, onMove, onResize }: {
  label: string; short: string | undefined; sortable: boolean; focus: boolean; order: number; dir: "ascending" | "descending" | undefined;
  onFocus: () => void; onSort: (additive: boolean) => void; onMove: (by: number) => void; onResize: ((by: number) => void) | null;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    event.stopPropagation();
    const by = event.key === "ArrowLeft" ? -1 : 1;
    if (event.altKey && onResize) onResize(by * (event.shiftKey ? 32 : 8));
    else {
      onMove(by);
      const next = by < 0 ? ref.current?.closest(".lib-th")?.previousElementSibling : ref.current?.closest(".lib-th")?.nextElementSibling;
      next?.querySelector<HTMLButtonElement>("button")?.focus();
    }
  };
  const words = short === "" ? <span className="visually-hidden">{label}</span> : <><span className="lib-th-long">{label}</span>{short ? <span className="lib-th-short" aria-hidden="true">{short}</span> : null}</>;
  return (
    <button
      ref={ref}
      type="button"
      className="lib-th-label"
      tabIndex={focus ? 0 : -1}
      aria-disabled={!sortable || undefined}
      aria-label={sortable ? `${label}${dir ? `, sorted ${dir}` : ""}. Sort` : label}
      title={sortable ? `${label}: click to sort, Shift+click to add a second order${onResize ? "; Alt+←/→ resizes" : ""}` : label}
      onFocus={onFocus}
      onKeyDown={onKeyDown}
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
