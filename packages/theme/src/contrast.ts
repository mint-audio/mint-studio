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
