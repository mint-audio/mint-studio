import { useRef, useState, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";
import type { DeckId } from "../bridge/engine";
import { DECK_LETTER, formatClock } from "../components/format";
import { Icon } from "../components/Icon";
import { alpha, usePalette } from "../components/palette";
import { PanelBody } from "../components/PanelBody";
import { useFrame } from "../components/useFrame";
import { beatAt, drawCues, drawGrid, drawLoop, drawStems, fitCanvas } from "../components/waveDraw";
import { useServices, useStore, useStudio } from "../services";
import { DECK_IDS, audibleGains } from "../state/studio";
import { EngineGate } from "./EngineGate";

/** Seconds shown across a lane, from close to far. */
const ZOOMS = [3, 4.5, 6, 8, 12, 16, 24, 32] as const;
const DEFAULT_ZOOM = 3;
/** Where the playhead sits across the lane: a little left of center, so more of what is coming is visible. */
const PLAYHEAD = 0.4;
const SEEK_EVERY_MS = 50;

function DeckLane({ deck, seconds }: { deck: DeckId; seconds: number }) {
  const { studio } = useServices();
  const palette = usePalette();
  const canvas = useRef<HTMLCanvasElement>(null);
  const beats = useRef<HTMLSpanElement>(null);
  const drag = useRef<{ x: number; from: number; sent: number; to: number } | null>(null);
  const stage = useStudio((state) => state.decks[deck].stage);
  const title = useStudio((state) => state.decks[deck].track?.title ?? null);
  const hash = useStudio((state) => state.decks[deck].transport.stems?.track_hash ?? null);
  const letter = DECK_LETTER[deck]!;

  useFrame(() => {
    const element = canvas.current;
    if (!element) return;
    const { width, height, ctx } = fitCanvas(element);
    if (!ctx) return;
    ctx.clearRect(0, 0, width, height);
    const state = studio.state.get();
    const slot = state.decks[deck];
    const ready = slot.stage === "ready";
    const now = drag.current ? drag.current.to : studio.livePosition(deck);
    const view = { from: now - seconds * PLAYHEAD, to: now + seconds * (1 - PLAYHEAD) };
    ctx.fillStyle = alpha(palette.text, 0.06);
    ctx.fillRect(0, height / 2 - 0.5, width, 1);
    if (!ready) return;
    const grid = slot.grid;
    if (grid) drawGrid(ctx, width, height, grid, view, palette);
    const entry = hash ? studio.waveforms.get()[hash] : undefined;
    if (entry?.state === "ready") drawStems(ctx, width, height, entry.data, view, palette, { gains: audibleGains(state.controls, deck) });
    const loop = slot.transport.loop;
    if (loop && grid) {
      const first = grid.beats[0] ?? 0;
      drawLoop(ctx, width, height, first + (loop.startBeat * 60) / grid.bpm, first + (loop.endBeat * 60) / grid.bpm, view, palette, loop.active);
    }
    drawCues(ctx, width, height, slot.cues, view, palette);
    const x = Math.round(width * PLAYHEAD);
    ctx.fillStyle = alpha(palette.accent, 0.22);
    ctx.fillRect(x - 4, 0, 9, height);
    ctx.fillStyle = palette.accent;
    ctx.fillRect(x - 1, 0, 2, height);
    if (beats.current && grid) {
      const beat = Math.floor(beatAt(grid, now) - grid.downbeat_index);
      const perBar = grid.beats_per_bar ?? 4;
      beats.current.dataset.beat = String(((beat % perBar) + perBar) % perBar);
    }
  });

  const seekTo = (to: number, force: boolean) => {
    const pending = drag.current;
    if (!pending) return;
    pending.to = Math.max(0, to);
    const clock = performance.now();
    if (force || clock - pending.sent >= SEEK_EVERY_MS) {
      pending.sent = clock;
      void studio.command({ cmd: "deck.seek", deck, to: { ms: Math.round(pending.to * 1000) } });
    }
  };

  const onPointerDown = (event: PointerEvent<HTMLCanvasElement>) => {
    if (stage !== "ready") return;
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = { x: event.clientX, from: studio.livePosition(deck), sent: 0, to: studio.livePosition(deck) };
  };
  const onPointerMove = (event: PointerEvent<HTMLCanvasElement>) => {
    if (!drag.current || event.buttons !== 1) return;
    const width = event.currentTarget.clientWidth || 1;
    seekTo(drag.current.from - ((event.clientX - drag.current.x) / width) * seconds, false);
  };
  const onPointerUp = () => {
    if (!drag.current) return;
    seekTo(drag.current.to, true);
    drag.current = null;
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (stage !== "ready") return;
    const beats = event.shiftKey ? 16 : event.altKey ? 1 : 4;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      event.preventDefault();
      void studio.command({ cmd: "deck.seek", deck, to: { beat: event.key === "ArrowLeft" ? -beats : beats }, relative: true });
    }
  };

  return (
    <div className="lane" data-deck={deck} data-stage={stage}>
      <div className="lane-rail">
        <span className="deck-chip" data-deck={deck}>{letter}</span>
        <span className="lane-beats" ref={beats} aria-hidden="true"><i /><i /><i /><i /></span>
      </div>
      <div className="lane-wave">
        <canvas
          ref={canvas}
          className="lane-canvas"
          role="img"
          tabIndex={stage === "ready" ? 0 : -1}
          aria-label={stage === "ready" ? `Deck ${letter} waveform of ${title ?? "the song"}. Drag to scrub; Left and Right jump 4 beats, Shift 16, Alt 1.` : `Deck ${letter} waveform: no song`}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={onPointerUp}
          onPointerCancel={onPointerUp}
          onKeyDown={onKeyDown}
        />
        <LaneStatus deck={deck} />
      </div>
    </div>
  );
}

/** Words over a lane that has nothing to draw yet, or whose waveform failed (the grid still draws). */
function LaneStatus({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const slot = useStudio((state) => state.decks[deck]);
  const hash = slot.transport.stems?.track_hash;
  const entry = useStore(studio.waveforms, (all) => (hash ? all[hash] : undefined));
  const letter = DECK_LETTER[deck];
  let text: string | null = null;
  let kind = "empty";
  if (slot.stage === "empty") text = `Deck ${letter} · drop a song or press Shift+${deck === 1 ? "←" : "→"} in the browser`;
  else if (slot.stage === "preparing") { text = `Deck ${letter} · ${slot.splitStage === "split" ? `splitting stems ${Math.round(slot.splitFraction * 100)}%` : "preparing"} · ${slot.track?.title ?? ""}`; kind = "pending"; }
  else if (slot.stage === "loading") { text = `Deck ${letter} · loading ${slot.track?.title ?? ""}`; kind = "pending"; }
  else if (slot.stage === "failed") { text = `Deck ${letter} · ${slot.failure?.component ?? "Deck"} could not load the song`; kind = "failed"; }
  else if (entry?.state === "pending") { text = "Drawing waveform…"; kind = "pending"; }
  else if (entry?.state === "failed") { text = `Waveform unavailable: ${entry.message}. The beat grid still works.`; kind = "failed"; }
  if (!text) return null;
  return <p className="lane-status" data-kind={kind}>{text}</p>;
}

/** Live time readouts under the lanes, updated every frame without re-rendering React. */
function LaneClock({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const out = useRef<HTMLSpanElement>(null);
  useFrame(() => {
    const slot = studio.state.get().decks[deck];
    if (!out.current) return;
    const total = slot.transport.durationFrames / slot.transport.sampleRate;
    const now = studio.livePosition(deck);
    out.current.textContent = slot.stage === "ready" ? `${formatClock(now)} / −${formatClock(Math.max(0, total - now))}` : "—";
  });
  return <span ref={out} className="lane-clock" />;
}

export function WaveformsPanel() {
  const [zoom, setZoom] = useState(DEFAULT_ZOOM);
  const seconds = ZOOMS[zoom]!;
  const onWheel = (event: WheelEvent) => {
    if (!event.ctrlKey && !event.metaKey && !event.altKey) return;
    setZoom((at) => Math.max(0, Math.min(ZOOMS.length - 1, at + (event.deltaY > 0 ? 1 : -1))));
  };
  return (
    <PanelBody label="Waveforms" className="waveforms">
      <EngineGate what="The waveforms" needsOutput={false}>
        <div className="lanes" onWheel={onWheel}>
          {DECK_IDS.map((deck) => <DeckLane key={deck} deck={deck} seconds={seconds} />)}
        </div>
        <div className="lanes-foot">
          <LaneClock deck={1} />
          <div className="zoom" role="group" aria-label="Waveform zoom">
            <button type="button" className="studio-button studio-button-ghost" aria-label="Zoom in" disabled={zoom === 0} onClick={() => setZoom(zoom - 1)}><Icon name="zoomIn" size={16} /></button>
            <span className="zoom-value" aria-live="off">{seconds} s</span>
            <button type="button" className="studio-button studio-button-ghost" aria-label="Zoom out" disabled={zoom === ZOOMS.length - 1} onClick={() => setZoom(zoom + 1)}><Icon name="zoomOut" size={16} /></button>
          </div>
          <LaneClock deck={2} />
        </div>
      </EngineGate>
    </PanelBody>
  );
}
