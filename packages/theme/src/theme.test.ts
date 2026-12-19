import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { BOOTH_SIZES, BUILTIN_THEMES, MINT_THEME, boothContrastWarnings, contrast, contrastWarnings, loadTheme, sanitizeThemeCss, stemColors, themeToCssVars } from "./index";

const FIXTURES = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../../schemas/fixtures/theme-tokens");
const fixture = (kind: "valid" | "invalid", name: string): unknown => JSON.parse(readFileSync(path.join(FIXTURES, kind, `${name}.json`), "utf8"));
const names = (kind: "valid" | "invalid") => readdirSync(path.join(FIXTURES, kind)).map((file) => file.replace(/\.json$/, ""));
const trusted = { trusted: true };

describe("loadTheme against the schema fixtures", () => {
  it.each(names("valid"))("loads valid fixture %s without notes", (name) => {
    const result = loadTheme(fixture("valid", name), trusted);
    expect(result).toMatchObject({ ok: true, notes: [] });
  });

  it("Mint's fixture is the built-in Mint theme", () => {
    const result = loadTheme(fixture("valid", "mint"), trusted);
    expect(result.ok && result.theme).toEqual(MINT_THEME);
  });

  it("every built-in theme is its fixture", () => {
    for (const [fixtureName, builtin] of [["hifi-light", "Hi-Fi"], ["minimal", "Minimal"], ["terminal", "Terminal"]] as const) {
      const result = loadTheme(fixture("valid", fixtureName), trusted);
      expect(result.ok && result.theme).toEqual(BUILTIN_THEMES.find((theme) => theme.name === builtin));
    }
  });

  it.each(["blank-name", "missing-name", "missing-colors"])("rejects %s and keeps the current theme", (name) => {
    expect(loadTheme(fixture("invalid", name), trusted).ok).toBe(false);
  });

  it.each([
    ["color-name-not-hex", (t: typeof MINT_THEME) => t.colors.bg, MINT_THEME.colors.bg],
    ["short-hex", (t: typeof MINT_THEME) => t.colors.bg, MINT_THEME.colors.bg],
    ["missing-color-token", (t: typeof MINT_THEME) => t.colors.danger, MINT_THEME.colors.danger],
    ["roundness-negative", (t: typeof MINT_THEME) => t.roundness, 1],
    ["spacing-out-of-range", (t: typeof MINT_THEME) => t.spacing, 1],
    ["text-size-out-of-range", (t: typeof MINT_THEME) => t.textSize, 1],
    ["icon-weight-string", (t: typeof MINT_THEME) => t.iconWeight, 2],
    ["unknown-font", (t: typeof MINT_THEME) => t.font, "usual"],
  ])("falls back per field for %s", (name, pick, expected) => {
    const result = loadTheme(fixture("invalid", name), trusted);
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(pick(result.theme)).toBe(expected);
      expect(result.notes).toHaveLength(1);
    }
  });

  it("derives a stem color when the theme's entry is invalid", () => {
    const result = loadTheme(fixture("invalid", "bad-stem-color"), trusted);
    expect(result.ok && result.theme.stems).toEqual({});
  });

  it.each(["unknown-property", "unknown-color-token"])("ignores unknown members in %s", (name) => {
    expect(loadTheme(fixture("invalid", name), trusted)).toMatchObject({ ok: true, notes: [] });
  });

  it("rejects non-objects and invalid JSON", () => {
    expect(loadTheme("[1]", trusted).ok).toBe(false);
    expect(loadTheme("{", trusted).ok).toBe(false);
  });

  it("lowercases colors", () => {
    const document = fixture("valid", "hifi-light") as { colors: { accent: string } };
    expect(document.colors.accent).not.toBe(document.colors.accent.toLowerCase());
    const result = loadTheme(document, trusted);
    expect(result.ok && result.theme.colors.accent).toBe(document.colors.accent.toLowerCase());
  });
});

describe("theme css", () => {
  const document = { ...(fixture("valid", "hifi-light") as object) };

  it("is dropped for a theme that is not installed locally", () => {
    const result = loadTheme(document, { trusted: false });
    expect(result).toMatchObject({ ok: true, theme: { css: "" } });
    expect(result.ok && result.notes).toHaveLength(1);
  });

  it.each([
    ".studio-deck { background: url(https://example.com/a.png); }",
    "@import 'https://example.com/a.css';",
    "body { color: red; }",
    ".studio-deck { }  .other { }",
    "@media (min-width: 1px) { .studio-deck { color: red; } }",
    ":root { --x: \\75rl(a); }",
  ])("rejects %s", (css) => {
    expect(sanitizeThemeCss(css)).toBeNull();
  });

  it("accepts :root and .studio-* rules", () => {
    expect(sanitizeThemeCss(":root { --studio-accent: #fff; } .studio-deck:hover, .studio-button { color: var(--studio-text); }")).not.toBeNull();
  });
});

describe("themeToCssVars", () => {
  const vars = themeToCssVars(MINT_THEME, { reducedMotion: false });

  it("writes the ten colors, derived colors and scale", () => {
    expect(vars["--studio-bg"]).toBe("#111314");
    expect(vars["--studio-accent-soft"]).toBe("#204037");
    expect(vars["--studio-accent-strong"]).toBe("#63e4b0");
    expect(vars["--studio-scrim"]).toBe("rgb(17 19 20 / 0.72)");
    expect(vars["--studio-text-deck"]).toBe("2rem");
    expect(vars["--studio-space-4"]).toBe("1rem");
    expect(vars["--studio-radius-control"]).toBe("0.75rem");
    expect(vars["--studio-radius-pill"]).toBe("9999px");
    expect(vars["--studio-motion-base"]).toBe("180ms");
  });

  it("writes the Booth sizes as constants that text size and spacing never shrink", () => {
    const small = themeToCssVars({ ...MINT_THEME, textSize: 0.85, spacing: 0.85 }, { reducedMotion: false });
    expect([small["--studio-target-booth"], small["--studio-target-transport"], small["--studio-target-pad"]]).toEqual(["44px", "64px", "56px"]);
    expect(small["--studio-text-readout"]).toBe("max(28px, 1.7rem)");
    expect(BOOTH_SIZES.deck).toBe(252);
  });

  it("zeroes motion for reduced motion", () => {
    const reduced = themeToCssVars(MINT_THEME, { reducedMotion: true });
    expect(["fast", "base", "slow"].map((step) => reduced[`--studio-motion-${step}`])).toEqual(["0ms", "0ms", "0ms"]);
  });

  it("scales type, spacing and radii, and goes square at roundness 0", () => {
    const terminal = BUILTIN_THEMES.find((theme) => theme.name === "Terminal")!;
    const scaled = themeToCssVars(terminal, { reducedMotion: false });
    expect(scaled["--studio-text-md"]).toBe("1.1rem");
    expect(scaled["--studio-radius-pill"]).toBe("0");
    expect(scaled["--studio-radius-control"]).toBe("0rem");
  });

  it("halves shadow alpha on light themes", () => {
    const light = themeToCssVars(BUILTIN_THEMES.find((theme) => theme.name === "Hi-Fi")!, { reducedMotion: false });
    expect(light["--studio-elevation-1"]).toContain("0.175");
  });

  it("draws the focus ring with an inner text ring only when the accent is too faint", () => {
    expect(vars["--studio-focus-ring-inner"]).toBe("0 0 0 0 transparent");
    const faint = { ...MINT_THEME, colors: { ...MINT_THEME.colors, accent: "#2a3033" } };
    expect(themeToCssVars(faint, { reducedMotion: false })["--studio-focus-ring-inner"]).toContain("var(--studio-text)");
  });
});

describe("stem colors", () => {
  it("keeps Mint's voice and rest and turns the accent's hue for drums and bass", () => {
    const stems = stemColors(MINT_THEME);
    expect(stems.voice).toBe("#3fe0a0");
    expect(stems.rest).toBe("#b0bbb1");
    expect(stems.drums).toBe("#e0a03f");
    expect(stems.bass).toBe("#6051e3");
  });

  it("lifts every derived color to 3:1 against the surface, in every built-in theme", () => {
    for (const theme of BUILTIN_THEMES) {
      const stems = stemColors(theme);
      for (const stem of ["voice", "drums", "bass", "rest"] as const) {
        if (theme.stems[stem] === undefined) expect(contrast(stems[stem], theme.colors.surface)).toBeGreaterThanOrEqual(3);
        else expect(stems[stem]).toBe(theme.stems[stem]);
      }
    }
  });

  it("derives a lighter color on a dark surface and a darker one on a light surface", () => {
    const base = { ...MINT_THEME, colors: { ...MINT_THEME.colors, accent: "#0f6b4a", surface: "#191d20" } };
    expect(contrast(stemColors(base).voice, "#191d20")).toBeGreaterThanOrEqual(3);
    const light = { ...MINT_THEME, colors: { ...MINT_THEME.colors, accent: "#a8f0d0", surface: "#f7f0e2" } };
    expect(contrast(stemColors(light).voice, "#f7f0e2")).toBeGreaterThanOrEqual(3);
  });
});

describe("contrastWarnings", () => {
  it("is silent for Mint and names failing pairs", () => {
    expect(contrastWarnings(MINT_THEME)).toEqual([]);
    const bad = { ...MINT_THEME, colors: { ...MINT_THEME.colors, ink: "#3fe0a1" } };
    expect(contrastWarnings(bad).map(({ foreground, background }) => `${foreground}/${background}`)).toEqual(["ink/accent"]);
  });

  it.each(BUILTIN_THEMES.map((theme) => [theme.name, theme] as const))("passes every text, Booth and stem check in the built-in %s theme", (_, theme) => {
    const named = (warnings: readonly { foreground: string; background: string; ratio: number }[]) =>
      warnings.map(({ foreground, background, ratio }) => `${foreground} on ${background} ${ratio.toFixed(2)}:1`);
    expect(named(contrastWarnings(theme))).toEqual([]);
    expect(named(boothContrastWarnings(theme))).toEqual([]);
    const stems = stemColors(theme);
    for (const stem of Object.keys(theme.stems) as (keyof typeof stems)[]) expect(contrast(stems[stem], theme.colors.surface)).toBeGreaterThanOrEqual(3);
  });

  it("names the Booth pairs under 7:1", () => {
    const dim = { ...MINT_THEME, colors: { ...MINT_THEME.colors, danger: "#c05040" } };
    expect(boothContrastWarnings(dim).map(({ foreground, background }) => `${foreground}/${background}`)).toEqual(["ink/danger", "danger/bg"]);
  });

  it("matches the WCAG reference ratio for black on white", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
  });
});
