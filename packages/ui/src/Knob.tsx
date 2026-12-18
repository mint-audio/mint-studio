import { useRef, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";

export interface KnobProps {
  readonly label: string;
  /** Short caption under the knob, e.g. "Hi". Defaults to none; the accessible name is always `label`. */
  readonly caption?: string;
  readonly value: number;
  readonly min: number;
  readonly max: number;
  /** Where double-click and Delete return to, and where a bipolar arc starts from. */
  readonly defaultValue: number;
  readonly step: number;
  /** Spoken value, e.g. "Low, −3 dB". */
  readonly valueText: string;
  readonly onChange: (value: number) => void;
  /** Draw the arc from `defaultValue` outwards (EQ, filter) rather than from `min`. */
  readonly bipolar?: boolean;
  readonly disabled?: boolean;
  /** CSS custom property name of the arc color, e.g. "--studio-stem-bass". */
  readonly color?: string;
  /** Marks the knob as switched off (an EQ kill): the arc is drawn muted and `data-killed` is set. */
  readonly killed?: boolean;
  readonly size?: "sm" | "md" | "lg";
}

const SWEEP = 270;
const START = -135;
/** Pixels of vertical drag for the full range; Shift drags ten times finer. */
const DRAG_RANGE = 180;

const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

function arc(from: number, to: number): string {
  const point = (deg: number) => {
    const rad = ((deg - 90) * Math.PI) / 180;
    return `${(20 + 15 * Math.cos(rad)).toFixed(3)} ${(20 + 15 * Math.sin(rad)).toFixed(3)}`;
  };
  const [a, b] = from <= to ? [from, to] : [to, from];
  if (b - a < 0.01) return "";
  return `M ${point(a)} A 15 15 0 ${b - a > 180 ? 1 : 0} 1 ${point(b)}`;
}

/**
 * A rotary control (`role="slider"`). Drag up or down (Shift for fine), scroll, or use the arrow keys (Shift coarse, Alt fine);
 * double-click or Delete resets to `defaultValue`.
 */
export function Knob({ label, caption, value, min, max, defaultValue, step, valueText, onChange, bipolar = false, disabled = false, color, killed = false, size = "md" }: KnobProps) {
  const drag = useRef<{ y: number; value: number } | null>(null);
  const share = (v: number) => (max === min ? 0 : (clamp(v, min, max) - min) / (max - min));
  const angle = START + share(value) * SWEEP;
  const origin = START + share(bipolar ? defaultValue : min) * SWEEP;
  /** Snaps to `grid`: the step, or a tenth of it for an Alt (fine) key so the fine step is not rounded away. */
  const commit = (next: number, grid = step) => {
    const snapped = clamp(Math.round(next / grid) * grid, min, max);
    if (snapped !== value) onChange(snapped);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const size = step * (event.shiftKey ? 10 : event.altKey ? 0.1 : 1);
    const keys: Record<string, number> = { ArrowRight: size, ArrowUp: size, ArrowLeft: -size, ArrowDown: -size, PageUp: step * 10, PageDown: -step * 10 };
    if (event.key in keys) commit(value + keys[event.key]!, event.altKey && !event.shiftKey ? step / 10 : step);
    else if (event.key === "Home") onChange(min);
    else if (event.key === "End") onChange(max);
    else if (event.key === "Delete" || event.key === "Backspace") onChange(defaultValue);
    else return;
    event.preventDefault();
  };

  const onPointerDown = (event: PointerEvent) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    (event.currentTarget as HTMLElement).focus();
    drag.current = { y: event.clientY, value };
  };

  const onPointerMove = (event: PointerEvent) => {
    if (!drag.current || event.buttons !== 1) return;
    const range = DRAG_RANGE * (event.shiftKey ? 10 : 1);
    commit(drag.current.value + ((drag.current.y - event.clientY) / range) * (max - min));
  };

  const onWheel = (event: WheelEvent) => {
    if (event.deltaY === 0) return;
    commit(value + (event.deltaY < 0 ? step : -step) * (event.shiftKey ? 1 : 4));
  };

  return (
    <div className={`studio-knob studio-knob-${size}`} data-disabled={disabled || undefined} data-killed={killed || undefined}>
      <div
        className="studio-knob-dial"
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        aria-valuetext={valueText}
        aria-disabled={disabled || undefined}
        title={valueText}
        style={color ? ({ "--knob-color": `var(${color})` } as React.CSSProperties) : undefined}
        onKeyDown={disabled ? undefined : onKeyDown}
        onPointerDown={disabled ? undefined : onPointerDown}
        onPointerMove={disabled ? undefined : onPointerMove}
        onPointerUp={() => { drag.current = null; }}
        onDoubleClick={disabled ? undefined : () => onChange(defaultValue)}
        onWheel={disabled ? undefined : onWheel}
      >
        <svg viewBox="0 0 40 40" aria-hidden="true">
          <path className="studio-knob-track" d={arc(START, START + SWEEP)} />
          <path className="studio-knob-value" d={arc(origin, angle)} />
          <circle className="studio-knob-cap" cx="20" cy="20" r="10.5" />
          <line className="studio-knob-pointer" x1="20" y1="20" x2="20" y2="11" transform={`rotate(${angle} 20 20)`} />
        </svg>
      </div>
      {caption ? <span className="studio-knob-caption" aria-hidden="true">{caption}</span> : null}
    </div>
  );
}
