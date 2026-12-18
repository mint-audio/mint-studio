import { contrast, hslToRgb, luminance, mixColor, parseHex, rgbToHsl, toHex, withContrast } from "./color";
import { BOOTH_SIZES, FONT_STACKS, STEM_IDS, type ColorToken, type StemId, type Theme } from "./tokens";

export type CssVars = Readonly<Record<string, string>>;

export interface ResolveOptions {
  readonly reducedMotion: boolean;
}

const STEM_MIN_CONTRAST = 3;
const TEXT_SCALE = [
  ["xs", 0.75, 1], ["sm", 0.875, 1.25], ["md", 1, 1.5], ["lg", 1.25, 1.75], ["xl", 1.5, 2], ["deck", 2, 2.25],
] as const;
const SPACE_STEPS = [1, 2, 3, 4, 6, 8, 12] as const;

const rem = (value: number) => `${+value.toFixed(4)}rem`;

const shiftHue = (color: string, degrees: number): string => {
  const [h, s, l] = rgbToHsl(parseHex(color));
  return toHex(hslToRgb([h + degrees, s, l]));
};

/** Stem colors per DESIGN.md: a theme's own entry is used as given, the rest derive from the accent and are lifted to 3:1 against the surface. */
export function stemColors(theme: Theme): Record<StemId, string> {
  const { accent, muted, surface } = theme.colors;
  const derived: Record<StemId, string> = { voice: accent, drums: shiftHue(accent, -120), bass: shiftHue(accent, 90), rest: muted };
  const out = {} as Record<StemId, string>;
  for (const stem of STEM_IDS) out[stem] = theme.stems[stem] ?? withContrast(derived[stem], surface, STEM_MIN_CONTRAST);
  return out;
}

export const isLightTheme = (theme: Theme): boolean => luminance(theme.colors.surface) > 0.3;

/** Every `--studio-*` custom property for a theme (DESIGN.md, Tokens). Panels use these and never compute colors themselves. */
export function themeToCssVars(theme: Theme, { reducedMotion }: ResolveOptions): CssVars {
  const { colors } = theme;
  const vars: Record<string, string> = {};
  for (const token of Object.keys(colors) as ColorToken[]) vars[`--studio-${token}`] = colors[token];

  const [r, g, b] = parseHex(colors.bg);
  vars["--studio-accent-soft"] = mixColor(colors.surface, colors.accent, 0.18);
  vars["--studio-accent-strong"] = mixColor(colors.accent, colors.text, 0.2);
  vars["--studio-scrim"] = `rgb(${r} ${g} ${b} / 0.72)`;

  const stems = stemColors(theme);
  for (const stem of STEM_IDS) vars[`--studio-stem-${stem}`] = stems[stem];

  vars["--studio-font"] = FONT_STACKS[theme.font];
  vars["--studio-font-heading"] = FONT_STACKS[theme.heading];
  for (const [step, size, line] of TEXT_SCALE) {
    vars[`--studio-text-${step}`] = rem(size * theme.textSize);
    vars[`--studio-text-${step}-line`] = rem(line * theme.textSize);
  }

  vars["--studio-target-booth"] = `${BOOTH_SIZES.target}px`;
  vars["--studio-target-transport"] = `${BOOTH_SIZES.transport}px`;
  vars["--studio-target-pad"] = `${BOOTH_SIZES.pad}px`;
  vars["--studio-text-readout"] = `max(28px, ${rem(2 * theme.textSize)})`;

  for (const step of SPACE_STEPS) vars[`--studio-space-${step}`] = rem((step / 4) * theme.spacing);
  vars["--studio-space-control-gap"] = "var(--studio-space-2)";
  vars["--studio-space-panel"] = "var(--studio-space-4)";
  vars["--studio-space-section"] = "var(--studio-space-8)";

  vars["--studio-radius-control"] = rem(0.75 * theme.roundness);
  vars["--studio-radius-surface"] = rem(1 * theme.roundness);
  vars["--studio-radius-pill"] = theme.roundness > 0 ? "9999px" : "0";

  const alpha = isLightTheme(theme) ? 0.5 : 1;
  vars["--studio-elevation-0"] = "none";
  vars["--studio-elevation-1"] = `0 4px 16px rgb(0 0 0 / ${0.35 * alpha})`;
  vars["--studio-elevation-2"] = `0 12px 40px rgb(0 0 0 / ${0.5 * alpha})`;

  vars["--studio-motion-fast"] = reducedMotion ? "0ms" : "100ms";
  vars["--studio-motion-base"] = reducedMotion ? "0ms" : "180ms";
  vars["--studio-motion-slow"] = reducedMotion ? "0ms" : "280ms";
  vars["--studio-ease"] = "cubic-bezier(0.2, 0, 0, 1)";

  // When the accent is too faint against the surface, text fills the gap inside the accent outline.
  vars["--studio-focus-ring"] = "2px solid var(--studio-accent)";
  vars["--studio-focus-ring-offset"] = "2px";
  vars["--studio-focus-ring-inner"] = contrast(colors.accent, colors.surface) >= 3 ? "0 0 0 0 transparent" : "0 0 0 2px var(--studio-text)";

  vars["--studio-icon-weight"] = String(theme.iconWeight);
  return vars;
}

/** Applies the vars to `root` and removes any `--studio-*` property a previous theme set that this one does not. */
export function applyCssVars(root: HTMLElement, vars: CssVars): void {
  for (let at = root.style.length - 1; at >= 0; at -= 1) {
    const name = root.style.item(at);
    if (name.startsWith("--studio-") && !(name in vars)) root.style.removeProperty(name);
  }
  for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);
}
