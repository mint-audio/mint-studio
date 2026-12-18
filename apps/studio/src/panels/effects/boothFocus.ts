import type { DeckId, FxSlot, MasterFxSlot } from "../../bridge/engine";
import { Store } from "../../state/store";
import type { ViewState } from "../../state/view";

/** The slot whose parameters the Booth strip shows for a deck: one of the deck's four, or a master slot. */
export type ShownSlot = { readonly kind: "deck"; readonly slot: FxSlot } | { readonly kind: "master"; readonly slot: MasterFxSlot };

export interface BoothFocus {
  /** The deck the DJ chose with a deck chip; null follows the master deck. Loading, playing or focusing a deck never changes it. */
  readonly deck: DeckId | null;
  readonly shown: Readonly<Record<DeckId, ShownSlot>>;
}

const FIRST: ShownSlot = { kind: "deck", slot: 1 };
const stores = new WeakMap<Store<ViewState>, Store<BoothFocus>>();

/**
 * The Booth strip's deck choice and shown slot per deck, kept beside the window's view state so they survive a workspace switch (DESIGN.md,
 * Switching: local UI state lives in a store, not in panels).
 */
export function boothFocusStore(view: Store<ViewState>): Store<BoothFocus> {
  let store = stores.get(view);
  if (!store) {
    store = new Store<BoothFocus>({ deck: null, shown: { 1: FIRST, 2: FIRST, 3: FIRST, 4: FIRST } });
    stores.set(view, store);
  }
  return store;
}

/**
 * Whose slots the Booth strip shows: the chosen deck while it is visible, else the master clock's master deck, else the first visible deck
 * that plays, else deck A (or the first visible deck).
 */
export function boothDeck(chosen: DeckId | null, master: DeckId | null, playing: readonly DeckId[], visible: readonly DeckId[]): DeckId {
  if (chosen !== null && visible.includes(chosen)) return chosen;
  if (master !== null && visible.includes(master)) return master;
  return visible.find((deck) => playing.includes(deck)) ?? (visible.includes(1) ? 1 : visible[0]!);
}
