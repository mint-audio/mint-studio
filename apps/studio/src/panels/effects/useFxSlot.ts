import { useCallback, useEffect, useState } from "react";
import { STEM_NAMES, type DeckId, type FxSlot, type FxUnit, type MasterFxSlot, type StemName } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import { useServices, useStudio } from "../../services";
import { fxPrefix } from "../../state/fx";

/** A deck slot (1–4 on a deck) or a master bus slot (1–2). */
export type SlotTarget =
  | { readonly kind: "deck"; readonly deck: DeckId; readonly slot: FxSlot }
  | { readonly kind: "master"; readonly slot: MasterFxSlot };

export const slotName = (target: SlotTarget): string =>
  target.kind === "deck" ? `Deck ${DECK_LETTER[target.deck]} slot ${target.slot}` : `Master slot ${target.slot}`;

export const slotShort = (target: SlotTarget): string => (target.kind === "deck" ? `${DECK_LETTER[target.deck]}${target.slot}` : `M${target.slot}`);

export const slotKey = (target: SlotTarget): string => (target.kind === "deck" ? `deck-${target.deck}-${target.slot}` : `master-${target.slot}`);

const prefixOf = (target: SlotTarget) => fxPrefix(target.kind === "deck" ? { deck: target.deck, slot: target.slot } : { master: target.slot });

/** The tempo a slot's beat-synced parameters count in, and what it is called. */
export interface SlotTempo {
  readonly bpm: number | null;
  readonly source: string;
}

/** Deck slots count in the deck's beats; master slots, and slots of a gridless deck, in master clock beats (docs/engine-protocol.md, Effects). */
export function useSlotTempo(target: SlotTarget): SlotTempo {
  const deckBpm = useStudio((state) => (target.kind === "deck" ? state.decks[target.deck].transport.bpm : null));
  const clockBpm = useStudio((state) => state.clock?.bpm ?? null);
  if (deckBpm !== null && target.kind === "deck") return { bpm: deckBpm, source: `deck ${DECK_LETTER[target.deck]} tempo` };
  return { bpm: clockBpm, source: "clock tempo" };
}

/** One parameter's wire value (0–1): the engine's control, else the unit's default until the snapshot reports it. */
export function useParamWire(target: SlotTarget, index: number, fallback: number): number {
  return useStudio((state) => {
    const value = state.controls[`${prefixOf(target)}.param.${index}`];
    return value === undefined ? fallback : Number(value);
  });
}

export interface SlotModel {
  readonly target: SlotTarget;
  readonly name: string;
  readonly short: string;
  readonly catalog: readonly FxUnit[];
  /** The unit id in the slot (from the last acknowledged `*.fx.unit`); null when empty. */
  readonly unitId: string | null;
  /** The catalog entry of that unit; undefined when empty or when the catalog does not list it. */
  readonly unit: FxUnit | undefined;
  readonly stems: readonly StemName[];
  readonly on: boolean;
  readonly mix: number;
  /** The deck's song is loaded and ready (always true for master slots). */
  readonly live: boolean;
  /** The deck plays the mix only (no stems), so the slot takes all of it. */
  readonly mixOnly: boolean;
  /** The engine supports echo-out (feature `fx_release`). */
  readonly canRelease: boolean;
  /** The engine's refusal of the last command on this slot, on the slot's reserved line. */
  readonly error: string | null;
  /** Echo-out was pressed and the deck still plays: it pauses at its next beat. */
  readonly releasing: boolean;
  chooseUnit(unit: string | null): Promise<boolean>;
  setOn(on: boolean): Promise<boolean>;
  setMix(mix: number): Promise<boolean>;
  setParam(param: number, value: number): Promise<boolean>;
  setStems(stems: readonly StemName[]): Promise<boolean>;
  release(): Promise<boolean>;
}

const ALL_STEMS: readonly StemName[] = STEM_NAMES;
/**
 * The wet share a slot takes when an effect goes into a dry slot or a dry slot is switched on. The engine starts every slot at mix 0
 * (docs/engine-protocol.md, control catalog), where On would be silent.
 */
export const AUDIBLE_MIX = 0.5;
const NO_UNITS: readonly FxUnit[] = [];

/** What a slot shows and the registry commands it runs (`fx.deck.*`, `fx.master.*`), with the slot's refusal kept for its line. */
export function useFxSlot(target: SlotTarget): SlotModel {
  const { commands } = useServices();
  const prefix = prefixOf(target);
  const catalog = useStudio((state) => state.fx.catalog) ?? NO_UNITS;
  const held = useStudio((state) => (target.kind === "deck" ? state.fx.decks[target.deck][target.slot] : state.fx.master[target.slot]));
  const on = useStudio((state) => state.controls[`${prefix}.on`] === true);
  const mix = useStudio((state) => Number(state.controls[`${prefix}.mix`] ?? 0));
  const live = useStudio((state) => target.kind === "master" || state.decks[target.deck].stage === "ready");
  const mixOnly = useStudio((state) => target.kind === "deck" && state.decks[target.deck].stage === "ready" && state.decks[target.deck].transport.stems === null);
  const canRelease = useStudio((state) => state.features.includes("fx_release"));
  const playing = useStudio((state) => target.kind === "deck" && state.decks[target.deck].transport.playing);
  const [error, setError] = useState<string | null>(null);
  const [released, setReleased] = useState(false);

  useEffect(() => {
    if (!playing || !on) setReleased(false);
  }, [playing, on]);

  const run = useCallback(async (command: string, params: Readonly<Record<string, unknown>>) => {
    const answer = await commands.run(command, params);
    setError(answer.ok ? null : answer.error.message);
    return answer.ok;
  }, [commands]);

  const where = target.kind === "deck" ? { deck: target.deck, slot: target.slot } : { slot: target.slot };
  const group = target.kind === "deck" ? "fx.deck" : "fx.master";
  const stems = held.stems ? (held.stems as readonly StemName[]) : ALL_STEMS;
  const unitParams = (unit: string | null, chosen: readonly StemName[]) =>
    target.kind === "deck" && chosen.length < ALL_STEMS.length ? { ...where, unit, stems: chosen } : { ...where, unit };

  return {
    target,
    name: slotName(target),
    short: slotShort(target),
    catalog,
    unitId: held.unit,
    unit: held.unit === null ? undefined : catalog.find((one) => one.id === held.unit),
    stems,
    on,
    mix,
    live,
    mixOnly,
    canRelease,
    error,
    releasing: released && playing,
    chooseUnit: async (unit) => {
      const ok = await run(`${group}.unit`, unitParams(unit, mixOnly ? ALL_STEMS : stems));
      return ok && unit !== null && mix === 0 ? run(`${group}.mix`, { ...where, mix: AUDIBLE_MIX }) : ok;
    },
    setOn: async (next) => {
      if (next && mix === 0 && !(await run(`${group}.mix`, { ...where, mix: AUDIBLE_MIX }))) return false;
      return run(`${group}.on`, { ...where, on: next });
    },
    setMix: (next) => run(`${group}.mix`, { ...where, mix: next }),
    setParam: (param, value) => run(`${group}.param`, { ...where, param, value }),
    setStems: (next) => run(`${group}.unit`, unitParams(held.unit, next)),
    release: async () => {
      const ok = await run("fx.deck.release", where);
      if (ok) setReleased(true);
      return ok;
    },
  };
}
