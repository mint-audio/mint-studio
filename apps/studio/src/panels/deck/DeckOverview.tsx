import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import type { Workspace } from "../../bridge/control";
import type { DeckId } from "../../bridge/engine";
import type { StoredCue } from "../../bridge/library";
import type { MixWaveform, StemsWaveform } from "../../bridge/waveformV2";
import { DECK_LETTER, formatTime } from "../../components/format";
import { alpha, usePalette, type Palette } from "../../components/palette";
import { useFrame } from "../../components/useFrame";
import { fitCanvasTo } from "../../components/waveDraw";
import { drawHatch, drawSpan, xOf, type SecondsView } from "../../components/waveOverlay";
import { paintOverview, waveColours, type WaveColours } from "../../components/waveTiles";
import { useCssSize } from "../../components/waveSize";
import { useServices } from "../../services";
import { sameInputs, slotDrawInputs } from "../waveforms/drawInputs";
import { useHint } from "../../shell/hints";
import type { DeckSlot } from "../../state/studio";
import { useLaneWaveforms, type StemsEntry, type WaveEntry } from "../../components/laneData";
import { endWarningSpans, loopSpans } from "../../components/laneModel";
import { SECTION_LABEL, endLevel, deckTimes, sectionSpans } from "./deckModel";
import type { DeckAnalysis } from "./useDeckData";

/** A cue's name and where it sits, as a fraction of the track. */
interface Mark {
  readonly key: string;
  readonly at: number;
  readonly text: string;
  readonly kind: "hot" | "memory";
  readonly colour: string | null;
  readonly index: number | null;
}

function marksOf(slot: DeckSlot, stored: readonly StoredCue[], duration: number): readonly Mark[] {
  if (duration <= 0) return [];
  const hot = Object.entries(slot.cues).map(([index, seconds]) => {
    const saved = stored.find((cue) => cue.kind === "hot" && cue.index === Number(index));
    return { key: `hot-${index}`, at: seconds / duration, text: saved?.name ? `${index} ${saved.name}` : index, kind: "hot" as const, colour: saved?.colour ?? null, index: Number(index) };
  });
  const memory = stored
    .filter((cue) => cue.kind === "memory")
    .map((cue) => ({ key: cue.uid, at: cue.position_ms / 1000 / duration, text: cue.name || "Memory", kind: "memory" as const, colour: cue.colour, index: null }));
  return [...hot, ...memory].filter((mark) => mark.at >= 0 && mark.at <= 1).sort((a, b) => a.at - b.at);
}

const ready = <T,>(entry: WaveEntry<T> | StemsEntry | null): T | null => (entry?.state === "ready" ? (entry as { readonly data: T }).data : null);

const coloursOf = new WeakMap<Palette, WaveColours>();
function colours(palette: Palette): WaveColours {
  let known = coloursOf.get(palette);
  if (!known) {
    known = waveColours(palette);
    coloursOf.set(palette, known);
  }
  return known;
}

/** The element's width in CSS px, kept current. */
function useWidth(element: RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const target = element.current;
    if (!target || typeof ResizeObserver === "undefined") return undefined;
    const observer = new ResizeObserver(([entry]) => { if (entry) setWidth(Math.round(entry.contentRect.width)); });
    observer.observe(target);
    return () => observer.disconnect();
  }, [element]);
  return width;
}

/** A section's label at its width: the word, its first letter, or nothing (DESIGN.md, Waveforms: Sections strip). */
const sectionText = (label: string, px: number): string => (px >= label.length * 6.5 + 6 ? label : px >= 12 ? label[0]! : "");

/**
 * The whole track: sections above (kind in words, energy as fill), the waveform with the played part dimmed, loops, cues, the playhead
 * and, during the end warning, the hatched tail; cue names on top. Studio seeks a paused deck by click, drag or arrows; a playing deck
 * needs its seek controls, so a stray click never jumps audible music. Booth's overview only shows.
 */
export function DeckOverview({ deck, slot, analysis, stored, workspace }: {
  deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis; stored: readonly StoredCue[]; workspace: Workspace;
}) {
  const { studio, commands } = useServices();
  const palette = usePalette();
  const say = useHint();
  const canvas = useRef<HTMLCanvasElement>(null);
  const strip = useRef<HTMLOListElement>(null);
  const image = useRef<{ key: string; surface: OffscreenCanvas | HTMLCanvasElement } | null>(null);
  const last = useRef<readonly unknown[]>([]);
  const [hover, setHover] = useState<{ x: number; seconds: number } | null>(null);
  const stripWidth = useWidth(strip);
  const size = useCssSize(canvas);
  const letter = DECK_LETTER[deck];
  const duration = slot.transport.durationFrames / slot.transport.sampleRate;
  const hash = slot.transport.trackHash;
  const modelId = slot.transport.stems?.model_id ?? null;
  const { mix, stems } = useLaneWaveforms(hash, modelId, slot.trackUid, slot.analysis);
  const mode = stems?.state === "ready" ? "stems" : "three-band";
  const result = analysis.state === "ready" ? analysis.result : null;
  const spans = sectionSpans(result, duration);
  const marks = marksOf(slot, stored, duration);
  const studioMode = workspace === "studio";
  const canSeek = studioMode && !slot.transport.playing;
  const title = slot.track?.title ?? "the song";

  useFrame(() => {
    const element = canvas.current;
    if (!element) return;
    const current = studio.state.get().decks[deck];
    const length = current.transport.durationFrames / current.transport.sampleRate;
    const position = studio.livePosition(deck);
    const warn = endLevel(current, deckTimes(current, position).remaining) !== 0;
    const inputs = [...slotDrawInputs(current), Math.round((position / Math.max(1, length)) * size.width * 2), size.width, size.height, palette, mode, mix, stems, stored, warn];
    if (sameInputs(inputs, last.current)) return;
    last.current = inputs;
    const { width, height, ctx } = fitCanvasTo(element, size.width, size.height);
    if (!ctx) return;
    ctx.clearRect(0, 0, width, height);
    if (current.stage !== "ready" || length <= 0) return;
    const view: SecondsView = { from: 0, to: length, width, height };
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const key = `${current.transport.trackHash}|${mode}|${width}|${height}|${dpr}|${mix?.state}|${stems?.state}`;
    if (image.current?.key !== key) {
      const surface = typeof OffscreenCanvas === "undefined" ? document.createElement("canvas") : new OffscreenCanvas(1, 1);
      surface.width = Math.max(1, Math.round(width * dpr));
      surface.height = Math.max(1, Math.round(height * dpr));
      const context = surface.getContext("2d") as CanvasRenderingContext2D | null;
      if (context) {
        context.scale(dpr, dpr);
        paintOverview(context, mode, ready<MixWaveform>(mix), ready<StemsWaveform>(stems), colours(palette), width, height);
      }
      image.current = { key, surface };
    }
    ctx.drawImage(image.current.surface, 0, 0, width, height);
    for (const loop of loopSpans(current)) {
      if (loop.active || loop.index !== null) drawSpan(ctx, view, loop.from, loop.to, palette.accent, { fill: loop.active ? 0.3 : 0.12, edge: loop.active ? 0.9 : 0.4 }, palette);
    }
    const x = xOf(view, position);
    ctx.fillStyle = alpha(palette.bg, 0.55);
    ctx.fillRect(0, 0, x, height);
    if (warn) for (const tail of endWarningSpans(current, length)) drawHatch(ctx, xOf(view, tail.from), xOf(view, tail.to), height, alpha(palette.danger, 0.8));
    for (const [index, seconds] of Object.entries(current.cues)) {
      const saved = stored.find((cue) => cue.kind === "hot" && cue.index === Number(index));
      ctx.fillStyle = saved?.colour ?? palette.cues[(Number(index) - 1) % palette.cues.length] ?? palette.accent;
      ctx.fillRect(Math.round(xOf(view, seconds)), 0, 2, height);
    }
    ctx.fillStyle = palette.text;
    ctx.fillRect(Math.round(x) - 1, 0, 2, height);
  }, canvas);

  const secondsAt = (event: PointerEvent<HTMLCanvasElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    return Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * duration;
  };
  const lastSeek = useRef(0);
  const seek = (to: number) => {
    lastSeek.current = performance.now();
    void commands.run("deck.seek", { deck, to: { ms: Math.max(0, Math.round(to * 1000)) } });
  };
  const refuse = () => say(`Deck ${letter} is playing: pause it to seek here, or use beat jump and hot cues`);
  const onKeyDown = (event: KeyboardEvent<HTMLCanvasElement>) => {
    const step = duration * (event.shiftKey ? 0.01 : 0.05);
    const to = event.key === "ArrowLeft" ? studio.livePosition(deck) - step : event.key === "ArrowRight" ? studio.livePosition(deck) + step : event.key === "Home" ? 0 : null;
    if (to === null) return;
    event.preventDefault();
    if (canSeek) seek(Math.min(duration, to));
    else refuse();
  };

  const position = studio.livePosition(deck);
  const wave = studioMode ? (
    <canvas
      ref={canvas}
      className="deck-overview-canvas"
      role="slider"
      tabIndex={0}
      aria-label={`Position in ${title}, deck ${letter}`}
      aria-disabled={canSeek ? undefined : true}
      aria-description={canSeek ? undefined : "Pause the deck to seek here"}
      aria-valuemin={0}
      aria-valuemax={Math.round(duration)}
      aria-valuenow={Math.round(position)}
      aria-valuetext={`${formatTime(position)} of ${formatTime(duration)}`}
      data-hint={canSeek ? `Click to seek deck ${letter}` : `Pause deck ${letter} to seek here`}
      data-seek={canSeek || undefined}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        if (!canSeek) { refuse(); return; }
        event.currentTarget.setPointerCapture(event.pointerId);
        seek(secondsAt(event));
      }}
      onPointerMove={(event) => {
        const at = secondsAt(event);
        setHover({ x: event.nativeEvent.offsetX, seconds: at });
        if (canSeek && event.buttons === 1 && performance.now() - lastSeek.current >= 50) seek(at);
      }}
      onPointerLeave={() => setHover(null)}
      onKeyDown={onKeyDown}
    />
  ) : (
    <canvas ref={canvas} className="deck-overview-canvas" role="img" aria-label={`Overview of ${title}, deck ${letter}`} />
  );

  return (
    <div className="deck-overview">
      <ol ref={strip} className="deck-sections" aria-label={`Sections, deck ${letter}`} data-state={analysis.state}>
        {spans.length > 0
          ? spans.map((span, at) => (
              <li
                key={at}
                className="deck-section"
                data-kind={span.kind}
                style={{ left: `${span.from * 100}%`, width: `${Math.max(0, span.to - span.from) * 100}%`, "--energy": span.energy } as CSSProperties}
                title={`${SECTION_LABEL[span.kind]} at ${formatTime(span.from * duration)}${span.voice ? ", vocals" : ""}`}
              >
                <span className="visually-hidden">{SECTION_LABEL[span.kind]} at {formatTime(span.from * duration)}</span>
                <span className="deck-section-name" aria-hidden="true">{sectionText(SECTION_LABEL[span.kind], (span.to - span.from) * stripWidth)}</span>
              </li>
            ))
          : <li className="deck-sections-note">{analysis.state === "pending" ? "Finding sections…" : analysis.state === "failed" ? "No sections: analysis failed" : slot.grid ? "No sections" : "No sections without a grid"}</li>}
      </ol>
      <div className="deck-overview-wave">
        {wave}
        {hover ? <span className="deck-overview-hover" style={{ left: hover.x }} aria-hidden="true">{formatTime(hover.seconds)}</span> : null}
        <ol className="deck-marks" aria-label={`Cue names, deck ${letter}`}>
          {marks.map((mark, at) => {
            const next = marks[at + 1]?.at ?? 1;
            return (
              <li
                key={mark.key}
                className="deck-mark"
                data-kind={mark.kind}
                data-cue={mark.index === null ? undefined : ((mark.index - 1) % 8) + 1}
                style={{ left: `${mark.at * 100}%`, maxWidth: `${Math.max(1.5, (next - mark.at) * 100)}%`, ...(mark.colour ? { "--mark": mark.colour } : {}) } as CSSProperties}
                title={`${mark.kind === "hot" ? "Hot cue" : "Memory cue"} ${mark.text} at ${formatTime(mark.at * duration)}`}
              >
                {mark.text}
              </li>
            );
          })}
        </ol>
      </div>
    </div>
  );
}
