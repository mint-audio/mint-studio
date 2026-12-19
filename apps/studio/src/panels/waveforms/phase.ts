import type { DeckId } from "../../bridge/engine";
import { beatOf } from "../../components/laneModel";
import { masterDeck, type StudioState } from "../../state/studio";

/**
 * How far a deck's beat sits from the master deck's, in beats from −0.5 (behind) to 0.5 (ahead), so a DJ matching by ear sees drift
 * before the lanes show it. Null when there is nothing to compare: the deck is the master or not ready, either deck has no grid, or
 * neither plays (a paused pair has no phase).
 */
export function phaseOffset(state: StudioState, deck: DeckId, position: (deck: DeckId) => number): number | null {
  const master = masterDeck(state);
  if (master === null || master === deck) return null;
  const own = state.decks[deck];
  const lead = state.decks[master];
  if (own.stage !== "ready" || lead.stage !== "ready" || !own.grid || !lead.grid) return null;
  if (!own.transport.playing && !lead.transport.playing) return null;
  return wrapPhase(beatOf(own.grid, position(deck)) - beatOf(lead.grid, position(master)));
}

/** A beat difference folded into −0.5 … 0.5. */
export function wrapPhase(beats: number): number {
  const fraction = beats - Math.round(beats);
  return fraction === 0.5 ? -0.5 : fraction;
}

/** "In phase", "12 % of a beat ahead", for the meter's tooltip and screen readers. */
export function phaseText(offset: number): string {
  const percent = Math.round(Math.abs(offset) * 100);
  return percent < 2 ? "In phase with the master" : `${percent} % of a beat ${offset > 0 ? "ahead of" : "behind"} the master`;
}

/** The meter's figure in the lane: "+12 %" ahead, "−8 %" behind, "0 %" in phase (under 2 % of a beat, as `phaseText`). */
export function phaseFigure(offset: number): string {
  const percent = Math.round(Math.abs(offset) * 100);
  return percent < 2 ? "0 %" : `${offset > 0 ? "+" : "−"}${percent} %`;
}
