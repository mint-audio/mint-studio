import { contrast } from "./color";
import type { ColorToken, Theme } from "./tokens";

export const TEXT_CONTRAST = 4.5;

const PAIRS: readonly (readonly [ColorToken, ColorToken])[] = [
  ["text", "surface"], ["text", "bg"], ["text", "elevated"], ["muted", "surface"], ["muted", "bg"], ["muted", "elevated"], ["ink", "accent"],
];

export interface ContrastWarning {
  readonly foreground: ColorToken;
  readonly background: ColorToken;
  readonly ratio: number;
}

/** The required pairs (DESIGN.md, Tokens) that fall under 4.5:1. The theme still loads; settings shows these. */
export function contrastWarnings(theme: Theme): ContrastWarning[] {
  return PAIRS.map(([foreground, background]) => ({ foreground, background, ratio: contrast(theme.colors[foreground], theme.colors[background]) }))
    .filter(({ ratio }) => ratio < TEXT_CONTRAST);
}

/** Booth's critical-state contrast (DESIGN.md, Booth rules: Contrast). */
export const BOOTH_CONTRAST = 7;

/** The pairs Booth draws critical state with: `text` and `accent` on `bg` and `surface`, `ink` on `accent` and `danger`, `danger` on `bg`. */
export const BOOTH_PAIRS: readonly (readonly [ColorToken, ColorToken])[] = [
  ["text", "bg"], ["text", "surface"], ["accent", "bg"], ["accent", "surface"], ["ink", "accent"], ["ink", "danger"], ["danger", "bg"],
];

/** The Booth pairs that fall under 7:1. The theme still loads; the theme editor shows these. */
export function boothContrastWarnings(theme: Theme): ContrastWarning[] {
  return BOOTH_PAIRS.map(([foreground, background]) => ({ foreground, background, ratio: contrast(theme.colors[foreground], theme.colors[background]) }))
    .filter(({ ratio }) => ratio < BOOTH_CONTRAST);
}
