import { useRef, type KeyboardEvent } from "react";
import "./rating.css";

export const RATING_MAX = 5;

export interface RatingProps {
  /** 0 (unrated) to 5. */
  readonly value: number;
  /** Absent: a read-only display. */
  readonly onChange?: (value: number) => void;
  /** Whose rating ("Rating of Night Drive"). */
  readonly label?: string;
  readonly disabled?: boolean;
  readonly size?: "compact" | "studio" | "booth";
}

const STAR = "M12 3.2l2.6 5.5 6 .8-4.4 4.2 1.1 6-5.3-2.9-5.3 2.9 1.1-6L3.4 9.5l6-.8z";
const stars = (count: number) => `${count} star${count === 1 ? "" : "s"}`;

function Star({ filled }: { readonly filled: boolean }) {
  return (
    <svg className="studio-rating-star" viewBox="0 0 24 24" aria-hidden="true" focusable="false" data-filled={filled || undefined}>
      <path d={STAR} />
    </svg>
  );
}

/**
 * Stars 0–5 (library-track `rating`). Editable: a radio group; click a star, press it again to clear; ←/→ step, Home clears, End gives five,
 * and 0–5 type a value. Filled and hollow stars differ in shape, not only colour.
 */
export function Rating({ value, onChange, label = "Rating", disabled = false, size = "studio" }: RatingProps) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const rating = Math.max(0, Math.min(RATING_MAX, Math.round(value)));
  if (!onChange) {
    return (
      <span className="studio-rating" role="img" aria-label={rating === 0 ? `${label}: unrated` : `${label}: ${stars(rating)} of ${RATING_MAX}`} data-size={size} data-readonly="">
        {Array.from({ length: RATING_MAX }, (_, at) => <Star key={at} filled={at < rating} />)}
      </span>
    );
  }
  const set = (next: number) => {
    const clamped = Math.max(0, Math.min(RATING_MAX, next));
    if (clamped !== rating) onChange(clamped);
    refs.current[Math.max(0, clamped - 1)]?.focus();
  };
  const onKeyDown = (event: KeyboardEvent<HTMLSpanElement>) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const keys: Record<string, () => void> = {
      ArrowRight: () => set(rating + 1), ArrowUp: () => set(rating + 1),
      ArrowLeft: () => set(rating - 1), ArrowDown: () => set(rating - 1),
      Home: () => set(0), End: () => set(RATING_MAX), Delete: () => set(0), Backspace: () => set(0),
    };
    const action = keys[event.key] ?? (/^[0-5]$/.test(event.key) ? () => set(Number(event.key)) : undefined);
    if (!action) return;
    event.preventDefault();
    event.stopPropagation();
    action();
  };
  return (
    <span className="studio-rating" role="radiogroup" aria-label={label} aria-disabled={disabled || undefined} data-size={size} onKeyDown={disabled ? undefined : onKeyDown}>
      {Array.from({ length: RATING_MAX }, (_, at) => {
        const count = at + 1;
        return (
          <button
            key={count}
            ref={(element) => { refs.current[at] = element; }}
            type="button"
            role="radio"
            aria-checked={count === rating}
            aria-label={stars(count)}
            tabIndex={count === Math.max(1, rating) ? 0 : -1}
            disabled={disabled}
            className="studio-rating-button"
            data-hint={count === rating ? `Clear the rating (${stars(count)} now)` : `Rate ${stars(count)}`}
            onClick={() => set(count === rating ? 0 : count)}
          >
            <Star filled={count <= rating} />
          </button>
        );
      })}
    </span>
  );
}
