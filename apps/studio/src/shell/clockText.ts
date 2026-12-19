import type { DeckId } from "../bridge/engine";
import { barOf, beatOf } from "../components/laneModel";
import { masterDeck, type Studio } from "../state/studio";

export interface BarBeat {
  /** The master deck's bar (1-based), as its own readouts count it; null while no deck leads, when only the beat in the bar means anything. */
  readonly bar: number | null;
  readonly beat: number;
}

/** Deck `deck`'s bar and beat at its live position, counted from its grid's downbeat as the deck's readouts do; null with no grid. */
function deckBarBeat(studio: Studio, deck: DeckId): BarBeat | null {
  const grid = studio.state.get().decks[deck].grid;
  return grid ? barOf(grid, beatOf(grid, studio.livePosition(deck))) : null;
}

/**
 * Where the music is now (bar and beat, 1-based). While the master clock (engine 1.2) follows a master deck: that deck's bar and beat,
 * the same numbers its own readouts show (the clock's `bar` counts from engine start, which no DJ can use). While it runs free or on its
 * own tempo: the beat in the bar only, which pads launch on. Without the clock: the master deck's grid while it plays. Null when nothing
 * has a beat to count.
 */
export function liveBarBeat(studio: Studio): BarBeat | null {
  const state = studio.state.get();
  const clock = state.clock;
  if (clock) {
    const leading = clock.masterDeck === null ? null : deckBarBeat(studio, clock.masterDeck);
    if (leading) return leading;
    const now = studio.liveClockBeat();
    if (now === null) return null;
    const perBar = Math.max(1, clock.beatsPerBar);
    // `bar_beat` is the (fractional) beat into the bar, below `beats_per_bar` (docs/engine-protocol.md, Master clock).
    const into = clock.barBeat + Math.max(0, now - clock.beat);
    return { bar: null, beat: (Math.floor(into) % perBar) + 1 };
  }
  const deck = masterDeck(state);
  if (!deck || !state.decks[deck].transport.playing) return null;
  return deckBarBeat(studio, deck);
}

/** "17.3": bar and beat as a DJ reads them; "–.–" with no bar to count (the beat lights still show a free clock's beat). */
export const barBeatText = (position: BarBeat | null): string => (position && position.bar !== null ? `${position.bar}.${position.beat}` : "–.–");
