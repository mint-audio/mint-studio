import type { CSSProperties, HTMLAttributes, KeyboardEvent, PointerEvent, Ref } from "react";
import { Glyph, type GlyphName } from "./Glyph";
import "./pad.css";

/** The pad states of DESIGN.md, Pad grid (from `clip.state`, plus `pending` while loading or capturing). */
export type PadState = "empty" | "loaded" | "queued" | "playing" | "stopping" | "pending" | "failed";
/** Launch modes of `clip.load`. */
export type PadMode = "loop" | "retrigger" | "oneshot" | "gate";

const MODE_GLYPH: Readonly<Record<PadMode, GlyphName>> = { loop: "loop", retrigger: "retrigger", oneshot: "oneshot", gate: "gate" };
const MODE_WORD: Readonly<Record<PadMode, string>> = { loop: "loop", retrigger: "retrigger", oneshot: "one-shot", gate: "gate" };
const STATE_WORD: Readonly<Record<PadState, string>> = { empty: "empty", loaded: "loaded", queued: "queued", playing: "playing", stopping: "stopping", pending: "loading", failed: "failed" };
const STATE_GLYPH: Partial<Record<PadState, GlyphName>> = { queued: "queued", playing: "play", stopping: "stop", failed: "error" };

export interface PadProps extends Omit<HTMLAttributes<HTMLDivElement>, "children" | "color"> {
  readonly state: PadState;
  /** The clip's or cue's name. */
  readonly label?: string | undefined;
  readonly mode?: PadMode | undefined;
  /** The pad's colour as a CSS colour (a clip or cue colour: `var(--track-pink)`); `elevated` when absent. */
  readonly tone?: string | undefined;
  /** 0–1 of the current pass while playing: the ring around the edge. Per-frame callers set `--pad-progress` on the ref instead. */
  readonly progress?: number | undefined;
  /**
   * Blink phase for queued and stopping pads, 0–1 (the clock's beat fraction, so the blink lands on the beat): the outline is lit for
   * the first half. Absent, the outline blinks on its own at 2 Hz. Reduced motion holds it steady either way.
   */
  readonly phase?: number | undefined;
  /** The word while pending: "Loading" or "Capturing". */
  readonly pendingLabel?: string | undefined;
  /** A secondary line ("8 beats", a key cap). */
  readonly detail?: string | undefined;
  /** Capture is armed and this pad is a target: it glows. */
  readonly target?: boolean | undefined;
  /** Booth: at least 56 px (`--studio-target-pad`). */
  readonly size?: "studio" | "booth";
  /** Pointer down, or Space/Enter down while focused (not repeats). */
  readonly onPress?: (() => void) | undefined;
  /** Pointer up or leave, or Space/Enter up: gate pads stop here. */
  readonly onRelease?: (() => void) | undefined;
  readonly ref?: Ref<HTMLDivElement> | undefined;
}

const PRESS_KEYS = new Set(["Space", "Enter", "NumpadEnter"]);

/** The spoken state of a pad: "Vocal chop, loop, playing" or "empty". */
export function padDescription(state: PadState, label: string | undefined, mode: PadMode | undefined, pendingLabel?: string): string {
  if (state === "empty") return "empty";
  const word = state === "pending" ? (pendingLabel ?? "Loading").toLowerCase() : STATE_WORD[state];
  return [label, mode ? MODE_WORD[mode] : undefined, word].filter(Boolean).join(", ");
}

/**
 * One performance pad. Every state has a word or an icon besides its colour, and the playing ring, the queued blink and the pending
 * skeleton keep the pad's size, so nothing around it moves. It is `role="button"` by default; inside a pad grid pass `role="gridcell"`
 * and a roving `tabIndex`.
 */
export function Pad({
  state, label, mode, tone, progress, phase, pendingLabel = "Loading", detail, target = false, size = "studio", onPress, onRelease,
  role = "button", tabIndex = 0, style, className, onPointerDown, onPointerUp, onPointerLeave, onKeyDown, onKeyUp, ref, ...rest
}: PadProps) {
  const blink = state === "queued" || state === "stopping" ? (phase === undefined ? "auto" : phase - Math.floor(phase) < 0.5 ? "on" : "off") : undefined;
  const vars = {
    ...(tone ? { "--pad-tone": tone } : {}),
    ...(progress === undefined ? {} : { "--pad-progress": Math.max(0, Math.min(1, progress)) }),
    ...style,
  } as CSSProperties;
  const glyph = STATE_GLYPH[state];
  return (
    <div
      ref={ref}
      role={role}
      tabIndex={tabIndex}
      aria-label={rest["aria-label"] ?? padDescription(state, label, mode, pendingLabel)}
      aria-busy={state === "pending" || undefined}
      {...rest}
      className={`studio-pad${className ? ` ${className}` : ""}`}
      data-state={state}
      data-size={size}
      data-blink={blink}
      data-target={target || undefined}
      style={vars}
      onPointerDown={(event: PointerEvent<HTMLDivElement>) => {
        onPointerDown?.(event);
        if (event.button === 0 && !event.defaultPrevented) onPress?.();
      }}
      onPointerUp={(event: PointerEvent<HTMLDivElement>) => { onPointerUp?.(event); onRelease?.(); }}
      onPointerLeave={(event: PointerEvent<HTMLDivElement>) => { onPointerLeave?.(event); if (event.buttons & 1) onRelease?.(); }}
      onKeyDown={(event: KeyboardEvent<HTMLDivElement>) => {
        onKeyDown?.(event);
        if (event.defaultPrevented || !PRESS_KEYS.has(event.code)) return;
        event.preventDefault();
        if (!event.repeat) onPress?.();
      }}
      onKeyUp={(event: KeyboardEvent<HTMLDivElement>) => {
        onKeyUp?.(event);
        if (event.defaultPrevented || !PRESS_KEYS.has(event.code)) return;
        event.preventDefault();
        onRelease?.();
      }}
    >
      {state === "empty" ? <span className="studio-pad-plus" aria-hidden="true"><Glyph name="plus" size={18} /></span> : null}
      {state === "pending" ? (
        <span className="studio-pad-pending" aria-hidden="true">
          <span className="studio-skeleton" />
          <span className="studio-pad-word">{pendingLabel}</span>
        </span>
      ) : null}
      {state !== "empty" && state !== "pending" ? (
        <span className="studio-pad-face" aria-hidden="true">
          <span className="studio-pad-top">
            {mode ? <Glyph name={MODE_GLYPH[mode]} size={12} className="studio-pad-mode" /> : <span />}
            {glyph ? <Glyph name={glyph} size={12} className="studio-pad-state" /> : null}
          </span>
          <span className="studio-pad-label">{label}</span>
          {detail ? <span className="studio-pad-detail">{detail}</span> : null}
        </span>
      ) : null}
      {state === "playing" || state === "stopping" ? (
        <svg className="studio-pad-ring" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true" focusable="false">
          <rect x="0" y="0" width="100" height="100" rx="8" pathLength="100" />
        </svg>
      ) : null}
    </div>
  );
}
