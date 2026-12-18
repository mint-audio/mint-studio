import type { KeyboardEvent } from "react";

export type Orientation = "horizontal" | "vertical";

/**
 * The index a roving-focus key moves to among `count` items, skipping disabled ones and wrapping at the ends: arrows along the
 * orientation (both pairs when `both`), Home and End. Null for any other key.
 */
export function rovingTarget(event: Pick<KeyboardEvent, "key">, from: number, count: number, isDisabled: (index: number) => boolean, orientation: Orientation | "both"): number | null {
  const next = orientation === "vertical" ? ["ArrowDown"] : orientation === "horizontal" ? ["ArrowRight"] : ["ArrowRight", "ArrowDown"];
  const previous = orientation === "vertical" ? ["ArrowUp"] : orientation === "horizontal" ? ["ArrowLeft"] : ["ArrowLeft", "ArrowUp"];
  const step = next.includes(event.key) ? 1 : previous.includes(event.key) ? -1 : 0;
  const scan = (start: number, by: number): number | null => {
    for (let moved = 0; moved < count; moved += 1) {
      const at = (((start + by * moved) % count) + count) % count;
      if (!isDisabled(at)) return at;
    }
    return null;
  };
  if (count === 0) return null;
  if (step !== 0) return scan(from + step, step);
  if (event.key === "Home") return scan(0, 1);
  if (event.key === "End") return scan(count - 1, -1);
  return null;
}
