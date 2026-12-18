import { HOLD_MS } from "@mint-studio/ui";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type DragEvent, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";
import { PAD_INDICES, type PadIndex } from "../../bridge/engine";
import type { LibraryClip, Uid } from "../../bridge/library";
import { gainDb } from "../../components/format";
import { TRACK_MIME } from "../../components/trackDrag";
import { useFrame } from "../../components/useFrame";
import { useServices, useStore, useStudio } from "../../services";
import { useHint } from "../../shell/hints";
import { padKey, type PadKey as CellKey } from "../../state/pads";
import { CLIP_MIME, PAD_MIME, usePadActions } from "./clipDrag";
import { playedFor } from "./padActions";
import { Pad, type WaitProgress } from "./Pad";
import { PadIcon } from "./PadIcon";
import {
  beatsUntil, blinkOn, countdownText, focusable, gridColumns, isBusy, keyForPad, moveCursor, padForKey, padLook, padName, passBeat, passFraction,
  type ColumnId, type Cursor, type PadAt,
} from "./padModel";
import { clipWave, libraryLists, padAnchors, padView, type Wave } from "./padView";

const cellId = (row: number, col: ColumnId) => `${row}:${col}`;
/** The screen-reader names of the row control columns' headers; the first also says what the stop column is. */
const CONTROL_HEADER: Readonly<Record<Exclude<ColumnId, number>, string>> = { stop: "Row controls: stop", mute: "Mute", cue: "Headphone cue", gain: "Level" };

/**
 * What the frame loop last wrote to each node, so it touches the DOM only when a value changes: an unchanged write still invalidates
 * style and layout, and at 60 writes a second on 64 pads and 8 meters that is most of the main thread.
 */
const written = new WeakMap<Element, Map<string, string>>();
function write(node: Element, key: string, value: string, apply: () => void): void {
  let seen = written.get(node);
  if (!seen) {
    seen = new Map();
    written.set(node, seen);
  }
  if (seen.get(key) === value) return;
  seen.set(key, value);
  apply();
}
const ROW_GAIN_STEP = 0.05;
const clampGain = (gain: number) => Math.round(Math.max(0, Math.min(1.5, gain)) * 100) / 100;

function RowGain({ row, tabbable, cellRef, onFocusCell }: { row: PadIndex; tabbable: boolean; cellRef: (element: HTMLElement | null) => void; onFocusCell: () => void }) {
  const actions = usePadActions();
  const gain = useStudio((state) => Number(state.controls[`row.${row}.gain`] ?? 1));
  const drag = useRef<{ y: number; gain: number } | null>(null);
  // The grid's widget mode for this cell: arrows move between cells until Enter hands them to the level; Enter or Esc gives them back.
  const [editing, setEditing] = useState(false);
  const set = (next: number) => {
    const value = clampGain(next);
    if (value !== gain) actions.rowGain(row, value);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    const step = ROW_GAIN_STEP * (event.shiftKey ? 4 : event.altKey ? 0.2 : 1);
    const up = event.key === "PageUp" || event.key === "+" || event.key === "=" || (editing && (event.key === "ArrowUp" || event.key === "ArrowRight"));
    const down = event.key === "PageDown" || event.key === "-" || (editing && (event.key === "ArrowDown" || event.key === "ArrowLeft"));
    if (up) set(gain + step);
    else if (down) set(gain - step);
    else if (event.key === "Delete" || event.key === "Backspace") set(1);
    else if (event.key === "Enter" || (editing && event.key === "Escape")) setEditing(!editing && event.key === "Enter");
    else return;
    event.preventDefault();
    event.stopPropagation();
  };
  return (
    <div role="gridcell" className="pad-row-cell">
      <div
        ref={cellRef}
        className="pad-gain"
        role="slider"
        tabIndex={tabbable ? 0 : -1}
        aria-label={`Row ${row} level`}
        aria-valuemin={0}
        aria-valuemax={1.5}
        aria-valuenow={gain}
        aria-valuetext={`Row ${row}, ${gainDb(gain)}`}
        aria-keyshortcuts="Enter PageUp PageDown"
        data-editing={editing || undefined}
        data-hint={editing ? `Row ${row} level · arrows adjust, Enter or Esc returns to the grid` : `Row ${row} level · Enter, then arrows; PageUp/PageDown, drag or scroll`}
        onFocus={onFocusCell}
        onBlur={() => setEditing(false)}
        onKeyDown={onKeyDown}
        onPointerDown={(event: PointerEvent<HTMLDivElement>) => {
          event.currentTarget.setPointerCapture?.(event.pointerId);
          drag.current = { y: event.clientY, gain };
        }}
        onPointerMove={(event) => {
          if (drag.current && event.buttons === 1) set(drag.current.gain + ((drag.current.y - event.clientY) / 120) * 1.5);
        }}
        onPointerUp={() => { drag.current = null; }}
        onDoubleClick={() => set(1)}
        onWheel={(event: WheelEvent) => {
          if (event.deltaY !== 0) set(gain + (event.deltaY < 0 ? ROW_GAIN_STEP : -ROW_GAIN_STEP));
        }}
      >
        <span className="pad-gain-fill" style={{ height: `${(gain / 1.5) * 100}%` }} />
        <span className="pad-gain-text">{gainDb(gain).replace(" dB", "")}</span>
      </div>
    </div>
  );
}

function RowToggle({ row, kind, tabbable, cellRef, onFocusCell }: { row: PadIndex; kind: "mute" | "cue"; tabbable: boolean; cellRef: (element: HTMLElement | null) => void; onFocusCell: () => void }) {
  const actions = usePadActions();
  const on = useStudio((state) => state.controls[`row.${row}.${kind}`] === true);
  const label = kind === "mute" ? `Mute row ${row}` : `Cue row ${row}`;
  return (
    <div role="gridcell" className="pad-row-cell">
      <button
        ref={cellRef}
        type="button"
        className={`pad-row-button pad-row-${kind}`}
        tabIndex={tabbable ? 0 : -1}
        aria-pressed={on}
        aria-label={label}
        data-command={kind === "mute" ? "grid.row.mute" : "grid.row.cue"}
        data-hint={kind === "mute" ? `${label} (master only; cue still hears it)` : `${label} in the headphones`}
        onFocus={onFocusCell}
        onClick={() => (kind === "mute" ? actions.rowMute(row, !on) : actions.rowCue(row, !on))}
      >
        <PadIcon name={kind} size={16} />
      </button>
    </div>
  );
}

export interface PadGridProps {
  readonly studio: boolean;
  /** Opens the settings popover of a pad (Studio). */
  readonly onSettings: (pad: PadAt, focusName: boolean) => void;
  /** Opens the clip drawer for an empty pad pressed in Studio. */
  readonly onEmptyPad: (pad: PadAt) => void;
  readonly captureAvailable: boolean;
  /** Only the row stop stays left of the pads (the Studio clip browser is open in a narrow panel). */
  readonly folded: boolean;
}

/**
 * The 8 × 8 grid as an ARIA grid (DESIGN.md, Pad grid keyboard and screen reader): a header row of column launch buttons, then per row its
 * controls and eight pads. One tab stop; arrows, Home, End and Ctrl+Home/End move; the pad keys launch, stop and capture.
 */
export function PadGrid({ studio: isStudio, onSettings, onEmptyPad, captureAvailable, folded }: PadGridProps) {
  const services = useServices();
  const { studio, analysis, library } = services;
  const actions = usePadActions();
  const say = useHint();
  const viewStore = padView(studio);
  const view = useStore(viewStore, (state) => state);
  const pads = useStudio((state) => state.pads);
  const quantize = useStudio((state) => state.controls["grid.quantize"]);
  const clipList = libraryLists(library).clips;
  const clips = useStore(clipList.state, (state) => state);
  useEffect(() => clipList.use(), [clipList]);
  const byUid = useMemo(() => new Map((clips.state === "ready" ? clips.value : []).map((clip) => [clip.uid, clip])), [clips]);
  const [waves, setWaves] = useState<ReadonlyMap<Uid, Wave>>(new Map());
  const [deleting, setDeleting] = useState<CellKey | null>(null);
  const deleteTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const columns = useMemo(() => gridColumns(isStudio, folded), [isStudio, folded]);
  const cursor: Cursor = columns.includes(view.cursor.col) ? view.cursor : { row: view.cursor.row === 0 ? 1 : view.cursor.row, col: "stop" };
  const cells = useRef(new Map<string, HTMLElement>());
  const root = useRef<HTMLDivElement>(null);
  const pressed = useRef<PadAt | null>(null);
  const keyed = useRef(new Map<string, PadAt>());
  const latest = useRef({ view, pads, byUid, isStudio, captureAvailable });
  latest.current = { view, pads, byUid, isStudio, captureAvailable };

  // Mini waveforms of the clips on pads, read once per clip.
  useEffect(() => {
    let live = true;
    const wanted = new Set<Uid>();
    for (const cell of Object.values(pads)) if (cell.clip && !waves.has(cell.clip)) wanted.add(cell.clip);
    for (const uid of wanted) {
      const clip = byUid.get(uid);
      if (!clip) continue;
      void clipWave(analysis, clip).then((wave) => {
        if (live) setWaves((all) => (all.has(uid) ? all : new Map(all).set(uid, wave)));
      });
    }
    return () => { live = false; };
  }, [analysis, byUid, pads, waves]);

  useEffect(() => () => {
    if (deleteTimer.current) clearTimeout(deleteTimer.current);
  }, []);

  const register = useCallback((id: string) => (element: HTMLElement | null) => {
    if (element) cells.current.set(id, element);
    else cells.current.delete(id);
  }, []);
  const refs = useMemo(() => {
    const out = new Map<string, (element: HTMLElement | null) => void>();
    for (const row of [0, ...PAD_INDICES]) for (const col of gridColumns(true)) out.set(cellId(row, col), register(cellId(row, col)));
    for (const row of PAD_INDICES) out.set(`meter:${row}`, register(`meter:${row}`));
    return out;
  }, [register]);

  const goTo = useCallback((next: Cursor) => {
    viewStore.update((state) => ({ ...state, cursor: next, ...(next.row !== 0 && typeof next.col === "number" ? { focus: { row: next.row, column: next.col } } : {}) }));
    cells.current.get(cellId(next.row, next.col))?.focus();
  }, [viewStore]);

  const focusCell = useCallback((next: Cursor) => {
    const current = viewStore.get();
    if (current.cursor.row === next.row && current.cursor.col === next.col) return;
    viewStore.update((state) => ({ ...state, cursor: next, ...(next.row !== 0 && typeof next.col === "number" ? { focus: { row: next.row, column: next.col } } : {}) }));
  }, [viewStore]);

  const onFocusPad = useCallback((row: PadIndex, column: PadIndex) => focusCell({ row, col: column }), [focusCell]);

  /** A press on a pad (pointer down, Space/Enter down, a mapped key): capture target, empty-pad help, or `clip.launch` press. */
  const press = useCallback((pad: PadAt) => {
    const { view: current, pads: cells2, isStudio: inStudio } = latest.current;
    const cell = cells2[padKey(pad.row, pad.column)];
    if (current.wait && current.wait.row === pad.row && current.wait.column === pad.column) {
      actions.cancelWait();
      return;
    }
    if (current.capturing) {
      actions.captureInto(pad);
      return;
    }
    if (cell.pending) return;
    if (cell.state === "empty") {
      if (inStudio) onEmptyPad(pad);
      else say("Empty pad: drop a clip on it or capture from a deck");
      return;
    }
    pressed.current = pad;
    actions.launch(pad, "press");
  }, [actions, onEmptyPad, say]);

  /** The matching release: only gate pads act on it (the engine ignores the rest), so only they send it. */
  const release = useCallback((pad: PadAt) => {
    const cell = latest.current.pads[padKey(pad.row, pad.column)];
    if (cell.mode === "gate") actions.launch(pad, "release");
  }, [actions]);

  const onPress = useCallback((row: PadIndex, column: PadIndex, event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    press({ row, column });
  }, [press]);

  const onRelease = useCallback((row: PadIndex, column: PadIndex) => {
    const down = pressed.current;
    if (!down || down.row !== row || down.column !== column) return;
    pressed.current = null;
    release(down);
  }, [release]);

  const onDrop = useCallback((row: PadIndex, column: PadIndex, event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    const data = event.dataTransfer;
    const clip = data.getData(CLIP_MIME);
    const moved = data.getData(PAD_MIME);
    if (clip) actions.dropClip({ row, column }, clip);
    else if (moved && latest.current.isStudio) {
      const [fromRow, fromColumn] = moved.split(".").map(Number) as [PadIndex, PadIndex];
      void actions.move({ row: fromRow, column: fromColumn }, { row, column });
    } else if (data.types.includes(TRACK_MIME)) say("Load it on a deck and capture, or drop a clip");
  }, [actions, say]);

  const onDragStart = useCallback((row: PadIndex, column: PadIndex, event: DragEvent<HTMLDivElement>) => {
    const cell = latest.current.pads[padKey(row, column)];
    if (!latest.current.isStudio || !cell.clip || isBusy(cell)) {
      event.preventDefault();
      if (isBusy(cell)) say("Stop the pad first: a playing pad cannot move");
      return;
    }
    event.dataTransfer.setData(PAD_MIME, `${row}.${column}`);
    event.dataTransfer.effectAllowed = "move";
  }, [say]);

  const onSettingsPad = useCallback((row: PadIndex, column: PadIndex) => onSettings({ row, column }, false), [onSettings]);
  const onConfirm = useCallback(() => actions.confirmStaged(), [actions]);
  const onCancel = useCallback(() => say("Hold to replace the pad; Esc cancels"), [say]);

  const cancelDelete = () => {
    if (deleteTimer.current) clearTimeout(deleteTimer.current);
    deleteTimer.current = null;
    setDeleting(null);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.defaultPrevented) return;
    const target = event.target as HTMLElement;
    const ctrl = event.ctrlKey || event.metaKey;
    const onPad = target.getAttribute("role") === "gridcell" && target.dataset.row !== undefined;
    // The pad under focus is the event's own target: never a render behind it.
    const pad: PadAt = onPad ? { row: Number(target.dataset.row) as PadIndex, column: Number(target.dataset.column) as PadIndex } : viewStore.get().focus;
    const done = () => { event.preventDefault(); event.stopPropagation(); };

    const current = viewStore.get();
    const here = columns.includes(current.cursor.col) ? current.cursor : cursor;
    if (event.key === "Escape" && (current.staged || current.capturing || current.wait)) {
      if (current.staged) actions.cancelStaged();
      else if (current.capturing) actions.armCapture(false);
      else actions.cancelWait();
      done();
      return;
    }
    if (ctrl && event.key === ".") {
      actions.stopAll();
      done();
      return;
    }
    if (onPad && event.altKey && !ctrl && event.code === "KeyC") {
      if (captureAvailable) actions.captureInto(pad);
      else say("This engine cannot capture clips");
      done();
      return;
    }
    if (onPad && event.altKey && isStudio && event.key.startsWith("Arrow")) {
      const to = moveCursor(here, event.key, false, columns);
      if (to && to.row !== 0 && typeof to.col === "number") void actions.move(pad, { row: to.row, column: to.col });
      done();
      return;
    }
    const moved = event.altKey ? null : moveCursor(here, event.key, ctrl, columns);
    if (moved) {
      if (focusable(moved)) goTo(moved);
      done();
      return;
    }
    if (onPad && (event.key === "Enter" || event.key === " ") && !event.altKey) {
      if (event.shiftKey && event.key === "Enter") actions.stopRow(pad.row);
      else if (ctrl && event.key === "Enter") actions.launchColumn(pad.column);
      else if (!event.repeat) press(pad);
      done();
      return;
    }
    if (onPad && isStudio && (event.key === "F2" || event.key === "ContextMenu" || (event.shiftKey && event.key === "F10"))) {
      const cell = studio.state.get().pads[padKey(pad.row, pad.column)];
      if (cell.state === "empty") say("Empty pad: nothing to set");
      else onSettings(pad, event.key === "F2");
      done();
      return;
    }
    if (onPad && (event.key === "Delete" || event.key === "Backspace") && !ctrl) {
      const cell = studio.state.get().pads[padKey(pad.row, pad.column)];
      done();
      if (cell.state === "empty" || event.repeat) return;
      if (isBusy(cell)) {
        say("Stop the pad first");
        return;
      }
      if (isStudio) {
        actions.unload(pad);
        return;
      }
      setDeleting(padKey(pad.row, pad.column));
      deleteTimer.current = setTimeout(() => {
        deleteTimer.current = null;
        setDeleting(null);
        actions.unload(pad);
      }, HOLD_MS);
      return;
    }
    if (current.keys !== "off" && !ctrl && !event.altKey) {
      const mapped = padForKey(current.keys, event.code, event.shiftKey, current.focus);
      if (mapped) {
        done();
        if (event.repeat || keyed.current.has(event.code)) return;
        keyed.current.set(event.code, mapped);
        press(mapped);
      }
    }
  };

  const onKeyUp = (event: KeyboardEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement;
    const onPad = target.getAttribute("role") === "gridcell" && target.dataset.row !== undefined;
    if (deleteTimer.current && (event.key === "Delete" || event.key === "Backspace")) {
      cancelDelete();
      say("Hold Delete to clear the pad");
      event.preventDefault();
      return;
    }
    if (onPad && (event.key === "Enter" || event.key === " ") && !event.defaultPrevented) {
      release({ row: Number(target.dataset.row) as PadIndex, column: Number(target.dataset.column) as PadIndex });
      event.preventDefault();
      return;
    }
    const mapped = keyed.current.get(event.code);
    if (mapped) {
      keyed.current.delete(event.code);
      release(mapped);
      event.preventDefault();
    }
  };

  // Progress rings, countdowns, the clock-locked blink and the row meters: drawn on the shared frame loop, never through React state.
  const anchors = padAnchors(studio);
  useFrame(() => {
    if (!root.current) return;
    const state = studio.state.get();
    const beat = studio.liveClockBeat();
    const bpm = state.clock?.bpm ?? 120;
    // The blink lives on the queued and stopping pads themselves, so a flip restyles those pads and not the whole grid.
    const blink = beat === null || blinkOn(beat, bpm) ? "on" : "off";
    const { byUid: catalog } = latest.current;
    for (const row of PAD_INDICES) for (const column of PAD_INDICES) {
      const key = padKey(row, column);
      const cell = state.pads[key];
      const look = padLook(cell);
      if (look !== "playing" && look !== "queued" && look !== "stopping") continue;
      const node = cells.current.get(cellId(row, column));
      if (!node) continue;
      const anchor = anchors.get(key);
      const now = beat ?? anchor?.beat ?? 0;
      const live = node.querySelector<HTMLElement>(".pad-live");
      const of = node.querySelector<HTMLElement>(".pad-live-of");
      const clip = cell.clip ? catalog.get(cell.clip) ?? null : null;
      let label: string;
      if (look === "playing") {
        const fraction = passFraction({
          positionBeats: cell.positionBeats ?? 0, beats: cell.beats ?? 0, sinceClockBeats: anchor && anchor.cell === cell ? now - anchor.beat : 0,
          followTempo: cell.followTempo !== false, clipBpm: clip?.bpm ?? null, clockBpm: bpm,
        });
        const total = Math.max(1, Math.ceil(cell.beats ?? 1));
        const at = passBeat(fraction, cell.beats ?? 1);
        const offset = (100 - fraction * 100).toFixed(1);
        const scale = fraction.toFixed(3);
        const ring = node.querySelector<SVGRectElement>(".pad-ring rect");
        if (ring) write(ring, "offset", offset, () => ring.style.setProperty("stroke-dashoffset", offset));
        const bar = node.querySelector<HTMLElement>(".pad-count > span");
        if (bar) write(bar, "scale", scale, () => bar.style.setProperty("transform", `scaleX(${scale})`));
        if (live) write(live, "text", String(at), () => { live.textContent = String(at); });
        if (of) write(of, "text", `/${total}`, () => { of.textContent = `/${total}`; });
        label = padName({ row, column, cell, clip, beat: at, countdown: null });
      } else {
        write(node, "blink", blink, () => { node.dataset.blink = blink; });
        const left = cell.atBeat === null ? 0 : beatsUntil(cell.atBeat, now);
        const span = anchor && cell.atBeat !== null ? Math.max(1e-6, cell.atBeat - anchor.beat) : 1;
        const scale = Math.max(0, Math.min(1, 1 - left / span)).toFixed(3);
        const bar = node.querySelector<HTMLElement>(".pad-count > span");
        if (bar) write(bar, "scale", scale, () => bar.style.setProperty("transform", `scaleX(${scale})`));
        const text = countdownText(left);
        if (live) write(live, "text", text, () => { live.textContent = text; });
        if (of) write(of, "text", "", () => { of.textContent = ""; });
        label = padName({ row, column, cell, clip, beat: null, countdown: Math.ceil(left - 1e-6) });
      }
      write(node, "label", label, () => node.setAttribute("aria-label", label));
    }
    const meter = studio.meter.get();
    for (const row of PAD_INDICES) {
      const bar = cells.current.get(`meter:${row}`);
      if (!bar) continue;
      const peak = meter?.rows[row];
      // Levels to the nearest 1 %: finer steps are invisible on a 3 px bar and would restyle it every frame.
      const level = (Math.round(Math.min(1, Math.max(peak?.[0] ?? 0, peak?.[1] ?? 0)) * 100) / 100).toFixed(2);
      const clipped = (peak?.[0] ?? 0) > 1 || (peak?.[1] ?? 0) > 1 ? "true" : "false";
      write(bar, "level", level, () => { bar.style.transform = `scaleX(${level})`; });
      write(bar, "clip", clipped, () => { bar.dataset.clip = clipped; });
    }
  }, root);

  const activeRows = useMemo(() => new Set(PAD_INDICES.filter((row) => PAD_INDICES.some((column) => isBusy(pads[padKey(row, column)])))), [pads]);
  const loadedColumns = useMemo(() => new Set(PAD_INDICES.filter((column) => PAD_INDICES.some((row) => pads[padKey(row, column)].state !== "empty"))), [pads]);
  const rowControls = columns.filter((col): col is Exclude<ColumnId, number> => typeof col !== "number");
  const tabbable = (row: number, col: ColumnId) => cursor.row === row && cursor.col === col;
  const naming = clips.state === "pending";
  const wait = view.wait;
  const waitDone = useStudio((state) => (wait ? Math.max(0, Math.min(wait.choice.bars, wait.choice.bars - (wait.until - (playedFor(state.decks[wait.deck]) ?? 0)))) : null));
  const waitProgress: WaitProgress | null = useMemo(() => (wait && waitDone !== null ? { done: waitDone, bars: wait.choice.bars } : null), [wait, waitDone]);

  return (
    <div
      ref={root}
      className="pad-grid"
      role="grid"
      aria-label="Pad grid"
      aria-rowcount={PAD_INDICES.length + 1}
      aria-colcount={columns.length}
      data-variant={isStudio ? "studio" : "booth"}
      data-folded={folded || undefined}
      data-capturing={view.capturing || undefined}
      data-quantize={typeof quantize === "string" ? quantize : "bar"}
      style={{ "--row-controls": rowControls.length } as CSSProperties}
      onKeyDown={onKeyDown}
      onKeyUp={onKeyUp}
      onBlur={(event) => {
        if (deleteTimer.current && !event.currentTarget.contains(event.relatedTarget as Node | null)) cancelDelete();
      }}
    >
      <div role="row" className="pad-grid-row pad-grid-head">
        {rowControls.map((control) => (
          <div key={control} role="columnheader" className="pad-corner">
            <span className="visually-hidden">{CONTROL_HEADER[control]}</span>
          </div>
        ))}
        {PAD_INDICES.map((column) => (
          <div key={column} role="columnheader" className="pad-column-head">
            <button
              ref={refs.get(cellId(0, column))}
              type="button"
              className="pad-column-launch"
              tabIndex={tabbable(0, column) ? 0 : -1}
              aria-label={`Launch column ${column}`}
              data-command="grid.column.launch"
              data-hint={`Launch column ${column}${loadedColumns.has(column) ? "" : " (no clips in it)"}`}
              data-empty={!loadedColumns.has(column) || undefined}
              onFocus={() => focusCell({ row: 0, col: column })}
              onClick={() => actions.launchColumn(column)}
            >
              <PadIcon name="column" size={12} />
              <span>{column}</span>
            </button>
          </div>
        ))}
      </div>
      {PAD_INDICES.map((row) => (
        <div key={row} role="row" className="pad-grid-row" data-active={activeRows.has(row) || undefined}>
          <div role="rowheader" className="pad-row-cell pad-row-head">
            <button
              ref={refs.get(cellId(row, "stop"))}
              type="button"
              className="pad-row-stop"
              tabIndex={tabbable(row, "stop") ? 0 : -1}
              aria-label={`Stop row ${row}`}
              data-command="grid.row.stop"
              data-hint={`Stop row ${row} at the next ${typeof quantize === "string" && quantize !== "off" ? "boundary" : "block"} · Shift+Enter on a pad`}
              onFocus={() => focusCell({ row, col: "stop" })}
              onClick={() => actions.stopRow(row)}
            >
              <span className="pad-row-number">{row}</span>
              <PadIcon name="stop" size={11} />
              <span className="pad-row-meter" aria-hidden="true"><span ref={refs.get(`meter:${row}`)} /></span>
            </button>
          </div>
          {folded ? null : <RowToggle row={row} kind="mute" tabbable={tabbable(row, "mute")} cellRef={refs.get(cellId(row, "mute"))!} onFocusCell={() => focusCell({ row, col: "mute" })} />}
          {folded ? null : <RowToggle row={row} kind="cue" tabbable={tabbable(row, "cue")} cellRef={refs.get(cellId(row, "cue"))!} onFocusCell={() => focusCell({ row, col: "cue" })} />}
          {isStudio && !folded ? <RowGain row={row} tabbable={tabbable(row, "gain")} cellRef={refs.get(cellId(row, "gain"))!} onFocusCell={() => focusCell({ row, col: "gain" })} /> : null}
          {PAD_INDICES.map((column) => {
            const key = padKey(row, column);
            const cell = pads[key];
            const clip: LibraryClip | null = cell.clip ? byUid.get(cell.clip) ?? null : null;
            const staged = view.staged !== null && view.staged.row === row && view.staged.column === column;
            return (
              <Pad
                key={column}
                row={row}
                column={column}
                cell={cell}
                clip={clip}
                wave={clip ? waves.get(clip.uid) : null}
                naming={naming}
                tabbable={tabbable(row, column)}
                keyLabel={keyForPad(view.keys, { row, column }, view.focus)}
                capturing={view.captures[key] === true}
                wait={view.wait !== null && view.wait.row === row && view.wait.column === column ? waitProgress : null}
                armed={view.capturing}
                staged={staged}
                holding={deleting === key}
                draggable={isStudio && cell.clip !== null && !isBusy(cell)}
                cellRef={refs.get(cellId(row, column))!}
                onPress={onPress}
                onRelease={onRelease}
                onFocusPad={onFocusPad}
                onConfirm={onConfirm}
                onCancel={onCancel}
                onDrop={onDrop}
                onDragStart={onDragStart}
                onSettings={isStudio ? onSettingsPad : null}
              />
            );
          })}
        </div>
      ))}
    </div>
  );
}
