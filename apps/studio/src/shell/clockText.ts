import { beatAt } from "../components/waveDraw";
import { masterDeck, type Studio } from "../state/studio";

export interface BarBeat {
  readonly bar: number;
  readonly beat: number;
}

/**
 * Where the music is now (bar and beat, 1-based). With the master clock (engine 1.2): the latest `clock.state` extrapolated by
 * `Studio.liveClockBeat`, counting on from the engine's own bar. Without it: the master deck's grid at its live position while it plays.
 * Null when neither has a beat to count.
 */
export function liveBarBeat(studio: Studio): BarBeat | null {
  const state = studio.state.get();
  const clock = state.clock;
  const now = studio.liveClockBeat();
  if (clock && now !== null) {
    const perBar = Math.max(1, clock.beatsPerBar);
    // `bar` counts from 0 and `bar_beat` is the (fractional) beat into the bar, below `beats_per_bar` (docs/engine-protocol.md, Master clock).
    const into = clock.barBeat + Math.max(0, now - clock.beat);
    return { bar: clock.bar + 1 + Math.floor(into / perBar), beat: (Math.floor(into) % perBar) + 1 };
  }
  const deck = masterDeck(state);
  const slot = deck ? state.decks[deck] : null;
  if (!deck || !slot?.grid || !slot.transport.playing) return null;
  const perBar = Math.max(1, slot.grid.beats_per_bar ?? 4);
  const beat = Math.floor(beatAt(slot.grid, studio.livePosition(deck)) - slot.grid.downbeat_index);
  return { bar: Math.floor(beat / perBar) + 1, beat: (((beat % perBar) + perBar) % perBar) + 1 };
}

/** "17.3": bar and beat as a DJ reads them. */
export const barBeatText = (position: BarBeat | null): string => (position ? `${position.bar}.${position.beat}` : "–.–");
