import { cloneElement, useCallback, useEffect, useId, useRef, useState, type FocusEvent, type HTMLAttributes, type PointerEvent, type ReactElement, type Ref } from "react";
import { createPortal } from "react-dom";
import { usePlacement, type Placement } from "./layer";
import "./tooltip.css";

/** Pointer rest before a tooltip shows; keyboard focus shows it at once. */
export const TOOLTIP_DELAY_MS = 500;

type TriggerProps = HTMLAttributes<HTMLElement> & { readonly ref?: Ref<HTMLElement>; readonly "data-hint"?: string };

export interface TooltipProps {
  /** The full text: a truncated value, or what an icon-only control does. */
  readonly text: string;
  /** One element that takes a ref (a button, a span). */
  readonly children: ReactElement<TriggerProps>;
  readonly placement?: Placement;
  readonly delay?: number;
  /** Show only when this answers true for the trigger (`Truncate` shows only when the text is cut). */
  readonly when?: (trigger: HTMLElement) => boolean;
}

function assignRef<T>(ref: Ref<T> | undefined, value: T | null): void {
  if (typeof ref === "function") ref(value);
  else if (ref) (ref as { current: T | null }).current = value;
}

/**
 * A floating label for the element it wraps. It is tied to the hint bar: the trigger gets `data-hint` (unless it has its own), so the
 * hint bar says the same thing, and while shown the tooltip is the trigger's `aria-describedby`. It never takes focus or pointer events,
 * and Escape or a press hides it.
 */
export function Tooltip({ text, children, placement = "top", delay = TOOLTIP_DELAY_MS, when }: TooltipProps) {
  const id = useId();
  const [trigger, setTrigger] = useState<HTMLElement | null>(null);
  const [open, setOpen] = useState(false);
  const layer = useRef<HTMLDivElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const at = usePlacement(layer, trigger, placement, open);

  const cancel = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  useEffect(() => cancel, []);
  const allowed = useCallback(() => text.length > 0 && trigger !== null && (when ? when(trigger) : true), [text, trigger, when]);
  const hide = useCallback(() => {
    cancel();
    setOpen(false);
  }, []);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") hide(); };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [open, hide]);

  const props = children.props;
  const childRef = props.ref;
  const setRef = useCallback((element: HTMLElement | null) => {
    setTrigger(element);
    assignRef(childRef, element);
  }, [childRef]);

  const describedBy = [props["aria-describedby"], open ? id : null].filter(Boolean).join(" ") || undefined;
  const wrapped = cloneElement(children, {
    ref: setRef,
    "data-hint": props["data-hint"] ?? text,
    "aria-describedby": describedBy,
    onPointerEnter: (event: PointerEvent<HTMLElement>) => {
      props.onPointerEnter?.(event);
      if (!allowed()) return;
      cancel();
      timer.current = setTimeout(() => setOpen(true), delay);
    },
    onPointerLeave: (event: PointerEvent<HTMLElement>) => { props.onPointerLeave?.(event); hide(); },
    onPointerDown: (event: PointerEvent<HTMLElement>) => { props.onPointerDown?.(event); hide(); },
    onFocus: (event: FocusEvent<HTMLElement>) => {
      props.onFocus?.(event);
      if (event.currentTarget.matches(":focus-visible") && allowed()) setOpen(true);
    },
    onBlur: (event: FocusEvent<HTMLElement>) => { props.onBlur?.(event); hide(); },
  });

  return (
    <>
      {wrapped}
      {open ? createPortal(
        <div ref={layer} id={id} role="tooltip" className="studio-tooltip" style={{ left: at?.x ?? 0, top: at?.y ?? 0, visibility: at ? "visible" : "hidden" }}>
          {text}
        </div>,
        document.body,
      ) : null}
    </>
  );
}

const isCut = (element: HTMLElement) => element.scrollWidth > element.clientWidth + 1;

export interface TruncateProps {
  readonly text: string;
  readonly className?: string;
}

/** One line of text that ends in "…" when it does not fit and then shows the full value in a tooltip and the hint bar (DESIGN.md, Panels). */
export function Truncate({ text, className }: TruncateProps) {
  return (
    <Tooltip text={text} when={isCut}>
      <span className={`studio-truncate${className ? ` ${className}` : ""}`}>{text}</span>
    </Tooltip>
  );
}
