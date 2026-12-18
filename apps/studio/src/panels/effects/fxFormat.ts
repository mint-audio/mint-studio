import { fxParamValue, type FxParam } from "../../bridge/engine";

/** Denominators a musical fraction may use, smallest first, so 0.5 reads "1/2" and never "2/4". */
const DENOMINATORS = [2, 3, 4, 6, 8, 12, 16, 32, 64] as const;

/** Beats as a musical fraction: 0.0625 → "1/16", 0.75 → "3/4", 1 → "1", 1.5 → "3/2". */
export function beatFraction(beats: number): string {
  if (Math.abs(beats - Math.round(beats)) < 1e-6) return String(Math.round(beats));
  for (const denominator of DENOMINATORS) {
    const numerator = beats * denominator;
    if (Math.abs(numerator - Math.round(numerator)) < 1e-6) return `${Math.round(numerator)}/${denominator}`;
  }
  return beats.toFixed(3);
}

/** The index of the step a 0–1 wire value selects (`steps[min(n − 1, floor(v × n))]`, docs/engine-protocol.md, Effects). */
export const stepIndex = (count: number, wire: number): number => Math.min(count - 1, Math.max(0, Math.floor(Math.min(1, Math.max(0, wire)) * count)));

/** The wire value in the middle of step `index` of `count`, so rounding on either side never selects a neighbour. */
export const stepWire = (index: number, count: number): number => (index + 0.5) / count;

/** A parameter value as shown: the number and its unit, both short ("46%", "0.50 Hz", "8 bits", "4×", "1/4 beat"). */
export interface ParamReading {
  /** The value with its unit, as written on screen. */
  readonly text: string;
  /** The same in words for screen readers ("1/4 beat, 125 milliseconds"). */
  readonly spoken: string;
  /** For beat-synced values: the length at the tempo, e.g. "125 ms"; null without a tempo. */
  readonly ms: string | null;
}

const beatsWord = (beats: number) => (beats > 1 ? "beats" : "beat");

function plain(param: FxParam, value: number): { text: string; spoken: string } {
  switch (param.unit) {
    case "hz": {
      const text = value < 1 ? value.toFixed(2) : value.toFixed(1);
      return { text: `${text} Hz`, spoken: `${text} hertz` };
    }
    case "db": {
      const sign = value > 0.05 ? "+" : value < -0.05 ? "−" : "";
      const text = `${sign}${Math.abs(value).toFixed(1)}`;
      return { text: `${text} dB`, spoken: `${value < -0.05 ? "minus " : ""}${Math.abs(value).toFixed(1)} decibels` };
    }
    case "bits":
      return { text: `${Math.round(value)} bits`, spoken: `${Math.round(value)} bits` };
    case "x":
      return { text: `${Math.round(value)}×`, spoken: `${Math.round(value)} times` };
    case "ms":
      return { text: `${Math.round(value)} ms`, spoken: `${Math.round(value)} milliseconds` };
    case "beats": {
      const fraction = beatFraction(value);
      return { text: `${fraction} ${beatsWord(value)}`, spoken: `${fraction} ${beatsWord(value)}` };
    }
    case "":
      return { text: `${Math.round((value / (param.max || 1)) * 100)}%`, spoken: `${Math.round((value / (param.max || 1)) * 100)} percent` };
  }
}

/**
 * What a wire value of a catalog parameter reads as. `bpm` is the tempo its beats are counted in (the deck's for deck slots, the clock's for
 * master slots); a beat-synced value adds its length in milliseconds at that tempo.
 */
export function readParam(param: FxParam, wire: number, bpm: number | null): ParamReading {
  const value = fxParamValue(param, wire);
  const { text, spoken } = plain(param, value);
  if (!param.beat_synced || param.unit !== "beats" || bpm === null || bpm <= 0) return { text, spoken, ms: null };
  const ms = Math.round((value * 60000) / bpm);
  return { text, spoken: `${spoken}, ${ms} milliseconds`, ms: `${ms} ms` };
}

/** The label of one step of a `steps` parameter: a musical fraction for beats, else the value with its unit. */
export function stepLabel(param: FxParam, value: number): string {
  return param.unit === "beats" ? beatFraction(value) : plain(param, value).text;
}

export const percent = (wire: number): string => `${Math.round(Math.min(1, Math.max(0, wire)) * 100)}%`;
