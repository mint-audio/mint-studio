import { useRef, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";

export interface SliderProps {
  readonly label: string;
  readonly value: number;
  readonly min: number;
  readonly max: number;
  readonly step: number;
  /** Spoken value, e.g. "Bass, −3 dB". */
  readonly valueText: string;
  readonly onChange: (value: number) => void;
  readonly orientation?: "horizontal" | "vertical";
  readonly disabled?: boolean;
  /** CSS custom property name of the fill color, e.g. "--studio-stem-drums". */
  readonly color?: string;
  /** Where double-click and Delete return to. Without it, double-click does nothing. */
  readonly defaultValue?: number;
  /**
   * `bar` (default) fills from the start and jumps to where it is pressed. `fader` draws a cap and moves relative to the drag,
   * so touching a channel or tempo fader never jumps it. `center` fills from `defaultValue` (a crossfader, a pitch fader).
   */
  readonly variant?: "bar" | "fader" | "center";
  /** Higher values toward the bottom (vertical) or left (horizontal): a tempo fader where down is faster. */
  readonly inverted?: boolean;
  readonly className?: string;
}

const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

/** `role="slider"`: arrows step, Shift = coarse (×10), Alt = fine (÷10), Home/End jump, Delete resets. */
export function Slider({
  label, value, min, max, step, valueText, onChange, orientation = "horizontal", disabled = false, color, defaultValue, variant = "bar", inverted = false, className,
}: SliderProps) {
  const track = useRef<HTMLDivElement>(null);
  const drag = useRef<{ at: number; value: number } | null>(null);
  const vertical = orientation === "vertical";
  const span = max - min;
  const share = span === 0 ? 0 : (clamp(value, min, max) - min) / span;
  const shown = inverted ? 1 - share : share;
  /** Snaps to `grid`: the step, or a tenth of it for an Alt (fine) key so the fine step is not rounded away. */
  const commit = (next: number, grid = step) => {
    const snapped = clamp(Math.round(next / grid) * grid, min, max);
    if (snapped !== value) onChange(snapped);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const size = step * (event.shiftKey ? 10 : event.altKey ? 0.1 : 1) * (inverted ? -1 : 1);
    const keys: Record<string, number> = { ArrowRight: size, ArrowUp: size, ArrowLeft: -size, ArrowDown: -size, PageUp: step * 10, PageDown: -step * 10 };
    if (event.key in keys) commit(value + keys[event.key]!, event.altKey && !event.shiftKey ? step / 10 : step);
    else if (event.key === "Home") onChange(min);
    else if (event.key === "End") onChange(max);
    else if ((event.key === "Delete" || event.key === "Backspace") && defaultValue !== undefined) onChange(defaultValue);
    else return;
    event.preventDefault();
  };

  /** 0 to 1 along the track, in the direction values grow on screen. */
  const along = (event: PointerEvent) => {
    const rect = track.current?.getBoundingClientRect();
    if (!rect) return 0;
    const raw = vertical ? 1 - (event.clientY - rect.top) / rect.height : (event.clientX - rect.left) / rect.width;
    return inverted ? 1 - raw : raw;
  };

  const length = () => {
    const rect = track.current?.getBoundingClientRect();
    return Math.max(1, vertical ? rect?.height ?? 1 : rect?.width ?? 1);
  };

  const onPointerDown = (event: PointerEvent) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    (event.currentTarget as HTMLElement).focus();
    if (variant === "bar") commit(min + clamp(along(event), 0, 1) * span);
    else drag.current = { at: vertical ? event.clientY : event.clientX, value };
  };

  const onPointerMove = (event: PointerEvent) => {
    if (event.buttons !== 1) return;
    if (variant === "bar") {
      commit(min + clamp(along(event), 0, 1) * span);
      return;
    }
    if (!drag.current) return;
    const moved = (vertical ? drag.current.at - event.clientY : event.clientX - drag.current.at) / length();
    commit(drag.current.value + moved * span * (inverted ? -1 : 1) * (event.shiftKey ? 0.1 : 1));
  };

  const onWheel = (event: WheelEvent) => {
    if (event.deltaY === 0 && event.deltaX === 0) return;
    const up = (Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? -event.deltaY : event.deltaX) > 0;
    commit(value + (up ? step : -step) * (event.shiftKey ? 1 : 4) * (inverted ? -1 : 1));
  };

  const origin = variant === "center" && defaultValue !== undefined && span !== 0 ? (clamp(defaultValue, min, max) - min) / span : 0;
  const shownOrigin = inverted && variant === "center" ? 1 - origin : origin;
  const [from, to] = shown >= shownOrigin ? [shownOrigin, shown] : [shown, shownOrigin];
  const fill = vertical ? { bottom: `${from * 100}%`, height: `${(to - from) * 100}%` } : { left: `${from * 100}%`, width: `${(to - from) * 100}%` };

  return (
    <div
      ref={track}
      className={`studio-slider studio-slider-${orientation} studio-slider-${variant}${className ? ` ${className}` : ""}`}
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={label}
      aria-orientation={orientation}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      aria-valuetext={valueText}
      aria-disabled={disabled || undefined}
      title={valueText}
      style={color ? ({ "--slider-color": `var(${color})` } as React.CSSProperties) : undefined}
      onKeyDown={disabled ? undefined : onKeyDown}
      onPointerDown={disabled ? undefined : onPointerDown}
      onPointerMove={disabled ? undefined : onPointerMove}
      onPointerUp={() => { drag.current = null; }}
      onDoubleClick={disabled || defaultValue === undefined ? undefined : () => onChange(defaultValue)}
      onWheel={disabled ? undefined : onWheel}
    >
      {variant === "fader" ? null : <span className="studio-slider-fill" style={fill} aria-hidden="true" />}
      {variant === "bar" ? null : (
        <span className="studio-slider-cap" style={vertical ? { bottom: `${shown * 100}%` } : { left: `${shown * 100}%` }} aria-hidden="true" />
      )}
    </div>
  );
}
