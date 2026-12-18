import { ALL_DECKS, type DeckId } from "../../bridge/engine";
import { useServices, useStore } from "../../services";
import type { Studio } from "../../state/studio";
import { Store } from "../../state/store";
import type { TempoRange } from "./deckModel";

export type PadMode = "hotcue" | "loop" | "jump" | "roll" | "stems" | "fx";
export const PAD_MODES: readonly PadMode[] = ["hotcue", "loop", "jump", "roll", "stems", "fx"];
export const PAD_MODE_LABEL: Readonly<Record<PadMode, string>> = {
  hotcue: "Hot cue", loop: "Saved loop", jump: "Beat jump", roll: "Loop roll", stems: "Stems", fx: "Pad FX",
};
export const PAD_MODE_SHORT: Readonly<Record<PadMode, string>> = { hotcue: "Cue", loop: "Loop", jump: "Jump", roll: "Roll", stems: "Stem", fx: "FX" };

/** What one deck panel remembers that is not engine state: kept outside the panel so it survives a workspace switch. */
export interface DeckView {
  readonly padMode: PadMode;
  /** Hot cue page: 1 (cues 1–8) or 2 (9–16, Studio only). */
  readonly cuePage: 1 | 2;
  readonly jumpBeats: number;
  readonly loopBeats: number;
  readonly tempoRange: TempoRange;
  /** Studio: the cue naming and colouring strip is open. */
  readonly cueEditor: boolean;
}

const INITIAL: DeckView = { padMode: "hotcue", cuePage: 1, jumpBeats: 4, loopBeats: 4, tempoRange: 0.08, cueEditor: false };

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
