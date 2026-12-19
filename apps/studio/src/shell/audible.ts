import { ALL_DECKS, type DeckId } from "../bridge/engine";
import { audible } from "../state/history";
import type { StudioState } from "../state/studio";

/**
 * A deck is audible when it plays, its channel fader is above 0 and the crossfader does not cut its side (DESIGN.md, Hold to confirm).
 * Only then does an action that would silence it ask for a hold.
 */
export function deckAudible(state: StudioState, deck: DeckId): boolean {
  return state.decks[deck].transport.playing && audible(state.controls, deck);
}

/** The audible decks, by letter order. */
export function audibleDecks(state: StudioState): readonly DeckId[] {
  return ALL_DECKS.filter((deck) => deckAudible(state, deck));
}

export const anyAudible = (state: StudioState): boolean => ALL_DECKS.some((deck) => deckAudible(state, deck));

/** Whether anything moves to the clock: a deck playing, or a pad playing or waiting to start or stop. */
export const anythingPlaying = (state: StudioState): boolean =>
  ALL_DECKS.some((deck) => state.decks[deck].transport.playing) || Object.values(state.pads).some((pad) => pad.state === "playing" || pad.state === "queued" || pad.state === "stopping");
