import { useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { formatTime } from "../../components/format";
import { usePalette } from "../../components/palette";
import { useFrame } from "../../components/useFrame";
import { beatAt } from "../../components/waveDraw";
import { useServices } from "../../services";
import { drawBarLines, drawSectionSpans, drawWave, type Box } from "./draw";
import { barTime, blockAt, blockSpan, sectionAt, starts, totalBars, type Block, type SectionSpan, type Span } from "./model";
import { stepSelection } from "./selection";
import { useCanvasPaint, useWidth } from "./useCanvas";
import type { EditorTrack, Wave } from "./useEditorData";

const RULER = 18;
/** Each region's top row, under its label: the grip that drags the region to a new place. Below it a drag selects bars. */
const GRIP = 21;
const BAND = 14;
/** Where the region's waveform starts, under the ruler, the label row and the section band. */
const WAVE_TOP = RULER + GRIP + BAND + 2;

export interface RegionStripProps {
  readonly track: EditorTrack;
  readonly blocks: readonly Block[];
  readonly wave: Wave;
  /** The source's sections as the edit plays them (`timelineSections`). */
  readonly sections: readonly SectionSpan[];
  readonly cursor: number;
  readonly selection: Span | null;
  /** Where the bars selected on the source ruler play on the timeline (only while that is the active selection). */
  readonly echoes: readonly Span[];
  /** The deck plays exactly these regions, so the timeline playhead is meaningful. */
  readonly live: boolean;
  /** `announce` is false while a drag is still moving: the editor says where the cursor and selection are once it settles. */
  readonly onChange: (cursor: number, selection: Span | null, announce: boolean) => void;
  readonly onMove: (index: number, to: number) => void;
}

const barRange = (from: number, bars: number) => (bars === 1 ? `bar ${from + 1}` : `bars ${from + 1} to ${from + bars}`);

/** A region's name: where it plays on the timeline first (two regions can play the same source bars), then the source bars it plays. */
const regionName = (block: Block, at: number, index: number, count: number, seconds: number) =>
  `Region ${index + 1} of ${count}, timeline ${barRange(at, block.bars)}, source ${barRange(block.start, block.bars)}, ${block.bars} ${block.bars === 1 ? "bar" : "bars"}, ${formatTime(seconds)}`;

/** The edit list as region blocks in timeline order: a horizontal listbox with a cursor between bars and a bar selection. */
export function RegionStrip({ track, blocks, wave, sections, cursor, selection, echoes, live, onChange, onMove }: RegionStripProps) {
  const { studio } = useServices();
  const palette = usePalette();
  const { bars } = track;
  const total = totalBars(blocks);
  const begins = starts(blocks);
  const active = blockAt(blocks, cursor);
  const pct = (bar: number) => `${(bar / total) * 100}%`;

  const canvas = useCanvasPaint((ctx, width, height) => {
    const body: Box = { x: 0, y: RULER, w: width, h: height - RULER };
    const xOf = (bar: number) => (bar / total) * width;
    const waveTop = WAVE_TOP;
    blocks.forEach((block, index) => {
      const a = xOf(begins[index]!);
      const b = xOf(begins[index]! + block.bars);
      drawWave(ctx, wave, palette, { x: a + 1, y: waveTop, w: b - a - 2, h: height - waveTop - 4 }, barTime(bars, block.start), barTime(bars, block.start + block.bars), true);
    });
    drawSectionSpans(ctx, sections, palette, { x: 0, y: body.y + GRIP, w: width, h: BAND }, xOf);
    drawBarLines(ctx, total, palette, { x: 0, y: 0, w: width, h: RULER }, { x: 0, y: 0, w: width, h: RULER }, xOf);
  }, [blocks, wave, sections, palette, total, bars]);

  const surface = useRef<HTMLDivElement | null>(null);
  const listbox = useRef<HTMLDivElement | null>(null);
  const width = useWidth(surface);
  const playhead = useRef<HTMLDivElement | null>(null);
  useFrame(() => {
    const line = playhead.current;
    const host = surface.current;
    if (!line || !host) return;
    const deck = track.deck;
    const slot = deck === null ? null : studio.state.get().decks[deck];
    if (!live || deck === null || !slot || slot.stage !== "ready" || total === 0) {
      line.hidden = true;
      return;
    }
    const { transport } = slot;
    const elapsed = studio.livePosition(deck) - transport.positionFrame / transport.sampleRate;
    const beat = transport.edit
      ? transport.edit.timelineBeat + (elapsed * bars.bpm) / 60
      : beatAt(track.grid, studio.livePosition(deck)) - bars.first;
    const bar = Math.max(0, Math.min(total, beat / bars.perBar));
    line.hidden = false;
    line.style.transform = `translateX(${(bar / total) * host.clientWidth}px)`;
  }, surface);

  const [drop, setDrop] = useState<{ readonly index: number; readonly to: number } | null>(null);
  /** A press on a region: on its grip it moves the region, below it a drag selects whole bars from `anchor`. */
  const press = useRef<{ readonly mode: "move" | "select"; readonly index: number; readonly x: number; readonly anchor: number; dragging: boolean } | null>(null);

  const barAt = (clientX: number): number => {
    const box = surface.current!.getBoundingClientRect();
    return ((clientX - box.left) / Math.max(1, box.width)) * total;
  };
  /** The whole bar under the pointer, 0 to total − 1. */
  const wholeBarAt = (clientX: number): number => Math.max(0, Math.min(total - 1, Math.floor(barAt(clientX))));

  const targetAt = (clientX: number): number => {
    const bar = barAt(clientX);
    let best = 0;
    blocks.forEach((block, index) => {
      const centre = begins[index]! + block.bars / 2;
      const bestCentre = begins[best]! + blocks[best]!.bars / 2;
      if (Math.abs(centre - bar) < Math.abs(bestCentre - bar)) best = index;
    });
    return best;
  };

  const onBlockDown = (event: PointerEvent<HTMLDivElement>, index: number) => {
    if (event.button !== 0) return;
    event.stopPropagation();
    event.currentTarget.setPointerCapture?.(event.pointerId);
    const onGrip = (event.target as HTMLElement).closest(".editor-region-grip") !== null;
    press.current = { mode: onGrip ? "move" : "select", index, x: event.clientX, anchor: wholeBarAt(event.clientX), dragging: false };
  };
  const onBlockMove = (event: PointerEvent<HTMLDivElement>) => {
    const held = press.current;
    if (!held) return;
    if (!held.dragging && Math.abs(event.clientX - held.x) < 5) return;
    held.dragging = true;
    if (held.mode === "move") {
      setDrop({ index: held.index, to: targetAt(event.clientX) });
      return;
    }
    const bar = wholeBarAt(event.clientX);
    const span = { from: Math.min(held.anchor, bar), to: Math.max(held.anchor, bar) + 1 };
    onChange(bar >= held.anchor ? span.to : span.from, span, false);
  };
  const onBlockUp = (event: PointerEvent<HTMLDivElement>, index: number) => {
    const held = press.current;
    press.current = null;
    setDrop(null);
    listbox.current?.focus();
    if (!held) return;
    if (held.dragging) {
      if (held.mode === "select") return onChange(cursor, selection, true);
      const to = targetAt(event.clientX);
      if (to !== held.index) onMove(held.index, to);
      return;
    }
    const span = blockSpan(blocks, index);
    if (event.shiftKey) onChange(span.to, stepSelection(cursor, selection, span.to), true);
    else onChange(span.from, span, true);
  };
  /** A double-click selects the section under the pointer (whole bars), as the edit plays it. */
  const onBlockDoubleClick = (event: MouseEvent<HTMLDivElement>) => {
    const span = sectionAt(sections, wholeBarAt(event.clientX), total);
    if (span) onChange(span.from, span, true);
  };
  const onRulerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const box = event.currentTarget.getBoundingClientRect();
    const bar = Math.max(0, Math.min(total, Math.round(((event.clientX - box.left) / Math.max(1, box.width)) * total)));
    listbox.current?.focus();
    onChange(bar, event.shiftKey ? stepSelection(cursor, selection, bar) : null, true);
  };

  /** Moves the cursor and selection; every other key (the operations) bubbles to the editor. */
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const primary = event.ctrlKey || event.metaKey;
    const go = (next: number) => {
      const clamped = Math.max(0, Math.min(total, next));
      onChange(clamped, event.shiftKey ? stepSelection(cursor, selection, clamped) : null, true);
      event.preventDefault();
    };
    if (!event.altKey) {
      switch (event.key) {
        case "ArrowLeft": return go(cursor - (primary ? 4 : 1));
        case "ArrowRight": return go(cursor + (primary ? 4 : 1));
        case "Home": return go(0);
        case "End": return go(total);
        case "Escape":
          if (!selection) break;
          event.preventDefault();
          return onChange(cursor, null, true);
        default:
          break;
      }
    }
  };

  const options = blocks.map((block, index) => {
    const span = { from: begins[index]!, to: begins[index]! + block.bars };
    const picked = selection
      ? span.from >= selection.from && span.to <= selection.to
      : echoes.length > 0 ? echoes.some((echo) => echo.from < span.to && echo.to > span.from) : index === active;
    const seconds = barTime(bars, block.start + block.bars) - barTime(bars, block.start);
    const px = (block.bars / total) * width;
    return (
      <div
        key={`${index}-${block.start}-${block.bars}`}
        id={`editor-region-${index}`}
        role="option"
        aria-selected={picked}
        aria-label={regionName(block, span.from, index, blocks.length, seconds)}
        title={regionName(block, span.from, index, blocks.length, seconds)}
        className="editor-region"
        data-active={(echoes.length === 0 && index === active) || undefined}
        data-dragging={drop?.index === index || undefined}
        style={{ left: pct(span.from), width: pct(block.bars) }}
        onPointerDown={(event) => onBlockDown(event, index)}
        onPointerMove={onBlockMove}
        onPointerUp={(event) => onBlockUp(event, index)}
        onPointerCancel={() => { press.current = null; setDrop(null); }}
        onDoubleClick={onBlockDoubleClick}
      >
        <span className="editor-region-grip" aria-hidden="true" title="Drag to move this region">
          {px < 34 ? null : (
            <span className="editor-region-label">
              <b>{block.bars === 1 || px < 52 ? block.start + 1 : `${block.start + 1}–${block.start + block.bars}`}</b>
              {px < 96 ? null : <span>{block.bars} {block.bars === 1 ? "bar" : "bars"}</span>}
            </span>
          )}
        </span>
      </div>
    );
  });

  const dropAt = drop ? (drop.to > drop.index ? begins[drop.to]! + blocks[drop.to]!.bars : begins[drop.to]!) : null;
  return (
    <div className="editor-strip" ref={surface}>
      <canvas ref={canvas} className="editor-strip-canvas" aria-hidden="true" />
      <div className="editor-strip-ruler" aria-hidden="true" onPointerDown={onRulerDown} />
      <div
        ref={listbox}
        className="editor-regions"
        role="listbox"
        aria-orientation="horizontal"
        aria-multiselectable="true"
        aria-label="Edit regions in timeline order"
        aria-activedescendant={`editor-region-${active}`}
        aria-keyshortcuts="ArrowLeft ArrowRight Shift+ArrowLeft Shift+ArrowRight Alt+ArrowLeft Alt+ArrowRight Control+X Control+K Control+D Control+E Delete"
        tabIndex={0}
        onKeyDown={onKeyDown}
      >
        {options}
      </div>
      {selection ? <div className="editor-strip-selection" aria-hidden="true" style={{ left: pct(selection.from), width: pct(selection.to - selection.from) }} /> : null}
      {echoes.map((echo) => (
        <div key={`${echo.from}-${echo.to}`} className="editor-strip-selection" data-echo aria-hidden="true" style={{ left: pct(echo.from), width: pct(echo.to - echo.from) }} />
      ))}
      {/* The cursor leaves the label row and the section band clear, so it never cuts a region's bars or a section's name. */}
      <div className="editor-strip-cursor" aria-hidden="true" style={{ left: pct(cursor), "--cursor-gap-from": `${RULER}px`, "--cursor-gap-to": `${WAVE_TOP}px` } as CSSProperties} />
      {dropAt === null ? null : <div className="editor-strip-drop" aria-hidden="true" style={{ left: pct(dropAt) }} />}
      <div ref={playhead} className="editor-playhead editor-playhead-strip" aria-hidden="true" hidden />
    </div>
  );
}
