import { useRef, type KeyboardEvent, type ReactNode, type Ref } from "react";
import { rovingTarget } from "./roving";
import "./segmented.css";

export interface SegmentOption<Value extends string | number> {
  readonly value: Value;
  /** Visible text; also the accessible name unless `ariaLabel` is given. */
  readonly label: ReactNode;
  readonly ariaLabel?: string;
  /** What the hint bar says for this option. */
  readonly hint?: string;
  readonly disabled?: boolean;
  /** Why it is disabled, for the hint bar. */
  readonly disabledReason?: string;
}

export interface SegmentedControlProps<Value extends string | number> {
  /** Accessible name of the group ("Workspace", "Quantize"). */
  readonly label: string;
  readonly options: readonly SegmentOption<Value>[];
  readonly value: Value | null;
  readonly onChange: (value: Value) => void;
  /** The registry command the control runs: the hint bar prints its key. */
  readonly command?: string;
  readonly disabled?: boolean;
  /** `studio` 32 px, `compact` 28 px for dense headers, `booth` at least 44 px per segment (DESIGN.md, Booth rules). */
  readonly size?: "studio" | "booth" | "compact";
  /** Stretch to the container's width, segments sharing it equally (forms, side columns). */
  readonly block?: boolean;
  readonly className?: string;
  /** The group element, for callers that move focus into it (the checked segment is its tab stop). */
  readonly ref?: Ref<HTMLDivElement>;
}

/**
 * One choice of a few (`role="radiogroup"`). One tab stop; ←/→ (and ↑/↓), Home and End move and select at once, as a radio group does.
 * The chosen segment is filled and also marked by weight and an inset bar, so colour is not the only signal.
 */
export function SegmentedControl<Value extends string | number>({ label, options, value, onChange, command, disabled = false, size = "studio", block = false, className, ref }: SegmentedControlProps<Value>) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const selected = options.findIndex((option) => option.value === value);
  const isDisabled = (index: number) => disabled || Boolean(options[index]?.disabled);
  const tabStop = selected >= 0 && !isDisabled(selected) ? selected : options.findIndex((_, index) => !isDisabled(index));

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>, from: number) => {
    const to = rovingTarget(event, from, options.length, isDisabled, "both");
    if (to === null) return;
    event.preventDefault();
    refs.current[to]?.focus();
    const option = options[to]!;
    if (option.value !== value) onChange(option.value);
  };

  return (
    <div role="radiogroup" aria-label={label} aria-disabled={disabled || undefined} ref={ref} className={`studio-segmented${className ? ` ${className}` : ""}`} data-size={size} data-block={block || undefined}>
      {options.map((option, index) => {
        const checked = index === selected;
        return (
          <button
            key={String(option.value)}
            ref={(element) => { refs.current[index] = element; }}
            type="button"
            role="radio"
            aria-checked={checked}
            aria-label={option.ariaLabel}
            tabIndex={index === tabStop ? 0 : -1}
            disabled={isDisabled(index)}
            className="studio-segment"
            data-hint={option.hint ?? (typeof option.label === "string" ? `${label}: ${option.label}` : option.ariaLabel ?? label)}
            data-hint-disabled={option.disabledReason}
            data-command={command}
            onClick={() => { if (!checked) onChange(option.value); }}
            onKeyDown={(event) => onKeyDown(event, index)}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
