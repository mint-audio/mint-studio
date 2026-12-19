import { STATE_ICONS, type PanelState } from "@mint-studio/ui";
import { useEffect, useId, useLayoutEffect, useRef, type CSSProperties, type DragEvent, type KeyboardEvent, type PointerEvent } from "react";
import type { DeckId } from "../../bridge/engine";
import type { MixWaveform, StemsWaveform } from "../../bridge/waveformV2";
import { DECK_LETTER } from "../../components/format";
import { alpha, type Palette } from "../../components/palette";
import { TRACK_MIME, type DraggedTrack } from "../../components/trackDrag";
import { useFrame } from "../../components/useFrame";
import { fitCanvasTo } from "../../components/waveDraw";
import {
  drawFlags, drawGhost, drawGrid, drawHatch, drawPlayhead, drawSections, drawSpan, drawTriangles, gridLines, xOf, type FlagBox, type SecondsView,
} from "../../components/waveOverlay";
import { useCssSize } from "../../components/waveSize";
import { blitTiles, drawPlaceholder, paintOverview, painterFor, waveColours, type WaveColours } from "../../components/waveTiles";
import { LaneBudget, TileCache } from "../../frame/tileCache";
import { useServices, useStudio } from "../../services";
import { deckAudible } from "../../shell/audible";
import { useHint } from "../../shell/hints";
import type { DeckSlot } from "../../state/decks";
import { useProfileSettings } from "../../workspace/useProfile";
import { slotDrawInputs, sameInputs } from "./drawInputs";
import { LaneMenu } from "./LaneMenu";
import { phaseFigure, phaseOffset, phaseText } from "./phase";
import { useLaneWaveforms, useStoredCues, type StemsEntry, type WaveEntry } from "../../components/laneData";
import {
  COLOUR_LABEL, PLAYHEAD, SECTION_LABEL, beatOf, beatTime, describePosition, endWarningSpans, flagLabel, jumpBeats, laneCues, laneWindow, loopHolds,
  loopSpans, memoryCues, regionSpans, remainingSeconds, sectionSpans, snapCue, END_WARNING_SECONDS, type ColourMode, type LaneCue, type LaneRows,
} from "../../components/laneModel";

/** Every lane of the window paints into one tile cache (DESIGN.md, Canvas performance: 96 MB per window). */
const tiles = new TileCache();
const SEEK_EVERY_MS = 50;
/** Height of the sections strip above the overview (DESIGN.md, Waveforms). */
export const SECTIONS_HEIGHT = 14;

/** The `sm` text size (0.875 rem) in CSS pixels, read once: bar numbers are drawn at least this large. */
let smallText: number | null = null;
function smallTextPx(): number {
  smallText ??= Math.round((parseFloat(getComputedStyle(document.documentElement).fontSize) || 16) * 0.875);
  return smallText;
}

const paletteRevisions = new WeakMap<Palette, number>();
let paletteSerial = 0;
/** A number that changes when the theme does, for tile keys. */
function revisionOf(palette: Palette): number {
  let known = paletteRevisions.get(palette);
  if (known === undefined) {
    known = (paletteSerial += 1);
    paletteRevisions.set(palette, known);
  }
  return known;
}

const coloursOf = new WeakMap<Palette, WaveColours>();
function colours(palette: Palette): WaveColours {
  let known = coloursOf.get(palette);
  if (!known) {
    known = waveColours(palette);
    coloursOf.set(palette, known);
  }
  return known;
}

/** The mode a lane draws: the chosen one when its data exists, else stems once they exist, else three-band (DESIGN.md: the default). */
export function effectiveMode(chosen: ColourMode | undefined, stems: StemsEntry | null): ColourMode {
  const hasStems = stems?.state === "ready";
  if (chosen === "stems" && !hasStems) return "three-band";
  return chosen ?? (hasStems ? "stems" : "three-band");
}

export interface LaneProps {
  readonly deck: DeckId;
  readonly booth: boolean;
  readonly palette: Palette;
  /** Beats across the lane (shared by every lane), and the tempo they are counted at. */
  readonly beats: number;
  readonly referenceBpm: () => number;
  readonly mode: ColourMode | undefined;
  readonly onMode: (mode: ColourMode) => void;
  readonly onZoom: (direction: -1 | 1) => void;
  /** Grid rows of the detail view, the overview and the rail (CSS `grid-row`), set by the panel's layout; no overview for a strip. */
  readonly rows: LaneRows;
}

type Drag =
  | { readonly kind: "scrub"; readonly x: number; readonly from: number; readonly secondsPerPx: number; sent: number; to: number }
  | { readonly kind: "cue"; readonly index: number; readonly x: number; readonly from: number; readonly secondsPerPx: number; to: number };

const ready = <T,>(entry: WaveEntry<T> | StemsEntry | null): T | null => (entry?.state === "ready" ? (entry.data as T) : null);

/** One deck's lane: the scrolling detail view (tiles plus overlay), its sections strip and overview, its lane menu and its status. */
export function Lane({ deck, booth, palette, beats, referenceBpm, mode, onMode, onZoom, rows }: LaneProps) {
  const { studio, library, commands, view: viewStore } = useServices();
  const hint = useHint();
  const letter = DECK_LETTER[deck]!;
  const describedBy = useId();
  const detail = useRef<HTMLCanvasElement>(null);
  const overview = useRef<HTMLCanvasElement>(null);
  const slider = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  const flags = useRef<readonly FlagBox[]>([]);
  const budget = useRef(new LaneBudget());
  const lastDetail = useRef<readonly unknown[]>([]);
  const lastOverview = useRef<readonly unknown[]>([]);
  const phase = useRef<HTMLSpanElement>(null);
  const overviewImage = useRef<{ key: string; surface: OffscreenCanvas | HTMLCanvasElement } | null>(null);
  const shadow = useRef<{ transport: DeckSlot["transport"] | null; at: number }>({ transport: null, at: 0 });
  const described = useRef("");
  const detailSize = useCssSize(detail);
  const overviewSize = useCssSize(overview);
  // The Booth dimmer (DESIGN.md, Booth rules: Dimmer) lowers the waveform bodies, which are the brightest thing on screen; the playhead,
  // beat grid, cues and loops are the critical layer and keep full contrast. Read from `--studio-dim`, which the workspace sets.
  const dimLevel = useProfileSettings().dim;
  const dim = useRef(1);
  useLayoutEffect(() => {
    const element = detail.current;
    const value = element ? parseFloat(getComputedStyle(element).getPropertyValue("--studio-dim")) : NaN;
    dim.current = Number.isFinite(value) && value > 0 ? Math.min(1, value) : 1;
  }, [dimLevel, booth]);

  const slot = useStudio((state) => state.decks[deck]);
  const hash = slot.transport.trackHash;
  const modelId = slot.transport.stems?.model_id ?? null;
  const { source, mix, stems, result } = useLaneWaveforms(slot.stage === "empty" ? null : hash, modelId, slot.trackUid, slot.analysis);
  const stored = useStoredCues(library, slot.trackUid, slot.cues);
  const cues = laneCues(slot.cues, stored);
  const memories = memoryCues(stored);
  const shown = effectiveMode(mode, stems);
  const title = slot.track?.title ?? null;
  const live = slot.stage === "ready";

  const labelPx = smallTextPx();
  const cueColour = (cue: LaneCue) => cue.colour ?? palette.cues[(cue.index - 1) % palette.cues.length] ?? palette.accent;

  useFrame((now) => {
    const element = detail.current;
    if (!element) return;
    const state = studio.state.get();
    const current = state.decks[deck];
    if (shadow.current.transport !== current.transport) shadow.current = { transport: current.transport, at: now };
    const held = drag.current;
    const position = held?.kind === "scrub" ? held.to : studio.livePosition(deck);
    const range = laneWindow(position, beats, referenceBpm(), current.transport.tempoRatio);
    const inputs = [...slotDrawInputs(current), range.from, detailSize.width, detailSize.height, palette, shown, mix, stems, stored, held?.to, beats, booth, dim.current];
    if (sameInputs(inputs, lastDetail.current)) return;
    const { width, height, ctx } = fitCanvasTo(element, detailSize.width, detailSize.height);
    if (!ctx) return;
    ctx.clearRect(0, 0, width, height);
    const view: SecondsView = { from: range.from, to: range.to, width, height };
    ctx.fillStyle = alpha(palette.text, 0.07);
    ctx.fillRect(0, Math.round(height / 2), width, 1);
    if (current.stage !== "ready") {
      lastDetail.current = inputs;
      return;
    }
    const mixData = ready<MixWaveform>(mix);
    const stemsData = ready<StemsWaveform>(stems);
    const data = shown === "stems" ? stemsData : mixData;
    const paint = painterFor(shown, mixData, stemsData, colours(palette));
    let complete = true;
    if (data && paint && hash) {
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      const bins = { startBin: view.from * data.binsPerSecond, binsPerPx: ((view.to - view.from) * data.binsPerSecond) / width, width, height, bins: data.detailBins };
      budget.current.reset();
      ctx.globalAlpha = dim.current;
      complete = blitTiles(
        ctx, tiles, { trackHash: hash, kind: shown === "stems" ? "stems" : "mix", modelId: shown === "stems" ? modelId : null, colour: shown, dpr, theme: revisionOf(palette) },
        bins, paint, budget.current,
        (x, span) => {
          const peak = mixData?.overview.peak ?? null;
          if (peak && mixData) drawPlaceholder(ctx, peak, mixData.overviewBins, mixData.detailBins, bins, x, span, colours(palette).placeholder);
        },
      );
      ctx.globalAlpha = 1;
    }
    const grid = current.grid;
    if (grid) {
      const pxPerBar = (width / (view.to - view.from)) * ((60 / grid.bpm) * (grid.beats_per_bar ?? 4));
      drawGrid(ctx, gridLines(grid, view, (beat) => beatTime(grid, beat), (seconds) => beatOf(grid, seconds)), view, palette, pxPerBar, labelPx);
    }
    for (const region of regionSpans(current.edit?.regions, grid, current.transport.edit?.region ?? null)) {
      drawSpan(ctx, view, region.from, region.to, palette.muted, { fill: region.current ? 0.08 : 0.03, edge: 0.7, dashed: true, label: `R${region.number}`, labelAt: "bottom" }, palette);
    }
    for (const loop of loopSpans(current)) {
      const label = loop.index === null ? (loop.active ? "LOOP" : "loop") : `L${loop.index}`;
      drawSpan(ctx, view, loop.from, loop.to, palette.accent, { fill: loop.active ? 0.2 : loop.index === null ? 0.08 : 0.06, edge: loop.active ? 0.95 : 0.45, label }, palette);
    }
    const flagHeight = booth ? 18 : 15;
    drawTriangles(ctx, view, [...memories, ...(current.cuePoint !== null ? [current.cuePoint] : [])], alpha(palette.text, 0.85), booth ? 6 : 5);
    flags.current = drawFlags(ctx, view, cues.map((cue) => ({
      index: cue.index, seconds: held?.kind === "cue" && held.index === cue.index ? held.to : cue.seconds, label: flagLabel(cue), colour: cueColour(cue),
    })), flagHeight, palette);
    const slip = current.transport.slip;
    if (slip.on && slip.shadowBeat !== null && grid) {
      const elapsed = current.transport.playing ? Math.min(0.25, (now - shadow.current.at) / 1000) * current.transport.tempoRatio : 0;
      drawGhost(ctx, xOf(view, beatTime(grid, slip.shadowBeat) + elapsed), height, palette);
    }
    drawPlayhead(ctx, width * PLAYHEAD, height, palette);
    lastDetail.current = complete ? inputs : [];
    const duration = current.transport.durationFrames / current.transport.sampleRate;
    const text = describePosition(current, position, duration, cues);
    if (text !== described.current && slider.current) {
      described.current = text;
      slider.current.setAttribute("aria-valuetext", text);
      slider.current.setAttribute("aria-valuenow", String(Math.floor(position)));
    }
  }, detail);

  useFrame(() => {
    const element = overview.current;
    if (!element) return;
    const state = studio.state.get();
    const current = state.decks[deck];
    const duration = current.transport.durationFrames / current.transport.sampleRate;
    const position = studio.livePosition(deck);
    const remaining = remainingSeconds(current, position, duration);
    const warn = current.transport.playing && remaining <= END_WARNING_SECONDS && !loopHolds(current, position);
    const span = laneWindow(position, beats, referenceBpm(), current.transport.tempoRatio);
    const inputs = [
      ...slotDrawInputs(current), Math.round((position / Math.max(1, duration)) * overviewSize.width * 2), overviewSize.width, overviewSize.height, palette, shown,
      mix, stems, stored, warn, beats, result, booth, dim.current,
    ];
    if (sameInputs(inputs, lastOverview.current)) return;
    lastOverview.current = inputs;
    const { width, height, ctx } = fitCanvasTo(element, overviewSize.width, overviewSize.height);
    if (!ctx) return;
    ctx.clearRect(0, 0, width, height);
    if (current.stage !== "ready" || duration <= 0) {
      ctx.fillStyle = alpha(palette.text, 0.07);
      ctx.fillRect(0, height - 1, width, 1);
      return;
    }
    const sections = sectionSpans(result?.sections ?? [], current.grid, result?.grid?.beats ?? null);
    const top = sections.length > 0 ? SECTIONS_HEIGHT : 0;
    const strip: SecondsView = { from: 0, to: duration, width, height: height - top };
    if (top > 0) drawSections(ctx, { from: 0, to: duration, width, height: top - 2 }, sections.map((section) => ({ ...section, label: SECTION_LABEL[section.kind] })), palette);
    ctx.save();
    ctx.translate(0, top);
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const key = `${hash}|${shown}|${width}|${strip.height}|${dpr}|${revisionOf(palette)}|${mix?.state}|${stems?.state}`;
    if (overviewImage.current?.key !== key) {
      const surface = typeof OffscreenCanvas === "undefined" ? document.createElement("canvas") : new OffscreenCanvas(1, 1);
      surface.width = Math.max(1, Math.round(width * dpr));
      surface.height = Math.max(1, Math.round(strip.height * dpr));
      const context = surface.getContext("2d") as CanvasRenderingContext2D | null;
      if (context) {
        context.scale(dpr, dpr);
        paintOverview(context, shown, ready<MixWaveform>(mix), ready<StemsWaveform>(stems), colours(palette), width, strip.height);
      }
      overviewImage.current = { key, surface };
    }
    ctx.globalAlpha = dim.current;
    ctx.drawImage(overviewImage.current.surface, 0, 0, width, strip.height);
    ctx.globalAlpha = 1;
    for (const loop of loopSpans(current)) {
      if (loop.active || loop.index !== null) drawSpan(ctx, strip, loop.from, loop.to, palette.accent, { fill: loop.active ? 0.3 : 0.12, edge: loop.active ? 0.9 : 0.4 }, palette);
    }
    // Booth is read at arm's length: the played part is shaded harder, and cue marks and the playhead are wider and full height.
    const x = xOf(strip, position);
    ctx.fillStyle = alpha(palette.bg, booth ? 0.7 : 0.55);
    ctx.fillRect(0, 0, x, strip.height);
    if (warn) for (const tail of endWarningSpans(current, duration)) drawHatch(ctx, xOf(strip, tail.from), xOf(strip, tail.to), strip.height, alpha(palette.danger, 0.8));
    ctx.strokeStyle = alpha(palette.text, 0.45);
    ctx.lineWidth = 1;
    const a = Math.max(0, xOf(strip, span.from));
    const b = Math.min(width, xOf(strip, span.to));
    if (b - a >= 2) ctx.strokeRect(a + 0.5, 0.5, b - a - 1, strip.height - 1);
    for (const cue of cues) {
      ctx.fillStyle = cueColour(cue);
      ctx.fillRect(Math.round(xOf(strip, cue.seconds)), 0, booth ? 3 : 2, booth ? strip.height : Math.max(4, strip.height * 0.45));
    }
    ctx.fillStyle = palette.accent;
    ctx.fillRect(Math.round(x) - (booth ? 2 : 1), 0, booth ? 3 : 2, strip.height);
    ctx.restore();
  }, overview);

  // The phase meter: where this deck's beat sits against the master's, written only when the rounded figure changes.
  useFrame(() => {
    const element = phase.current;
    if (!element) return;
    const offset = phaseOffset(studio.state.get(), deck, (one) => studio.livePosition(one));
    const shown = offset === null ? "" : (Math.round(offset * 100) / 100).toFixed(2);
    if (element.dataset.offset === shown) return;
    element.dataset.offset = shown;
    element.hidden = offset === null;
    if (offset === null) return;
    element.style.setProperty("--phase", shown);
    element.dataset.near = Math.abs(offset) < 0.02 ? "true" : "false";
    element.title = phaseText(offset);
    const figure = element.querySelector<HTMLElement>(".wave-phase-value");
    if (figure) figure.textContent = phaseFigure(offset);
  }, detail);

  const seek = (to: number) => commands.run("deck.seek", { deck, to: { ms: Math.max(0, Math.round(to * 1000)) } }).then((answer) => {
    if (!answer.ok) hint(answer.error.message);
  });

  const secondsPerPx = (element: HTMLElement) => {
    const range = laneWindow(0, beats, referenceBpm(), studio.state.get().decks[deck].transport.tempoRatio);
    return (range.to - range.from) / Math.max(1, element.clientWidth);
  };

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (!live || event.button !== 0) return;
    const element = event.currentTarget;
    element.focus();
    const rect = element.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    const from = studio.livePosition(deck);
    const perPx = secondsPerPx(element);
    const flag = booth ? undefined : flags.current.find((box) => y <= box.height && x >= box.x - 3 && x <= box.x + box.width);
    element.setPointerCapture(event.pointerId);
    if (flag) {
      const at = slot.cues[flag.index] ?? from;
      drag.current = { kind: "cue", index: flag.index, x: event.clientX, from: at, secondsPerPx: perPx, to: at };
    } else drag.current = { kind: "scrub", x: event.clientX, from, secondsPerPx: perPx, sent: 0, to: from };
  };

  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const held = drag.current;
    if (!held) return;
    const moved = (event.clientX - held.x) * held.secondsPerPx;
    if (held.kind === "cue") {
      held.to = Math.max(0, held.from + moved);
      return;
    }
    held.to = Math.max(0, held.from - moved);
    const clock = performance.now();
    if (clock - held.sent >= SEEK_EVERY_MS) {
      held.sent = clock;
      void seek(held.to);
    }
  };

  const onPointerUp = () => {
    const held = drag.current;
    if (!held) return;
    drag.current = null;
    if (held.kind === "scrub") {
      void seek(held.to);
      return;
    }
    const current = studio.state.get().decks[deck];
    const to = snapCue(current.grid, held.to, current.transport.quantize);
    void commands.run("deck.hotcue.set", { deck, index: held.index, position: { ms: Math.round(to * 1000) } }).then((answer) => {
      if (!answer.ok) hint(answer.error.message);
    });
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "+" || event.key === "=") {
      event.preventDefault();
      onZoom(-1);
      return;
    }
    if (event.key === "-" || event.key === "_") {
      event.preventDefault();
      onZoom(1);
      return;
    }
    if (!live || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return;
    event.preventDefault();
    const sign = event.key === "ArrowLeft" ? -1 : 1;
    const size = jumpBeats(event);
    const run = slot.grid
      ? commands.run("deck.beat_jump", { deck, beats: sign * size })
      : commands.run("deck.seek", { deck, to: { ms: sign * size * 1000 }, relative: true });
    void run.then((answer) => {
      if (!answer.ok) hint(answer.error.message);
    });
  };

  const onOverviewClick = (event: PointerEvent<HTMLCanvasElement>) => {
    if (!live) return;
    if (booth) {
      hint(`Booth's overview only shows deck ${letter}'s song: move it with beat jump, hot cues or the waveform above`);
      return;
    }
    if (slot.transport.playing) {
      hint(`Deck ${letter} is playing: seek it with the deck's controls, so a stray click never jumps the music`);
      return;
    }
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0) return;
    const duration = slot.transport.durationFrames / slot.transport.sampleRate;
    void seek(Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * duration);
  };

  const onDrop = (event: DragEvent) => {
    const raw = event.dataTransfer.getData(TRACK_MIME);
    if (!raw) return;
    event.preventDefault();
    if (deckAudible(studio.state.get(), deck)) {
      hint(`Deck ${letter} is playing out loud: load it from the deck or the library, holding to confirm`);
      return;
    }
    const { pluginId, track } = JSON.parse(raw) as DraggedTrack;
    void studio.loadTrack(deck, pluginId, track);
  };
  const onDragOver = (event: DragEvent) => {
    if (event.dataTransfer.types.includes(TRACK_MIME)) event.preventDefault();
  };

  useEffect(() => {
    described.current = "";
  }, [slot.stage, hash]);

  const retry = live && hash && mix?.state === "failed" ? { label: "Retry the waveform", run: () => source.ensureMix(hash, slot.trackUid, true) } : null;

  const duration = slot.transport.durationFrames / slot.transport.sampleRate;
  const name = `Deck ${letter} waveform${title ? `, ${title}` : ""}`;
  const keys = booth ? "Drag to scrub. Left and Right jump 4 beats, Shift 16, Alt 1. Plus and Minus zoom." :
    "Drag to scrub, drag a cue flag to move it. Left and Right jump 4 beats, Shift 16, Alt 1. Plus and Minus or Ctrl and the wheel zoom.";

  return (
    <div className="wave-lane" role="group" aria-label={`Deck ${letter} lane`} data-deck={deck} data-stage={slot.stage}>
      <div className="wave-rail" data-strip={rows.strip ? "true" : undefined} style={{ gridRow: rows.rail } as CSSProperties} onDragOver={onDragOver} onDrop={onDrop}>
        <LaneMenu deck={deck} mode={shown} chosen={mode} stems={stems} live={live} booth={booth} retry={retry} onMode={onMode} />
      </div>
      <div className="wave-detail" data-strip={rows.strip ? "true" : undefined} style={{ gridRow: rows.detail } as CSSProperties} onDragOver={onDragOver} onDrop={onDrop}>
        <canvas ref={detail} className="wave-canvas" aria-hidden="true" />
        <div
          ref={slider}
          className="wave-surface"
          role="slider"
          tabIndex={live ? 0 : -1}
          aria-label={name}
          aria-describedby={live ? describedBy : undefined}
          aria-valuemin={0}
          aria-valuemax={Math.floor(duration)}
          aria-valuenow={0}
          aria-valuetext={live ? undefined : slot.stage === "empty" ? "No song loaded" : "Loading"}
          aria-disabled={!live}
          aria-keyshortcuts="ArrowLeft ArrowRight Shift+ArrowLeft Shift+ArrowRight Alt+ArrowLeft Alt+ArrowRight + -"
          data-hint={live ? keys : `Deck ${letter}: drop a song here to load it`}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={onPointerUp}
          onPointerCancel={onPointerUp}
          onKeyDown={onKeyDown}
          onFocus={() => {
            // The deck becomes the focused one (zoom, effects, palette), but DOM focus stays here: `view.deck.focus` would move it to the deck.
            if (viewStore.get().focusDeck !== deck) viewStore.update((state) => ({ ...state, focusDeck: deck }));
          }}
        />
        {live ? <span id={describedBy} className="visually-hidden">{keys}</span> : null}
        {live ? <span className="wave-legend" aria-hidden="true">{COLOUR_LABEL[shown]}</span> : null}
        {live && !slot.grid ? <span className="wave-badge">No grid</span> : null}
        {live ? (
          <span ref={phase} className="wave-phase" data-offset="" hidden aria-hidden="true">
            <span className="wave-phase-bar"><span className="wave-phase-mark" /></span>
            <span className="wave-phase-value" />
          </span>
        ) : null}
        <LaneStatus deck={deck} slot={slot} mix={mix} retry={retry} />
      </div>
      {rows.tag ? <span className="wave-tag deck-chip" data-deck={deck} style={{ gridRow: rows.tag } as CSSProperties} aria-hidden="true">{letter}</span> : null}
      <canvas
        ref={overview}
        className="wave-overview"
        hidden={rows.overview === null}
        data-seekable={!booth && live && !slot.transport.playing ? "true" : undefined}
        style={rows.overview === null ? undefined : ({ gridRow: rows.overview } as CSSProperties)}
        aria-hidden="true"
        onPointerDown={onOverviewClick}
      />
    </div>
  );
}

/** The lane's words: why it has nothing to draw, or that its waveform failed (the grid still draws), in the four distinct states. */
function LaneStatus({ deck, slot, mix, retry }: {
  deck: DeckId; slot: DeckSlot; mix: WaveEntry<MixWaveform> | null; retry: { readonly label: string; readonly run: () => void } | null;
}) {
  const letter = DECK_LETTER[deck];
  const song = slot.track?.title ? `“${slot.track.title}”` : "the song";
  if (slot.stage === "empty") {
    // The deck panel gives the full way to load; the lane only says it is a drop target, so the sentence is said once.
    return <Status kind="empty" title={`Deck ${letter} is empty`} detail="Drop a song here." />;
  }
  if (slot.stage === "preparing") {
    const percent = slot.splitStage === "split" ? Math.round(slot.splitFraction * 100) : null;
    return <Status kind="pending" title={percent === null ? `Preparing ${song}` : `Splitting stems ${percent}%`} progress={percent} />;
  }
  if (slot.stage === "loading") return <Status kind="pending" title={`Loading ${song}`} progress={null} />;
  if (slot.stage === "failed") {
    // The deck panel says why and offers the way out (Retry, or stem setup); the lane only marks the failure, so it is said once.
    return <Status kind="failed" title={`Deck ${letter} could not load ${song}`} detail="The deck says why." />;
  }
  if (!mix || mix.state === "ready") return null;
  if (mix.state === "pending") {
    const percent = mix.fraction === null ? null : Math.round(mix.fraction * 100);
    return <Status kind="pending" title={percent === null ? "Reading the waveform" : `Analysing the waveform ${percent}%`} progress={percent} />;
  }
  if (mix.state === "unavailable") return <Status kind="unavailable" title="No waveform" detail={mix.reason} />;
  return (
    <Status kind="failed" corner title={`Waveform failed (${mix.code})`} detail={`${mix.message} The beat grid still works.`} retry={retry} />
  );
}

/**
 * A lane status. A failure offers Retry as a button; a lane too short for a 32 px button (four Studio lanes) says to retry from the lane
 * menu instead, which always offers it (CSS container query on the detail view).
 */
function Status({ kind, title, detail, progress, corner, retry }: {
  kind: PanelState; title: string; detail?: string | undefined; progress?: number | null; corner?: boolean;
  retry?: { readonly label: string; readonly run: () => void } | null;
}) {
  return (
    <div className="wave-status" data-state={kind} data-corner={corner ? "true" : undefined} role={kind === "failed" ? "alert" : "status"}>
      <span className="wave-status-icon" aria-hidden="true">{STATE_ICONS[kind]}</span>
      <span className="wave-status-text">
        <span className="wave-status-title">{title}</span>
        {detail ? <span className="wave-status-detail">{detail}</span> : null}
      </span>
      {kind === "pending" ? (
        progress === null || progress === undefined
          ? <span className="studio-skeleton wave-status-bar" aria-hidden="true" />
          : <span className="wave-status-bar wave-status-progress" role="progressbar" aria-label={title} aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress}><span style={{ width: `${progress}%` }} /></span>
      ) : null}
      {retry ? (
        <>
          <button type="button" className="studio-button wave-status-action" onClick={retry.run}>Retry</button>
          <span className="wave-status-menu-note">{retry.label} from the lane menu</span>
        </>
      ) : null}
    </div>
  );
}
