import type { DeckId, FxSlot } from "../../bridge/engine";
import type { Studio, StudioState } from "../../state/studio";
import { fxPrefix } from "../../state/fx";

/** What a deck slot holds: its unit (null when empty), whether it is on, and its wet share. */
export interface SlotSetting {
  readonly unit: string | null;
  readonly on: boolean;
  readonly mix: number;
}

type Run = (command: string, params: Readonly<Record<string, unknown>>) => Promise<unknown>;

/** The watch per slot and per running app, so a second echo-out on a slot replaces the first and tests never share one. */
const watches = new WeakMap<Studio, Map<string, () => void>>();

function slotSetting(state: StudioState, deck: DeckId, slot: FxSlot): SlotSetting {
  const prefix = fxPrefix({ deck, slot });
  return { unit: state.fx.decks[deck][slot].unit, on: state.controls[`${prefix}.on`] === true, mix: Number(state.controls[`${prefix}.mix`] ?? 0) };
}

const same = (a: SlotSetting, b: SlotSetting) => a.unit === b.unit && a.on === b.on && Math.abs(a.mix - b.mix) < 1e-6;

/**
 * After an echo-out that changed the slot to make it ring (filled an empty slot, raised a dry mix, switched it on), puts the slot back as
 * it was once the echo is over: when the deck plays again (the engine ends the tail then, docs/engine-protocol.md, Effects) or another
 * song loads, so the next track never plays through a leftover echo. A slot the DJ changes in between is theirs: nothing is restored.
 * Runs from the app's state, so it works with the Effects panel closed.
 */
export function restoreAfterRelease(studio: Studio, run: Run, deck: DeckId, slot: FxSlot, before: SlotSetting, after: SlotSetting): void {
  const key = `${deck}-${slot}`;
  const mine = watches.get(studio) ?? new Map<string, () => void>();
  watches.set(studio, mine);
  mine.get(key)?.();
  mine.delete(key);
  if (same(before, after)) return;
  const start = studio.state.get().decks[deck];
  const track = start.transport.trackHash;
  let paused = !start.transport.playing;
  // The engine reports the slot's controls after it acks them: the slot counts as changed by the DJ only once it has been seen as set.
  let settled = same(slotSetting(studio.state.get(), deck, slot), after);
  const stop = studio.state.subscribe(() => {
    const state = studio.state.get();
    const current = state.decks[deck];
    const now = same(slotSetting(state, deck, slot), after);
    if (settled && !now) return done();
    settled ||= now;
    if (!current.transport.playing) paused = true;
    const reloaded = current.stage === "empty" || current.transport.trackHash !== track;
    if (!reloaded && !(paused && current.transport.playing)) return undefined;
    done();
    const where = { deck, slot };
    void (async () => {
      if (!before.on) await run("fx.deck.on", { ...where, on: false });
      if (Math.abs(before.mix - after.mix) >= 1e-6) await run("fx.deck.mix", { ...where, mix: before.mix });
      if (before.unit !== after.unit) await run("fx.deck.unit", { ...where, unit: before.unit });
    })();
    return undefined;
  });
  function done(): void {
    stop();
    if (mine.get(key) === done) mine.delete(key);
  }
  mine.set(key, done);
}
