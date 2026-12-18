import { ALL_DECKS, type DeckId } from "../bridge/engine";
import { DECK_LETTER } from "../components/format";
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

/** "Deck A" / "Decks A and C", for hints. */
export function deckNames(decks: readonly DeckId[]): string {
  const letters = decks.map((deck) => DECK_LETTER[deck]);
  if (letters.length <= 1) return `Deck ${letters[0] ?? ""}`.trim();
  return `Decks ${letters.slice(0, -1).join(", ")} and ${letters[letters.length - 1]}`;
}

export const anyAudible = (state: StudioState): boolean => ALL_DECKS.some((deck) => deckAudible(state, deck));
