import type { DeckId, FxSlot, MasterFxSlot } from "../../bridge/engine";
import { Store } from "../../state/store";
import type { ViewState } from "../../state/view";

/** The slot whose parameters the Booth strip shows for a deck: one of the deck's four, or a master slot. */
export type ShownSlot = { readonly kind: "deck"; readonly slot: FxSlot } | { readonly kind: "master"; readonly slot: MasterFxSlot };

export type BoothFocus = Readonly<Record<DeckId, ShownSlot>>;

const FIRST: ShownSlot = { kind: "deck", slot: 1 };
const stores = new WeakMap<Store<ViewState>, Store<BoothFocus>>();

/**
 * The shown slot per deck, kept beside the window's view state so it survives a workspace switch and a deck chip change (DESIGN.md,
 * Switching: local UI state lives in a store, not in panels).
 */
export function boothFocusStore(view: Store<ViewState>): Store<BoothFocus> {
  let store = stores.get(view);
  if (!store) {
    store = new Store<BoothFocus>({ 1: FIRST, 2: FIRST, 3: FIRST, 4: FIRST });
    stores.set(view, store);
  }
  return store;
}
