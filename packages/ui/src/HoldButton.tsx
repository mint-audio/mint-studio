import { useCallback, useEffect, useRef, useState, type ButtonHTMLAttributes, type KeyboardEvent, type PointerEvent, type ReactNode, type Ref } from "react";
import "./hold.css";

/** How long a hold takes (DESIGN.md, Booth rules: Hold to confirm). */
export const HOLD_MS = 800;

export interface HoldOptions {
  /** When false the action runs on a plain press: hold-to-confirm only guards what is audible. */
  readonly required: boolean;
  readonly onConfirm: () => void;
  /** Released or left before the hold completed. */
  readonly onCancel?: (() => void) | undefined;
  readonly disabled?: boolean | undefined;
  readonly ms?: number | undefined;
}

export interface HoldHandlers {
  readonly holding: boolean;
  readonly props: {
    readonly onPointerDown: (event: PointerEvent<HTMLElement>) => void;
    readonly onPointerUp: () => void;
    readonly onPointerLeave: () => void;
    readonly onPointerCancel: () => void;
    readonly onKeyDown: (event: KeyboardEvent<HTMLElement>) => void;
    readonly onKeyUp: (event: KeyboardEvent<HTMLElement>) => void;
    readonly onBlur: () => void;
    readonly onClick: () => void;
  };
}

const HOLD_KEYS = new Set(["Space", "Enter", "NumpadEnter"]);

/**
 * Hold-to-confirm on any element: pointer, touch, or Space/Enter held while it has focus. The hold completes after `ms` (800 by default);
 * letting go or leaving first cancels. Without `required`, a press acts at once.
 */
export function useHold({ required, onConfirm, onCancel, disabled = false, ms = HOLD_MS }: HoldOptions): HoldHandlers {
  const [holding, setHolding] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const done = useRef(false);
  const latest = useRef({ onConfirm, onCancel });
  latest.current = { onConfirm, onCancel };

  const clear = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  useEffect(() => clear, []);

  const start = useCallback(() => {
    if (disabled || timer.current) return;
    done.current = false;
    setHolding(true);
    timer.current = setTimeout(() => {
      timer.current = null;
      done.current = true;
      setHolding(false);
      latest.current.onConfirm();
    }, ms);
  }, [disabled, ms]);

  const stop = useCallback(() => {
    if (!timer.current) return;
    clear();
    setHolding(false);
    if (!done.current) latest.current.onCancel?.();
  }, []);

  return {
    holding,
    props: {
      onPointerDown: (event) => {
        if (!required || event.button !== 0) return;
        event.currentTarget.setPointerCapture?.(event.pointerId);
        start();
      },
      onPointerUp: stop,
      onPointerLeave: stop,
      onPointerCancel: stop,
      onKeyDown: (event) => {
        if (!required || !HOLD_KEYS.has(event.code)) return;
        // The button's own click (Enter on key down, Space on key up) must not act: only the completed hold does.
        event.preventDefault();
        if (!event.repeat) start();
      },
      onKeyUp: (event) => {
        if (!required || !HOLD_KEYS.has(event.code)) return;
        event.preventDefault();
        stop();
      },
      onBlur: stop,
      onClick: () => {
        if (!required && !disabled) latest.current.onConfirm();
      },
    },
  };
}

export interface HoldButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, keyof HoldHandlers["props"] | "children"> {
  readonly required: boolean;
  readonly onConfirm: () => void;
  readonly onCancel?: (() => void) | undefined;
  readonly children: ReactNode;
  readonly ms?: number;
  readonly ref?: Ref<HTMLButtonElement>;
}

/**
 * A button that, when `required`, acts only after it is held: a ring fills around it (in four steps under reduced motion). Its accessible
 * description says to hold, so a screen reader user knows a press alone does nothing.
 */
export function HoldButton({ required, onConfirm, onCancel, children, ms, className, disabled, ref, ...rest }: HoldButtonProps) {
  const { holding, props } = useHold({ required, onConfirm, onCancel, disabled, ms });
  return (
    <button
      type="button"
      ref={ref}
      {...rest}
      {...props}
      disabled={disabled}
      className={`studio-hold${className ? ` ${className}` : ""}`}
      data-hold={required || undefined}
      data-holding={holding || undefined}
      aria-description={required ? "Hold to confirm" : undefined}
    >
      {children}
      {required ? <HoldRing /> : null}
    </button>
  );
}

/** The progress ring a hold fills; place it inside any `position: relative` control that uses `useHold`. */
export function HoldRing() {
  return (
    <svg className="studio-hold-ring" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
      <rect x="2" y="2" width="96" height="96" rx="12" pathLength="100" />
    </svg>
  );
}
