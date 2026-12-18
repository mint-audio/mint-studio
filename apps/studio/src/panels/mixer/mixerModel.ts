import type { Workspace } from "../../bridge/control";
import type { ControlValue, DeckId } from "../../bridge/engine";
import { Store } from "../../state/store";

/** Pages that change what every channel strip shows above its fader. */
export type StripPage = "eq" | "gain" | "route" | "stems";
/** Pages that replace the strips with another section of the desk; channel faders stay reachable on the other pages. */
export type DeskPage = "pads" | "master";
export type MixerPage = StripPage | DeskPage;

export interface PageSpec {
  readonly id: MixerPage;
  /** The page switch's text. */
  readonly label: string;
  /** What the page holds, for its accessible name, the menu and the hint bar. */
  readonly title: string;
}

export const PAGES: readonly PageSpec[] = [
  { id: "eq", label: "EQ", title: "Trim, EQ, kills and filter" },
  { id: "gain", label: "Gain", title: "Trim and gain" },
  { id: "route", label: "FX", title: "Effect sends" },
  { id: "stems", label: "Stems", title: "Stem levels and kills" },
  { id: "pads", label: "Pads", title: "Pad grid rows" },
  { id: "master", label: "Master", title: "Master, headphones, crossfader curve, master effects and recording" },
];

export const isStripPage = (page: MixerPage): page is StripPage => page !== "pads" && page !== "master";

/**
 * The page each workspace shows. It lives outside the panel so it survives a workspace switch (the panel unmounts) and a dock
 * rearrange, like every other piece of local UI state (DESIGN.md, Switching).
 */
export const mixerPages = new Store<Readonly<Record<Workspace, MixerPage>>>({ studio: "eq", booth: "eq" });

export const control = (deck: DeckId, name: string) => `deck.${deck}.${name}`;

export const numberOf = (value: ControlValue | undefined, fallback: number): number => (typeof value === "number" && Number.isFinite(value) ? value : fallback);

/** "Filter off", "Low-pass 40%", "High-pass 25%": a filter's position in words (−1 low-pass … 0 off … 1 high-pass). */
export function filterText(value: number): string {
  if (Math.abs(value) < 0.005) return "Filter off";
  return `${value < 0 ? "Low-pass" : "High-pass"} ${Math.round(Math.abs(value) * 100)}%`;
}

/** The short form under a filter knob: "Off", "LP 40", "HP 25". */
export function filterShort(value: number): string {
  if (Math.abs(value) < 0.005) return "Off";
  return `${value < 0 ? "LP" : "HP"} ${Math.round(Math.abs(value) * 100)}`;
}

/** Decibels with a sign and one decimal, "−3.2 dB", "+1.0 dB", "0.0 dB". */
export function formatDb(db: number): string {
  const rounded = Math.round(db * 10) / 10;
  if (rounded === 0) return "0.0 dB";
  return `${rounded < 0 ? "−" : "+"}${Math.abs(rounded).toFixed(1)} dB`;
}

/** The library's auto-gain for a track, clamped to what `deck.trim` accepts; null when the track has no loudness analysis. */
export function autoGainDb(gainDb: number | null | undefined): number | null {
  if (gainDb === null || gainDb === undefined || !Number.isFinite(gainDb)) return null;
  return Math.max(-24, Math.min(24, gainDb));
}

/** Whether the trim still sits at the auto-gain value (to the knob's 0.1 dB step). */
export const atAutoGain = (trimDb: number, auto: number | null): boolean => auto !== null && Math.abs(trimDb - auto) < 0.05;

export type XfadeSide = "left" | "center" | "right";

export const xfadeSide = (value: ControlValue | undefined): XfadeSide => (value === "left" || value === "right" ? value : "center");

/**
 * The channel fader's dB marks. The fader is a linear gain (engine protocol: 0–1 before the crossfader), so a mark sits at
 * 10^(dB/20) of its travel; "−∞" is the bottom.
 */
export const FADER_SCALE: readonly { readonly text: string; readonly at: number }[] = [
  { text: "0", at: 1 },
  ...[6, 12, 20].map((db) => ({ text: `−${db}`, at: 10 ** (-db / 20) })),
  { text: "−∞", at: 0 },
];

/** A channel fader's level in words, to the tenth of a percent the fine step moves it: "Channel A, 100%", "Channel A, 99.9%". */
export function faderText(letter: string, value: number): string {
  const tenths = Math.round(value * 1000) / 10;
  return `Channel ${letter}, ${Number.isInteger(tenths) ? tenths : tenths.toFixed(1)}%`;
}

/** Where the crossfader is, in words: "centred", "40% toward side B". */
export function crossfaderText(value: number): string {
  if (Math.abs(value) < 0.005) return "Crossfader centred";
  return `Crossfader ${Math.round(Math.abs(value) * 100)}% toward side ${value < 0 ? "A" : "B"}`;
}

/** Recording time from frames, "12:04". */
export function recordTime(frames: number, sampleRate: number): string {
  const seconds = Math.max(0, Math.floor(frames / Math.max(1, sampleRate)));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const rest = String(seconds % 60).padStart(2, "0");
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, "0")}:${rest}` : `${minutes}:${rest}`;
}
