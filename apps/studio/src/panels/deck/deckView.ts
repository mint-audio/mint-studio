import { ALL_DECKS, type DeckId } from "../../bridge/engine";
import { useServices, useStore } from "../../services";
import type { Studio } from "../../state/studio";
import { Store } from "../../state/store";
import type { TempoRange } from "./deckModel";

/**
 * Pad modes (DESIGN.md, Deck: Pad modes), plus `key` (shift and key match: the deck's key controls live here, out of the way until
 * wanted) and `fx` (the deck's effect slots held or echoed out). Loop size, halve, double and beat jump are on the loop strip, outside
 * the pads, so a loop never costs the hot cues.
 */
export type PadMode = "hotcue" | "loop" | "jump" | "roll" | "key" | "stems" | "fx";
export const PAD_MODES: readonly PadMode[] = ["hotcue", "loop", "jump", "roll", "key", "stems", "fx"];
export const PAD_MODE_LABEL: Readonly<Record<PadMode, string>> = {
  hotcue: "Hot cue", loop: "Saved loop", jump: "Beat jump", roll: "Loop roll", key: "Key", stems: "Stems", fx: "Pad FX",
};
export const PAD_MODE_SHORT: Readonly<Record<PadMode, string>> = {
  hotcue: "Cue", loop: "Saved", jump: "Jump", roll: "Roll", key: "Key", stems: "Stem", fx: "FX",
};

/** What one deck panel remembers that is not engine state: kept outside the panel so it survives a workspace switch. */
export interface DeckView {
  readonly padMode: PadMode;
  /** Hot cue page: 1 (cues 1–8) or 2 (9–16, Studio only). */
  readonly cuePage: 1 | 2;
  readonly jumpBeats: number;
  readonly loopBeats: number;
  readonly tempoRange: TempoRange;
  /** Studio: the editor that takes the pads' place: cue names and colours, or the beat grid tools; null shows the pads. */
  readonly editor: "cues" | "grid" | null;
}

const INITIAL: DeckView = { padMode: "hotcue", cuePage: 1, jumpBeats: 4, loopBeats: 4, tempoRange: 0.08, editor: null };

type DeckViews = Readonly<Record<DeckId, DeckView>>;

/** One store per running app (per `Studio`), so tests never share it. */
const stores = new WeakMap<Studio, Store<DeckViews>>();

function storeFor(studio: Studio): Store<DeckViews> {
  let store = stores.get(studio);
  if (!store) {
    store = new Store<DeckViews>(Object.fromEntries(ALL_DECKS.map((deck) => [deck, INITIAL])) as Record<DeckId, DeckView>);
    stores.set(studio, store);
  }
  return store;
}

/** A deck panel's view state and its setter. */
export function useDeckView(deck: DeckId): readonly [DeckView, (change: Partial<DeckView>) => void] {
  const { studio } = useServices();
  const store = storeFor(studio);
  const view = useStore(store, (all) => all[deck]);
  const set = (change: Partial<DeckView>) => store.update((all) => ({ ...all, [deck]: { ...all[deck], ...change } }));
  return [view, set];
}
