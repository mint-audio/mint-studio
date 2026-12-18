import type { DeckId, EngineEventOf } from "../bridge/engine";

/** The master clock (docs/engine-protocol.md, Master clock), as of the latest `clock.state`. */
export interface ClockInfo {
  readonly bpm: number;
  /** Beats since the clock started, fractional. */
  readonly beat: number;
  readonly bar: number;
  /** Beats into the bar, from 0 and below `beatsPerBar` (`bar_beat`). */
  readonly barBeat: number;
  readonly beatsPerBar: number;
  readonly source: "deck" | "internal";
  readonly masterDeck: DeckId | null;
  readonly pinned: boolean;
  readonly epoch: number;
}

export function clockFrom(event: EngineEventOf<"clock.state">): ClockInfo {
  return {
    bpm: event.bpm, beat: event.beat, bar: event.bar, barBeat: event.bar_beat, beatsPerBar: event.beats_per_bar, source: event.source,
    masterDeck: event.master_deck, pinned: event.pinned, epoch: event.epoch,
  };
}

/**
 * The clock's beat `elapsedMs` after the state arrived, at its tempo; capped at 250 ms past the last event so a stalled engine never
 * runs the display ahead (the UI renders the latest state and extrapolates between events).
 */
export function clockBeatAt(clock: ClockInfo, elapsedMs: number): number {
  return clock.beat + (Math.min(250, Math.max(0, elapsedMs)) / 1000) * (clock.bpm / 60);
}
