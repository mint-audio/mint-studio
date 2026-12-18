import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { DeckId } from "../bridge/engine";
import { useServices, useStudio } from "../services";
import { audibleGains } from "../state/studio";
import { DECK_LETTER, formatTime } from "./format";
import { alpha, usePalette } from "./palette";
import { useFrame } from "./useFrame";
import { drawCues, drawLoop, drawStems, fitCanvas } from "./waveDraw";
import "./Overview.css";

/** The whole track: played part dimmed, cues, loop and playhead. Click or drag to seek; arrows jump by 5% (Shift 1%). */
export function Overview({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const palette = usePalette();
  const canvas = useRef<HTMLCanvasElement>(null);
  const [hover, setHover] = useState<{ x: number; seconds: number } | null>(null);
  const title = useStudio((state) => state.decks[deck].track?.title ?? "the song");
  const letter = DECK_LETTER[deck]!;

  const total = () => {
    const { transport } = studio.state.get().decks[deck];
    return transport.durationFrames / transport.sampleRate;
  };

  useFrame(() => {
    const element = canvas.current;
    if (!element) return;
    const { width, height, ctx } = fitCanvas(element);
    if (!ctx) return;
    ctx.clearRect(0, 0, width, height);
    const state = studio.state.get();
    const slot = state.decks[deck];
    const length = total();
    if (slot.stage !== "ready" || length <= 0) return;
    const now = studio.livePosition(deck);
    const view = { from: 0, to: length };
    const hash = slot.transport.stems?.track_hash;
    const entry = hash ? studio.waveforms.get()[hash] : undefined;
    if (entry?.state === "ready") drawStems(ctx, width, height, entry.data, view, palette, { gains: audibleGains(state.controls, deck), played: now });
    const { loop } = slot.transport;
    if (loop && slot.grid) {
      const first = slot.grid.beats[0] ?? 0;
      drawLoop(ctx, width, height, first + (loop.startBeat * 60) / slot.grid.bpm, first + (loop.endBeat * 60) / slot.grid.bpm, view, palette, loop.active);
    }
    drawCues(ctx, width, height, slot.cues, view, palette, 10);
    const x = Math.round((now / length) * width);
    ctx.fillStyle = alpha(palette.text, 0.9);
    ctx.fillRect(x - 1, 0, 2, height);
    const left = length - now;
    if (left < 30 && slot.transport.playing) {
      ctx.fillStyle = alpha(palette.danger, Math.floor(now * 2) % 2 === 0 || palette.reducedMotion ? 0.5 : 0.2);
      ctx.fillRect(0, height - 3, width, 3);
    }
  }, canvas);

  const seconds = (event: PointerEvent<HTMLCanvasElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    return Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * total();
  };
  const lastSeek = useRef(0);
  const seek = (to: number) => {
    lastSeek.current = performance.now();
    void studio.command({ cmd: "deck.seek", deck, to: { ms: Math.round(to * 1000) } });
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const step = total() * (event.shiftKey ? 0.01 : 0.05);
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      event.preventDefault();
      seek(Math.max(0, studio.livePosition(deck) + (event.key === "ArrowLeft" ? -step : step)));
    } else if (event.key === "Home") {
      event.preventDefault();
      seek(0);
    }
  };

  return (
    <div className="overview">
      <canvas
        ref={canvas}
        className="overview-canvas"
        role="slider"
        tabIndex={0}
        aria-label={`Position in ${title}, deck ${letter}`}
        aria-valuemin={0}
        aria-valuemax={Math.round(total())}
        aria-valuenow={Math.round(studio.livePosition(deck))}
        aria-valuetext={`${formatTime(studio.livePosition(deck))} of ${formatTime(total())}`}
        onPointerDown={(event) => { event.currentTarget.setPointerCapture(event.pointerId); seek(seconds(event)); }}
        onPointerMove={(event) => {
          const at = seconds(event);
          setHover({ x: event.nativeEvent.offsetX, seconds: at });
          if (event.buttons === 1 && performance.now() - lastSeek.current >= 50) seek(at);
        }}
        onPointerLeave={() => setHover(null)}
        onKeyDown={onKeyDown}
      />
      {hover ? <span className="overview-hover" style={{ left: hover.x }}>{formatTime(hover.seconds)}</span> : null}
    </div>
  );
}
