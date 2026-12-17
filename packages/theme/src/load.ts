import { MINT_THEME } from "./builtin";
import { isHexColor } from "./color";
import { sanitizeThemeCss } from "./css";
import { COLOR_TOKENS, CSS_MAX, FONT_IDS, NAME_MAX, RANGES, STEM_IDS, type ColorToken, type FontId, type StemId, type Theme } from "./tokens";

export interface LoadOptions {
  /** The theme was installed by the user on this machine; only then is its `css` applied (DESIGN.md, Loading and fallback, rule 5). */
  readonly trusted: boolean;
}

export type LoadResult =
  | { readonly ok: true; readonly theme: Theme; readonly notes: readonly string[] }
  | { readonly ok: false; readonly reason: string };

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);

/** Lenient loading as DESIGN.md specifies: a bad field falls back to its default and is reported in `notes`; nothing is clamped. */
export function loadTheme(input: unknown, options: LoadOptions): LoadResult {
  let document = input;
  if (typeof input === "string") {
    try {
      document = JSON.parse(input);
    } catch {
      return { ok: false, reason: "The theme is not valid JSON." };
    }
  }
  if (!isRecord(document)) return { ok: false, reason: "The theme is not a JSON object." };
  const name = typeof document.name === "string" ? document.name.trim() : "";
  if (name === "") return { ok: false, reason: "The theme has no name." };
  if (!isRecord(document.colors)) return { ok: false, reason: "The theme has no colors." };

  const notes: string[] = [];
  const colors = {} as Record<ColorToken, string>;
  for (const token of COLOR_TOKENS) {
    const value = document.colors[token];
    if (isHexColor(value)) colors[token] = value.toLowerCase();
    else {
      colors[token] = MINT_THEME.colors[token];
      notes.push(`Color "${token}" is missing or not #rrggbb; using Mint's.`);
    }
  }

  const stems: Partial<Record<StemId, string>> = {};
  if (document.stems !== undefined && !isRecord(document.stems)) notes.push('"stems" is not an object; deriving stem colors.');
  else if (isRecord(document.stems)) {
    for (const stem of STEM_IDS) {
      const value = document.stems[stem];
      if (isHexColor(value)) stems[stem] = value.toLowerCase();
      else if (value !== undefined) notes.push(`Stem color "${stem}" is not #rrggbb; deriving it.`);
    }
  }

  const font = (key: "font" | "heading"): FontId => {
    const value = document[key];
    if (value === undefined) return "usual";
    if (typeof value === "string" && (FONT_IDS as string[]).includes(value)) return value as FontId;
    notes.push(`"${key}" is not a known font; using "usual".`);
    return "usual";
  };
  const number = (key: keyof typeof RANGES): number => {
    const { min, max, fallback } = RANGES[key];
    const value = document[key];
    if (value === undefined) return fallback;
    if (typeof value === "number" && Number.isFinite(value) && value >= min && value <= max) return value;
    notes.push(`"${key}" must be a number from ${min} to ${max}; using ${fallback}.`);
    return fallback;
  };

  let css = "";
  if (typeof document.css === "string" && document.css.trim() !== "") {
    if (!options.trusted) notes.push("The theme's CSS was dropped because the theme is not installed locally.");
    else if (document.css.length > CSS_MAX) notes.push("The theme's CSS is longer than 20000 characters and was dropped.");
    else {
      const clean = sanitizeThemeCss(document.css);
      if (clean === null) notes.push("The theme's CSS was dropped: it may only style :root and .studio-* classes and cannot load anything.");
      else css = clean;
    }
  } else if (document.css !== undefined && typeof document.css !== "string") notes.push('"css" is not a string; ignoring it.');

  const shown = name.length > NAME_MAX ? name.slice(0, NAME_MAX) : name;
  if (shown !== name) notes.push(`The name is longer than ${NAME_MAX} characters and was shortened.`);

  const theme: Theme = {
    name: shown, colors, stems, font: font("font"), heading: font("heading"),
    roundness: number("roundness"), spacing: number("spacing"), textSize: number("textSize"), iconWeight: number("iconWeight"), css,
  };
  return { ok: true, theme, notes };
}
