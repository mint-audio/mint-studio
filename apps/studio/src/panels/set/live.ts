import type { DeckId } from "../../bridge/engine";
import type { Studio } from "../../state/studio";
import type { DeckNow } from "./model";

const DECKS: readonly DeckId[] = [1, 2, 3, 4];

/**
 * Every loaded deck's track and its beat now, extrapolated from the latest `deck.state` like `Studio.livePosition` (the UI never owns
 * time): the beat the engine reported plus the track seconds since, at the track's own tempo.
 */
export function decksNow(studio: Studio): DeckNow[] {
  const { decks } = studio.state.get();
  return DECKS.flatMap((deck) => {
    const { transport } = decks[deck];
    if (!transport.stems || transport.beat === null || transport.bpm === null || transport.tempoRatio <= 0) return [];
    const reported = transport.positionFrame / transport.sampleRate;
    const beat = transport.beat + (studio.livePosition(deck) - reported) * (transport.bpm / transport.tempoRatio / 60);
    return [{ trackHash: transport.stems.track_hash, playing: transport.playing, beat }];
  });
}
