import { BOOTH_CONTRAST, TEXT_CONTRAST, boothContrastWarnings, contrast, contrastWarnings, stemColors, type ColorToken, type StemId, type Theme } from "@mint-studio/theme";

/** One contrast pair a theme fails, with the rule it breaks. */
export interface ContrastIssue {
  readonly rule: "text" | "booth" | "stem";
  readonly foreground: string;
  readonly background: string;
  readonly ratio: number;
  readonly needed: number;
}

const STEM_CONTRAST = 3;

const TOKEN_NAME: Readonly<Record<ColorToken, string>> = {
  bg: "background", surface: "surface", elevated: "elevated", hover: "hover", line: "line", text: "text", muted: "muted text", accent: "accent", ink: "ink", danger: "danger",
};
const STEM_NAME: Readonly<Record<StemId, string>> = { voice: "vocals", drums: "drums", bass: "bass", rest: "music" };

/**
 * Every pair a theme fails: the required text pairs at 4.5:1 (Mint's `hardToRead`), the Booth pairs at 7:1, and stem colours the theme
 * gives itself under 3:1 against `surface` (derived ones are lifted to 3:1 already). The theme loads anyway; the panel says so.
 */
export function contrastIssues(theme: Theme): readonly ContrastIssue[] {
  const text = contrastWarnings(theme).map((warning): ContrastIssue => ({
    rule: "text", foreground: TOKEN_NAME[warning.foreground], background: TOKEN_NAME[warning.background], ratio: warning.ratio, needed: TEXT_CONTRAST,
  }));
  const booth = boothContrastWarnings(theme).map((pair): ContrastIssue => ({ rule: "booth", foreground: TOKEN_NAME[pair.foreground], background: TOKEN_NAME[pair.background], ratio: pair.ratio, needed: BOOTH_CONTRAST }));
  const stems = stemColors(theme);
  const stem = (Object.keys(theme.stems) as StemId[])
    .map((id) => ({ id, ratio: contrast(stems[id], theme.colors.surface) }))
    .filter((pair) => pair.ratio < STEM_CONTRAST)
    .map((pair): ContrastIssue => ({ rule: "stem", foreground: `${STEM_NAME[pair.id]} stem`, background: "surface", ratio: pair.ratio, needed: STEM_CONTRAST }));
  return [...text, ...booth, ...stem];
}

/** "3 readability warnings" or "Readable everywhere", for a theme card. */
export function issueSummary(issues: readonly ContrastIssue[]): string {
  if (issues.length === 0) return "Readable everywhere";
  const text = issues.filter((issue) => issue.rule === "text").length;
  if (text > 0) return `${text} hard to read`;
  return `${issues.length} below Booth contrast`;
}
