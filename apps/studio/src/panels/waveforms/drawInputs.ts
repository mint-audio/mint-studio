import type { DeckSlot } from "../../state/decks";

/**
 * What of a deck's state a waveform canvas draws, as values that stay equal while the deck is idle. The engine sends `deck.state` at
 * 10 Hz on an idle loaded deck (docs/engine-protocol.md, Rates), and each one is a new slot and transport object, so comparing the slot
 * itself redrew every canvas ten times a second with nothing moving. These fields are the ones the lane, overview and deck overview read;
 * the position is compared separately, at the precision each canvas draws it.
 */
export function slotDrawInputs(slot: DeckSlot): readonly unknown[] {
  const transport = slot.transport;
  return [
    slot.stage, slot.grid, slot.edit, slot.cues, slot.cuePoint, slot.savedLoops,
    transport.trackHash, transport.playing, transport.durationFrames, transport.sampleRate, transport.tempoRatio,
    transport.loop?.active, transport.loop?.startBeat, transport.loop?.endBeat,
    transport.slip.on, transport.slip.shadowBeat, transport.edit?.region, transport.edit?.timelineBeats,
  ];
}

/** Whether two input lists are the same value by value (`Object.is`), so a canvas can skip a frame that would draw the same picture. */
export function sameInputs(next: readonly unknown[], last: readonly unknown[]): boolean {
  return next.length === last.length && next.every((value, at) => Object.is(value, last[at]));
}
