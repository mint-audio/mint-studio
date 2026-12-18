import { useRef } from "react";
import type { Peak } from "../bridge/engine";
import type { MeterFrame } from "../state/studio";
import { useServices } from "../services";
import { useFrame } from "./useFrame";
import "./LevelMeter.css";

const FLOOR_DB = -48;
const CEILING_DB = 3;
const HOLD_MS = 1200;
const FALL_DB_PER_S = 24;
const CLIP_HOLD_MS = 2000;

/** Height share (0–1) of a linear peak on the meter's dB scale. */
export function meterShare(linear: number): number {
  if (linear <= 0) return 0;
  const db = 20 * Math.log10(linear);
  return Math.max(0, Math.min(1, (db - FLOOR_DB) / (CEILING_DB - FLOOR_DB)));
}

/** Where 0 dBFS sits on the scale, for the tick. */
export const ZERO_DB_SHARE = -FLOOR_DB / (CEILING_DB - FLOOR_DB);

interface Hold {
  level: number;
  at: number;
}

/**
 * A stereo level meter in dB with a peak-hold line and a clip lamp held for two seconds. It reads the engine's meter frames on
 * each animation frame and writes styles directly, so 30 meter events a second never re-render React. Meters are data: aria-hidden.
 */
export function LevelMeter({ pick, channels = 2, className }: { pick: (frame: MeterFrame | null) => Peak | undefined; channels?: 1 | 2; className?: string }) {
  const { studio } = useServices();
  const bars = useRef<(HTMLSpanElement | null)[]>([]);
  const holds = useRef<(HTMLSpanElement | null)[]>([]);
  const lamp = useRef<HTMLSpanElement>(null);
  const held = useRef<Hold[]>([{ level: 0, at: 0 }, { level: 0, at: 0 }]);
  const clipAt = useRef(-Infinity);

  useFrame((now) => {
    const peak = pick(studio.meter.get());
    const values = channels === 1 ? [Math.max(peak?.[0] ?? 0, peak?.[1] ?? 0)] : [peak?.[0] ?? 0, peak?.[1] ?? 0];
    values.forEach((value, at) => {
      const share = meterShare(value);
      const hold = held.current[at]!;
      if (share >= hold.level) {
        hold.level = share;
        hold.at = now;
      } else if (now - hold.at > HOLD_MS) {
        hold.level = Math.max(share, hold.level - (FALL_DB_PER_S / (CEILING_DB - FLOOR_DB)) / 60);
      }
      const bar = bars.current[at];
      if (bar) bar.style.clipPath = `inset(${((1 - share) * 100).toFixed(2)}% 0 0 0)`;
      const line = holds.current[at];
      if (line) {
        line.style.bottom = `${hold.level * 100}%`;
        line.style.opacity = hold.level > 0.01 ? "1" : "0";
      }
      if (value > 1) clipAt.current = now;
    });
    if (lamp.current) lamp.current.dataset.on = String(now - clipAt.current < CLIP_HOLD_MS);
  });

  return (
    <span className={`level-meter${className ? ` ${className}` : ""}`} aria-hidden="true">
      <span ref={lamp} className="level-clip" data-on="false" />
      <span className="level-channels">
        {Array.from({ length: channels }, (_, at) => (
          <span key={at} className="level-channel">
            <span className="level-bar" ref={(element) => { bars.current[at] = element; }} />
            <span className="level-hold" ref={(element) => { holds.current[at] = element; }} />
          </span>
        ))}
        <span className="level-zero" style={{ bottom: `${ZERO_DB_SHARE * 100}%` }} />
      </span>
    </span>
  );
}
