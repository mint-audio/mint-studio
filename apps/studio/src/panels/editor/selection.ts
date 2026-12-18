import type { Span } from "./model";

/**
 * Shift+arrow selection between bar boundaries: the end away from the cursor stays put (the anchor), the cursor's end moves to `next`.
 * Collapses to no selection when both ends meet.
 */
export function stepSelection(cursor: number, selection: Span | null, next: number): Span | null {
  const anchor = selection ? (cursor === selection.to ? selection.from : cursor === selection.from ? selection.to : cursor) : cursor;
  return next === anchor ? null : { from: Math.min(anchor, next), to: Math.max(anchor, next) };
}
