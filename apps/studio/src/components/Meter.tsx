import type { Peak } from "../bridge/engine";
import "./Meter.css";

/** A level bar for a linear peak (1.0 = full scale). Meters are data, so they are never announced (DESIGN.md). */
export function Meter({ peak, color, vertical = true }: { peak: Peak | undefined; color?: string; vertical?: boolean }) {
  const level = Math.min(1, Math.max(peak?.[0] ?? 0, peak?.[1] ?? 0));
  const clipping = (peak?.[0] ?? 0) > 1 || (peak?.[1] ?? 0) > 1;
  return (
    <span className={`meter ${vertical ? "meter-vertical" : "meter-horizontal"}`} aria-hidden="true" data-clip={clipping || undefined}>
      <span className="meter-fill" style={{ ...(vertical ? { height: `${level * 100}%` } : { width: `${level * 100}%` }), ...(color ? { background: `var(${color})` } : {}) }} />
    </span>
  );
}
