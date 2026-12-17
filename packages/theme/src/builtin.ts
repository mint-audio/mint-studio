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
    text: "#2a1a0e", muted: "#644c35", accent: "#9a3b12", ink: "#fff6e6", danger: "#a1260f",
  },
  stems: { voice: "#9a3b12", drums: "#2a6f8f", bass: "#5a3a8f", rest: "#644c35" },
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
    text: "#ffffff", muted: "#bdbdbd", accent: "#ffd400", ink: "#000000", danger: "#ff5050",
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
  textSize: 1.2,
  iconWeight: 1.5,
};

export const BUILTIN_THEMES: readonly Theme[] = [MINT_THEME, HIFI, MINIMAL, TERMINAL];
