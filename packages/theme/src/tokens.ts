export const COLOR_TOKENS = ["bg", "surface", "elevated", "hover", "line", "text", "muted", "accent", "ink", "danger"] as const;
export type ColorToken = (typeof COLOR_TOKENS)[number];

export const STEM_IDS = ["voice", "drums", "bass", "rest"] as const;
export type StemId = (typeof STEM_IDS)[number];

export const FONT_STACKS = {
  usual: '"Figtree", system-ui, "Segoe UI", -apple-system, "SF Pro Text", "Cantarell", "Noto Sans", sans-serif',
  mono: '"JetBrains Mono", ui-monospace, "Cascadia Mono", Menlo, "DejaVu Sans Mono", monospace',
  serif: 'Lora, "Iowan Old Style", Georgia, "Noto Serif", serif',
  round: 'Nunito, system-ui, "Segoe UI", "SF Pro Rounded", sans-serif',
  wide: 'Orbitron, "Segoe UI", system-ui, sans-serif',
  terminal: 'VT323, ui-monospace, Consolas, Menlo, "DejaVu Sans Mono", monospace',
  hand: '"Patrick Hand", "Segoe Print", "Bradley Hand", cursive',
  pixel: '"Pixelify Sans", ui-monospace, monospace',
  block: "Monocraft, ui-monospace, monospace",
} as const;
export type FontId = keyof typeof FONT_STACKS;
export const FONT_IDS = Object.keys(FONT_STACKS) as FontId[];

export interface Range {
  readonly min: number;
  readonly max: number;
  readonly fallback: number;
}
export const RANGES = {
  roundness: { min: 0, max: 2, fallback: 1 },
  spacing: { min: 0.85, max: 1.2, fallback: 1 },
  textSize: { min: 0.85, max: 1.25, fallback: 1 },
  iconWeight: { min: 1, max: 3.5, fallback: 2 },
} as const satisfies Record<string, Range>;

export const NAME_MAX = 40;
export const CSS_MAX = 20000;

/** A theme with every field resolved. `stems` holds only the colors the theme gave explicitly. */
export interface Theme {
  readonly name: string;
  readonly colors: Readonly<Record<ColorToken, string>>;
  readonly stems: Readonly<Partial<Record<StemId, string>>>;
  readonly font: FontId;
  readonly heading: FontId;
  readonly roundness: number;
  readonly spacing: number;
  readonly textSize: number;
  readonly iconWeight: number;
  readonly css: string;
}
