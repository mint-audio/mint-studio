import type { Theme } from "./tokens";

const base = { stems: {}, font: "usual", heading: "usual", roundness: 1, spacing: 1, textSize: 1, iconWeight: 2, css: "" } as const;

/** Mint's default theme: the expected output of generating the default (see schemas/fixtures/theme-tokens/valid/mint.json). */
export const MINT_THEME: Theme = {
  ...base,
  name: "Mint",
  colors: {
    bg: "#111314", surface: "#191d20", elevated: "#252b2e", hover: "#343d40", line: "#424e50",
    text: "#f4f6f1", muted: "#b0bbb1", accent: "#3fe0a0", ink: "#04140d", danger: "#ff7a6b",
  },
};

const HIFI: Theme = {
  ...base,
  name: "Hi-Fi",
  colors: {
    bg: "#efe6d4", surface: "#f7f0e2", elevated: "#e7dbc3", hover: "#dccdaf", line: "#c3ae88",
    text: "#2a1a0e", muted: "#644c35", accent: "#80310f", ink: "#fff6e6", danger: "#950f26",
  },
  stems: { voice: "#80310f", drums: "#2a6f8f", bass: "#5a3a8f", rest: "#644c35" },
  font: "serif",
  heading: "serif",
  roundness: 0.5,
  iconWeight: 1.75,
  css: ".studio-deck { letter-spacing: 0.01em; }",
};

const MINIMAL: Theme = {
  ...base,
  name: "Minimal",
  colors: {
    bg: "#000000", surface: "#0a0a0a", elevated: "#161616", hover: "#222222", line: "#3a3a3a",
    text: "#ffffff", muted: "#bdbdbd", accent: "#ffd400", ink: "#000000", danger: "#ff6161",
  },
};

const TERMINAL: Theme = {
  ...base,
  name: "Terminal",
  colors: {
    bg: "#050803", surface: "#050803", elevated: "#101a0b", hover: "#1c3012", line: "#2f5a22",
    text: "#b6ff9c", muted: "#73b95d", accent: "#7dff57", ink: "#04140a", danger: "#ffb02e",
  },
  font: "terminal",
  heading: "terminal",
  roundness: 0,
  // VT323 is wide: at 1.1 a Booth deck's readouts (KEY, BPM and time, about 11.7 ch) fit the 246 px of an `s` deck.
  textSize: 1.1,
  iconWeight: 1.5,
};

/** Every built-in theme passes the text pairs at 4.5:1 and Booth's critical pairs at 7:1 (theme.test.ts checks it). */
export const BUILTIN_THEMES: readonly Theme[] = [MINT_THEME, HIFI, MINIMAL, TERMINAL];
