import { camelot, musicalKey, type MusicalKey } from "../../bridge/library";

export type KeyNotation = "camelot" | "musical";

/** A stored key in the chosen notation (docs/library.md, Key notation: display notation is a UI setting). */
export function keyText(key: MusicalKey | null, notation: KeyNotation): string {
  if (!key) return "";
  return notation === "camelot" ? camelot(key) : musicalKey(key);
}

/** The key heard after shifting by `semitones`, as a key (seven steps round the wheel per semitone). */
export function shifted(key: MusicalKey, semitones: number): MusicalKey {
  const steps = Math.round(semitones);
  return { tonic: (((key.tonic + steps) % 12) + 12) % 12, mode: key.mode };
}

const wheel = (key: MusicalKey) => {
  const text = camelot(key);
  return { number: Number.parseInt(text, 10), letter: text.slice(-1) };
};

/** How a key mixes into another (library-rule `compatible_with`): same key, Camelot ±1 in the same letter, or the relative major/minor. */
export type KeyFit = "same" | "adjacent" | "relative";

export function keyFit(candidate: MusicalKey | null, reference: MusicalKey | null): KeyFit | null {
  if (!candidate || !reference) return null;
  const a = wheel(candidate);
  const b = wheel(reference);
  if (a.number === b.number) return a.letter === b.letter ? "same" : "relative";
  const step = Math.min((a.number - b.number + 12) % 12, (b.number - a.number + 12) % 12);
  return a.letter === b.letter && step === 1 ? "adjacent" : null;
}

export const FIT_WORDS: Readonly<Record<KeyFit, string>> = { same: "same key", adjacent: "one step on the wheel", relative: "relative key" };
