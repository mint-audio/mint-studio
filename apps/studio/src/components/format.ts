export function formatTime(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds));
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, "0")}`;
}

export function formatClock(seconds: number): string {
  const tenths = Math.max(0, Math.floor(seconds * 10));
  return `${formatTime(tenths / 10)}.${tenths % 10}`;
}

export function gainDb(gain: number): string {
  if (gain <= 0) return "−∞ dB";
  const db = 20 * Math.log10(gain);
  return `${db < -0.05 ? "−" : db > 0.05 ? "+" : ""}${Math.abs(db).toFixed(1)} dB`;
}

export const DECK_LETTER: Record<number, string> = { 1: "A", 2: "B", 3: "C", 4: "D" };

/**
 * What an artist reads as when the source has none: sources send "" and never a placeholder of their own (docs/plugin-api.md, Track
 * metadata). Every place that shows an artist line uses this, set in italics (`data-unknown`) so it does not read as a real artist.
 */
export const UNKNOWN_ARTIST = "Unknown artist";

/** The artist to show: the source's, or the placeholder when it is empty. */
export const artistOrPlaceholder = (artist: string | undefined): string => artist?.trim() || UNKNOWN_ARTIST;

export const STEM_LABEL = { voice: "Vocals", drums: "Drums", bass: "Bass", rest: "Music" } as const;

export function formatSigned(value: number, digits = 1): string {
  return `${value > 0 ? "+" : value < 0 ? "−" : "±"}${Math.abs(value).toFixed(digits)}`;
}

/** Tempo as a percentage change, e.g. "+2.40%". */
export function formatTempo(ratio: number): string {
  return `${formatSigned((ratio - 1) * 100, 2)}%`;
}

const NOTES: Readonly<Record<string, number>> = { C: 0, "C#": 1, DB: 1, D: 2, "D#": 3, EB: 3, E: 4, F: 5, "F#": 6, GB: 6, G: 7, "G#": 8, AB: 8, A: 9, "A#": 10, BB: 10, B: 11 };
/** Camelot number of each major key by pitch class; a minor key is the major a minor third above it. */
const MAJOR_CAMELOT = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1] as const;

export interface Camelot {
  readonly number: number;
  readonly letter: "A" | "B";
}

/** Reads "8A", "08B", "Am", "F#m", "Bb", "C major" or "A minor" into its Camelot position; null when it is not a key. */
export function camelot(key: string | undefined): Camelot | null {
  if (!key) return null;
  const text = key.trim();
  const wheel = /^0?(1[0-2]|[1-9])\s*([ABab])$/.exec(text);
  if (wheel) return { number: Number(wheel[1]), letter: wheel[2]!.toUpperCase() as "A" | "B" };
  const named = /^([A-Ga-g])\s*([#♯b♭]?)\s*(m|min|minor|maj|major)?$/i.exec(text);
  if (!named) return null;
  const accidental = named[2] === "♯" ? "#" : named[2] === "♭" ? "b" : named[2] ?? "";
  const pitch = NOTES[(named[1]! + accidental).toUpperCase()];
  if (pitch === undefined) return null;
  const minor = /^m(in(or)?)?$/i.test(named[3] ?? "") && named[3] !== "M";
  return minor ? { number: MAJOR_CAMELOT[(pitch + 3) % 12]!, letter: "A" } : { number: MAJOR_CAMELOT[pitch]!, letter: "B" };
}

/** Harmonic mixing: the same key, one step around the wheel, or the relative major/minor. */
export function keysCompatible(a: string | undefined, b: string | undefined): boolean {
  const x = camelot(a);
  const y = camelot(b);
  if (!x || !y) return false;
  if (x.number === y.number) return true;
  const step = Math.abs(x.number - y.number);
  return x.letter === y.letter && (step === 1 || step === 11);
}

/** The key heard after shifting by `semitones` (pitch, or tempo without key lock), in Camelot; each semitone is 7 steps round the wheel. */
export function shiftKey(key: string | undefined, semitones: number): string | null {
  const found = camelot(key);
  if (!found) return null;
  const steps = Math.round(semitones);
  const number = ((((found.number - 1 + steps * 7) % 12) + 12) % 12) + 1;
  return `${number}${found.letter}`;
}

/** Semitones a tempo ratio moves the pitch when key lock is off. */
export const ratioSemitones = (ratio: number): number => 12 * Math.log2(ratio);
