import { useRef } from "react";
import type { Peak } from "../../bridge/engine";
import { meterShare, ZERO_DB_SHARE } from "../../components/meterScale";
import { useFrame } from "../../components/useFrame";
import { useServices } from "../../services";
import type { MeterFrame } from "../../state/studio";

/** How long the peak-hold line stays before it falls, and how fast it falls (share of the scale per second). */
const HOLD_MS = 1500;
const FALL_PER_S = 0.45;
/** A clip lamp stays lit this long after the last overload, so a single clipped block is still seen. */
const CLIP_HOLD_MS = 2000;

interface Hold {
  level: number;
  at: number;
}

export interface MixerMeterProps {
  readonly pick: (frame: MeterFrame | null) => Peak | undefined;
  /** 2 draws left and right; 1 draws the louder of the two. */
  readonly channels?: 1 | 2;
  /** Shows the clip lamp above the bars. */
  readonly lamp?: boolean;
  /** Vertical grows upwards (strips); horizontal grows to the right with the lamp at the end (the bus meters). */
  readonly orientation?: "vertical" | "horizontal";
  readonly className?: string;
}

/**
 * A level meter in dB with a peak-hold line per channel and an optional clip lamp. It reads the engine's meter frames on the shared
 * frame loop and writes styles directly, so meter events never re-render React; it pauses while it is off screen (a hidden tab,
 * the other workspace), and touches an element only when its figure changes. Meters are data, not announced: aria-hidden. The lamp
 * carries a "!" as well as its colour where there is room for it.
 */
export function MixerMeter({ pick, channels = 2, lamp = true, orientation = "vertical", className }: MixerMeterProps) {
  const vertical = orientation === "vertical";
  const { studio } = useServices();
  const root = useRef<HTMLSpanElement>(null);
  const bars = useRef<(HTMLSpanElement | null)[]>([]);
  const holds = useRef<(HTMLSpanElement | null)[]>([]);
  const lampRef = useRef<HTMLSpanElement>(null);
  const held = useRef<Hold[]>([{ level: 0, at: 0 }, { level: 0, at: 0 }]);
  const clipAt = useRef(-Infinity);
  const last = useRef(0);
  /** What was last written to each element, so a frame touches the page only when a figure changes (an idle meter writes nothing). */
  const written = useRef(new Map<HTMLElement, string>());
  const write = (element: HTMLElement | null | undefined, value: string, apply: (element: HTMLElement) => void) => {
    if (!element || written.current.get(element) === value) return;
    written.current.set(element, value);
    apply(element);
  };

  useFrame((now) => {
    const peak = pick(studio.meter.get());
    const values = channels === 1 ? [Math.max(peak?.[0] ?? 0, peak?.[1] ?? 0)] : [peak?.[0] ?? 0, peak?.[1] ?? 0];
    const seconds = last.current === 0 ? 0 : Math.min(0.1, (now - last.current) / 1000);
    last.current = now;
    values.forEach((value, at) => {
      const share = meterShare(value);
      const hold = held.current[at]!;
      if (share >= hold.level) {
        hold.level = share;
        hold.at = now;
      } else if (now - hold.at > HOLD_MS) {
        hold.level = Math.max(share, hold.level - FALL_PER_S * seconds);
      }
      const rest = ((1 - share) * 100).toFixed(1);
      write(bars.current[at], rest, (bar) => { bar.style.clipPath = vertical ? `inset(${rest}% 0 0 0)` : `inset(0 ${rest}% 0 0)`; });
      const level = hold.level > 0.01 ? (hold.level * 100).toFixed(1) : "off";
      write(holds.current[at], level, (line) => {
        if (level !== "off") line.style[vertical ? "bottom" : "left"] = `${level}%`;
        line.style.opacity = level === "off" ? "0" : "1";
      });
      if (value > 1) clipAt.current = now;
    });
    const on = String(now - clipAt.current < CLIP_HOLD_MS);
    write(lampRef.current, on, (lamp) => { lamp.dataset.on = on; });
  }, root);

  return (
    <span ref={root} className={`mx-meter${className ? ` ${className}` : ""}`} data-orientation={orientation} aria-hidden="true">
      {lamp ? <span ref={lampRef} className="mx-clip" data-on="false"><span className="mx-clip-glyph">!</span></span> : null}
      <span className="mx-meter-bars">
        {Array.from({ length: channels }, (_, at) => (
          <span key={at} className="mx-meter-channel">
            <span className="mx-meter-bar" ref={(element) => { bars.current[at] = element; }} />
            <span className="mx-meter-hold" ref={(element) => { holds.current[at] = element; }} />
          </span>
        ))}
        <span className="mx-meter-zero" style={{ [vertical ? "bottom" : "left"]: `${(ZERO_DB_SHARE * 100).toFixed(2)}%` }} />
      </span>
    </span>
  );
}

/** The pad grid's sum: the loudest row, per channel (rows sum into master after the crossfader). */
export function padsPeak(frame: MeterFrame | null): Peak | undefined {
  if (!frame) return undefined;
  let left = 0;
  let right = 0;
  for (const peak of Object.values(frame.rows)) {
    if (!peak) continue;
    left = Math.max(left, peak[0]);
    right = Math.max(right, peak[1]);
  }
  return [left, right];
}
