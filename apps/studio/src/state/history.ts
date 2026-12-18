import type { ControlValue, DeckId } from "../bridge/engine";
import type { Uid } from "../bridge/library";

/** A play in progress on one deck: what the history records when the deck ejects, loads another track or reaches the end. */
export interface PlayInProgress {
  readonly track: Uid;
  readonly editList: Uid | null;
  /** ISO time the deck first played the track. */
  readonly startedAt: string;
  /** Milliseconds the deck was heard: playing, its fader up and the crossfader not cutting it. */
  readonly playedMs: number;
}

/** Longest gap between two `deck.state` events counted as listening; a longer one (a stall, a sleeping laptop) counts this much. */
const MAX_STEP_MS = 1000;

/** Whether a deck reaches the master: fader open and the crossfader not fully on the other side of its assignment. */
export function audible(controls: Readonly<Record<string, ControlValue>>, deck: DeckId): boolean {
  if (Number(controls[`deck.${deck}.fader`] ?? 1) <= 0) return false;
  const side = controls[`deck.${deck}.xfade`];
  const crossfader = Number(controls["mixer.crossfader"] ?? 0);
  if (side === "left") return crossfader < 1;
  if (side === "right") return crossfader > -1;
  return true;
}

/** The play after `elapsedMs` more of a playing deck (counted only while audible). */
export function advance(play: PlayInProgress, elapsedMs: number, heard: boolean): PlayInProgress {
  if (!heard || elapsedMs <= 0) return play;
  return { ...play, playedMs: play.playedMs + Math.min(MAX_STEP_MS, elapsedMs) };
}
