import { createContext, useContext } from "react";
import { Store } from "../state/store";

/** A short line the shell says in the hint bar's left slot for a few seconds ("Hold to eject deck A"). */
export interface SpokenHint {
  readonly text: string;
  /** Distinguishes two equal texts said one after the other, so the second restarts the timer. */
  readonly id: number;
}

export const SPOKEN_HINT_MS = 4000;

/**
 * What controls tell the hint bar outside hover and focus: a cancelled hold, a refused gesture, a workspace rule. It never blocks and
 * never moves anything (DESIGN.md, Booth rules: questions become hold-to-confirm or a hint).
 */
export class ShellHints {
  readonly spoken = new Store<SpokenHint | null>(null);
  private next = 1;

  say = (text: string): void => {
    this.spoken.set({ text, id: this.next++ });
  };

  clear(id: number): void {
    if (this.spoken.get()?.id === id) this.spoken.set(null);
  }
}

const HintContext = createContext<ShellHints>(new ShellHints());

export const HintProvider = HintContext.Provider;

/** The hint bar's voice: `say("Hold to eject deck A")`. */
export function useHint(): (text: string) => void {
  return useContext(HintContext).say;
}

export function useShellHints(): ShellHints {
  return useContext(HintContext);
}
