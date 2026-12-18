import type { ControlValue, DeckId, FxSlot, FxUnit, MasterFxSlot } from "../bridge/engine";

export const FX_SLOTS: readonly FxSlot[] = [1, 2, 3, 4];
export const MASTER_FX_SLOTS: readonly MasterFxSlot[] = [1, 2];

/** What sits in an effect slot. The protocol has no control or event for the unit, so it is the unit of the last acknowledged command. */
export interface FxSlotUnit {
  readonly unit: string | null;
  /** The stems the unit is inserted on; absent means the whole deck. */
  readonly stems?: readonly string[];
}

export interface FxState {
  /** `fx.catalog`; null until the engine answers `fx.catalog.query` (or when it has no catalog). */
  readonly catalog: readonly FxUnit[] | null;
  readonly decks: Readonly<Record<DeckId, Readonly<Record<FxSlot, FxSlotUnit>>>>;
  readonly master: Readonly<Record<MasterFxSlot, FxSlotUnit>>;
}

const EMPTY_SLOT: FxSlotUnit = { unit: null };
const emptySlots = () => ({ 1: EMPTY_SLOT, 2: EMPTY_SLOT, 3: EMPTY_SLOT, 4: EMPTY_SLOT });

export const initialFx = (): FxState => ({ catalog: null, decks: { 1: emptySlots(), 2: emptySlots(), 3: emptySlots(), 4: emptySlots() }, master: { 1: EMPTY_SLOT, 2: EMPTY_SLOT } });

/** The control path prefix of a deck slot (`deck.{deck}.fx.{slot}`) or a master slot (`fx.master.{slot}`). */
export const fxPrefix = (target: { readonly deck: DeckId; readonly slot: FxSlot } | { readonly master: MasterFxSlot }) =>
  "deck" in target ? `deck.${target.deck}.fx.${target.slot}` : `fx.master.${target.master}`;

export interface FxSlotValues {
  readonly on: boolean;
  readonly mix: number;
  /** Wire values (0–1) by parameter index; `fallback` (the unit's default, else 0.5) until the snapshot reports them. */
  readonly param: (index: number, fallback?: number) => number;
}

export function fxValues(controls: Readonly<Record<string, ControlValue>>, prefix: string): FxSlotValues {
  return {
    on: controls[`${prefix}.on`] === true,
    mix: Number(controls[`${prefix}.mix`] ?? 0),
    param: (index, fallback = 0.5) => Number(controls[`${prefix}.param.${index}`] ?? fallback),
  };
}
