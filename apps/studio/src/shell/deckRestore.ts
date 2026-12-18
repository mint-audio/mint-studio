import { ALL_DECKS, type DeckId, type EngineCommand } from "../bridge/engine";
import type { Track } from "../bridge/host";
import { Store } from "../state/store";
import type { Studio, StudioState } from "../state/studio";

/** What a deck held when the engine went away: enough to load it again, paused where it was. */
export interface DeckSnapshot {
  readonly deck: DeckId;
  readonly pluginId: string;
  readonly track: Track;
  readonly positionFrame: number;
  readonly tempoRatio: number;
  readonly pitchSemitones: number;
  readonly keylock: boolean;
  readonly sync: "off" | "tempo" | "phase";
  readonly loop: { readonly active: boolean; readonly startBeat: number; readonly endBeat: number } | null;
}

/** How long a restore waits for one deck to finish loading before it reports the deck as not restored. */
export const RESTORE_WAIT_MS = 60_000;

const snapshotOf = (state: StudioState): readonly DeckSnapshot[] =>
  ALL_DECKS.flatMap((deck): DeckSnapshot[] => {
    const slot = state.decks[deck];
    if (slot.stage === "empty" || slot.stage === "failed" || !slot.track || !slot.pluginId) return [];
    const { transport } = slot;
    return [{
      deck, pluginId: slot.pluginId, track: slot.track, positionFrame: transport.positionFrame, tempoRatio: transport.tempoRatio,
      pitchSemitones: transport.pitchSemitones, keylock: transport.keylock, sync: transport.sync, loop: transport.loop,
    }];
  });

/**
 * Keeps what the decks held while the engine was connected, so that after a dropped connection the DJ can load them again in one action
 * (paused at their positions, with tempo, key, sync and loop), instead of finding every track by hand. Nothing restores by itself: the
 * engine may come back mid-set with other plans, so the hint bar offers it.
 */
export class DeckRestore {
  /** Decks to offer back; empty when there is nothing to restore. */
  readonly pending = new Store<readonly DeckSnapshot[]>([]);
  private last: readonly DeckSnapshot[] = [];

  constructor(private readonly studio: Studio) {}

  /** Follows the studio state; returns the cleanup. */
  watch(): () => void {
    let connection = this.studio.state.get().connection;
    const onChange = () => {
      const state = this.studio.state.get();
      if (state.connection === "connected") {
        this.last = snapshotOf(state);
        // A deck the DJ loads again by hand is no longer offered.
        const pending = this.pending.get();
        if (pending.length > 0) {
          const kept = pending.filter((one) => state.decks[one.deck].stage === "empty");
          if (kept.length !== pending.length) this.pending.set(kept);
        }
      } else if (state.connection === "disconnected" && connection === "connected" && this.last.length > 0) {
        this.pending.set(this.last);
      }
      connection = state.connection;
    };
    onChange();
    return this.studio.state.subscribe(onChange);
  }

  dismiss(): void {
    this.pending.set([]);
  }

  /** Loads every pending deck again and puts it back where it was, paused. Answers the decks that could not be restored. */
  async restore(): Promise<readonly DeckId[]> {
    const decks = this.pending.get();
    this.pending.set([]);
    const failed: DeckId[] = [];
    await Promise.all(decks.map(async (one) => {
      if (!(await this.restoreDeck(one))) failed.push(one.deck);
    }));
    return failed.sort((a, b) => a - b);
  }

  private async restoreDeck(one: DeckSnapshot): Promise<boolean> {
    await this.studio.loadTrack(one.deck, one.pluginId, one.track);
    if (!(await this.ready(one.deck))) return false;
    const { deck } = one;
    const commands: EngineCommand[] = [
      { cmd: "deck.seek", deck, to: { frame: one.positionFrame } },
      ...(one.tempoRatio !== 1 ? [{ cmd: "deck.tempo", deck, ratio: one.tempoRatio } as const] : []),
      ...(one.keylock ? [{ cmd: "deck.keylock", deck, on: true } as const] : []),
      ...(one.pitchSemitones !== 0 ? [{ cmd: "deck.pitch", deck, semitones: one.pitchSemitones } as const] : []),
      ...(one.loop ? [{ cmd: "deck.loop.set", deck, beats: one.loop.endBeat - one.loop.startBeat, start: { beat: one.loop.startBeat }, enable: one.loop.active } as const] : []),
      ...(one.sync !== "off" ? [{ cmd: "deck.sync", deck, mode: one.sync } as const] : []),
    ];
    let ok = true;
    for (const command of commands) ok = (await this.studio.command(command)) && ok;
    return ok;
  }

  /** Resolves true once the deck is loaded, false when its load fails or takes too long. */
  private ready(deck: DeckId): Promise<boolean> {
    return new Promise((resolve) => {
      const check = () => {
        const stage = this.studio.state.get().decks[deck].stage;
        if (stage === "ready" || stage === "failed" || stage === "empty") finish(stage === "ready");
      };
      const timer = setTimeout(() => finish(false), RESTORE_WAIT_MS);
      const stop = this.studio.state.subscribe(check);
      function finish(ok: boolean) {
        clearTimeout(timer);
        stop();
        resolve(ok);
      }
      check();
    });
  }
}
