import { useMemo, useRef, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { usePalette } from "../../components/palette";
import { useFrame } from "../../components/useFrame";
import { useServices } from "../../services";
import { barScale, drawBarLines, drawSections, drawSpan, drawUnused, drawWave, timeScale, type Box } from "./draw";
import { barAtTime, sectionAt, sourceLabel, sourceSections, type Block, type Span } from "./model";
import { useCanvasPaint } from "./useCanvas";
import type { EditorTrack, Wave } from "./useEditorData";
import { stepSelection } from "./selection";

const RULER = 18;
const SECTIONS = 16;

export interface SourceViewProps {
  readonly track: EditorTrack;
  readonly blocks: readonly Block[] | null;
  /** The region the timeline cursor is in: its source bars are outlined. */
  readonly active: Block | null;
  readonly wave: Wave;
  readonly cursor: number;
  readonly selection: Span | null;
  /** `announce`: a pointer gesture settled, so the editor says what is selected (the slider's value text speaks for the keys). */
  readonly onChange: (cursor: number, selection: Span | null, announce: boolean) => void;
  /** Enter on the ruler: insert the selected source bars at the timeline cursor. */
  readonly onInsert: () => void;
}

/** The beat ruler in bars over the source waveform: a slider over source bars, with a selection to insert into the edit. */
export function SourceView({ track, blocks, active, wave, cursor, selection, onChange, onInsert }: SourceViewProps) {
  const { studio } = useServices();
  const palette = usePalette();
  const { bars, duration } = track;
  const used = useMemo(() => {
    const out = Array.from({ length: bars.count }, () => blocks === null);
    for (const block of blocks ?? []) for (let bar = block.start; bar < block.start + block.bars; bar += 1) out[bar] = true;
    return out;
  }, [blocks, bars.count]);

  const canvas = useCanvasPaint((ctx, width, height) => {
    const ruler: Box = { x: 0, y: 0, w: width, h: RULER };
    const band: Box = { x: 0, y: RULER, w: width, h: SECTIONS };
    const body: Box = { x: 0, y: RULER + SECTIONS, w: width, h: height - RULER - SECTIONS };
    const x = timeScale({ x: 0, y: 0, w: width, h: height }, duration);
    const xBar = barScale(bars, x);
    drawWave(ctx, wave, palette, body, 0, duration);
    drawSections(ctx, track.sections, bars, palette, band, x);
    drawUnused(ctx, used, palette, { x: 0, y: band.y, w: width, h: height - band.y }, xBar);
    drawBarLines(ctx, bars.count, palette, ruler, { x: 0, y: band.y, w: width, h: height - band.y }, xBar);
    if (active) drawSpan(ctx, { from: active.start, to: active.start + active.bars }, palette, { x: 0, y: body.y, w: width, h: 3 }, xBar, 0.7);
    if (selection) drawSpan(ctx, selection, palette, body, xBar);
    // The cursor runs through the ruler and the waveform, not the section band, so it never cuts a section's name.
    const at = Math.round(xBar(Math.min(cursor, bars.count - 1)));
    ctx.fillStyle = palette.accent;
    ctx.fillRect(at, 0, 2, ruler.h);
    ctx.fillRect(at, body.y, 2, body.h);
  }, [wave, palette, used, bars, duration, track.sections, active, selection, cursor]);

  const playhead = useRef<HTMLDivElement | null>(null);
  const surface = useRef<HTMLDivElement | null>(null);
  useFrame(() => {
    const line = playhead.current;
    const host = surface.current;
    if (!line || !host) return;
    if (track.deck === null || duration <= 0) {
      line.hidden = true;
      return;
    }
    line.hidden = false;
    line.style.transform = `translateX(${(studio.livePosition(track.deck) / duration) * host.clientWidth}px)`;
  }, surface);

  const barOf = (event: PointerEvent<HTMLDivElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    return barAtTime(bars, ((event.clientX - box.left) / Math.max(1, box.width)) * duration);
  };
  const drag = useRef<number | null>(null);
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    event.currentTarget.focus();
    const bar = barOf(event);
    if (event.shiftKey) {
      onChange(bar, stepSelection(cursor, selection, bar), true);
      return;
    }
    drag.current = bar;
    onChange(bar, null, false);
  };
  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const anchor = drag.current;
    if (anchor === null) return;
    const bar = barOf(event);
    if (bar === anchor) onChange(anchor, null, false);
    else onChange(bar >= anchor ? bar + 1 : bar, bar >= anchor ? { from: anchor, to: bar + 1 } : { from: bar, to: anchor + 1 }, false);
  };
  const onPointerUp = () => {
    const dragged = drag.current !== null && selection !== null;
    drag.current = null;
    if (dragged) onChange(cursor, selection, true);
  };
  const sections = useMemo(() => sourceSections(track.sections, bars), [track.sections, bars]);
  /** A double-click selects the section under the pointer, in whole bars. */
  const onDoubleClick = (event: MouseEvent<HTMLDivElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    const span = sectionAt(sections, barAtTime(bars, ((event.clientX - box.left) / Math.max(1, box.width)) * duration), bars.count);
    if (span) onChange(span.to, span, true);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const by = event.ctrlKey || event.metaKey ? 4 : 1;
    const go = (next: number) => {
      const clamped = Math.max(0, Math.min(bars.count, next));
      onChange(clamped, event.shiftKey ? stepSelection(cursor, selection, clamped) : null, false);
    };
    switch (event.key) {
      case "ArrowLeft": go(cursor - by); break;
      case "ArrowRight": go(cursor + by); break;
      case "PageUp": go(cursor - 16); break;
      case "PageDown": go(cursor + 16); break;
      case "Home": go(0); break;
      case "End": go(bars.count); break;
      case "Enter": onInsert(); break;
      case "Escape":
        if (!selection) return;
        onChange(cursor, null, false);
        break;
      default: return;
    }
    event.preventDefault();
  };

  const shown = Math.min(cursor, bars.count - 1) + 1;
  const picked = selection ? `, ${sourceLabel({ start: selection.from, bars: selection.to - selection.from })} selected` : "";
  return (
    <div className="editor-source" ref={surface}>
      <canvas ref={canvas} className="editor-source-canvas" aria-hidden="true" />
      <div ref={playhead} className="editor-playhead" aria-hidden="true" hidden />
      <div
        className="editor-source-input"
        role="slider"
        tabIndex={0}
        aria-label="Source bars"
        aria-valuemin={1}
        aria-valuemax={bars.count}
        aria-valuenow={shown}
        aria-valuetext={`Bar ${shown} of ${bars.count}${picked}`}
        aria-keyshortcuts="Shift+ArrowLeft Shift+ArrowRight Enter"
        onKeyDown={onKeyDown}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onDoubleClick={onDoubleClick}
      />
    </div>
  );
}
