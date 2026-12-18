import type { ClipState, ControlValue, EngineEventOf, LaunchMode, PadIndex, Quantize } from "../bridge/engine";
import { PAD_INDICES, QUANTIZE_VALUES } from "../bridge/engine";
import type { Uid } from "../bridge/library";

/** One pad of the 8 × 8 grid (docs/engine-protocol.md, Pad grid): the engine's `clip.state`, plus what this UI is waiting for. */
export interface PadCell {
  readonly state: ClipState;
  readonly mode: LaunchMode | null;
  readonly beats: number | null;
  readonly followTempo: boolean | null;
  /** The clock beat a pending start or stop lands on. */
  readonly atBeat: number | null;
  readonly positionBeats: number | null;
  /** A load, unload or capture this UI sent that the engine has not answered with `clip.state` yet. */
  readonly pending: boolean;
  /** Why the last command for this pad was refused (`pad_empty`, `pad_busy`, `pad_memory` …), until the pad changes. */
  readonly failure: string | null;
  /** The library clip this UI loaded into the pad (the engine knows only the file); kept for saving the grid as a pad preset. */
  readonly clip: Uid | null;
}

export type PadKey = `${PadIndex}.${PadIndex}`;
export const padKey = (row: PadIndex, column: PadIndex): PadKey => `${row}.${column}`;

export const EMPTY_PAD: PadCell = { state: "empty", mode: null, beats: null, followTempo: null, atBeat: null, positionBeats: null, pending: false, failure: null, clip: null };

export type PadCells = Readonly<Record<PadKey, PadCell>>;

export function emptyPads(): PadCells {
  const cells: Record<string, PadCell> = {};
  for (const row of PAD_INDICES) for (const column of PAD_INDICES) cells[padKey(row, column)] = EMPTY_PAD;
  return cells as PadCells;
}

/** A pad after its `clip.state`: the engine's word replaces whatever this UI was waiting for; an emptied pad forgets its clip. */
export function padFrom(event: EngineEventOf<"clip.state">, previous: PadCell): PadCell {
  return {
    state: event.state, mode: event.mode, beats: event.beats, followTempo: event.follow_tempo, atBeat: event.at_beat, positionBeats: event.position_beats,
    pending: false, failure: null, clip: event.state === "empty" ? null : previous.clip,
  };
}

export interface RowMix {
  readonly gain: number;
  readonly mute: boolean;
  readonly filter: number;
  readonly cue: boolean;
}

/** A row's mixer from the subscribed `row.{row}.*` controls, at the contract defaults until the snapshot arrives. */
export function rowMix(controls: Readonly<Record<string, ControlValue>>, row: PadIndex): RowMix {
  return {
    gain: Number(controls[`row.${row}.gain`] ?? 1), mute: controls[`row.${row}.mute`] === true, filter: Number(controls[`row.${row}.filter`] ?? 0),
    cue: controls[`row.${row}.cue`] === true,
  };
}

/** The grid's launch quantize (`grid.quantize`, default `bar`). */
export function gridQuantize(controls: Readonly<Record<string, ControlValue>>): Quantize {
  const value = controls["grid.quantize"];
  return QUANTIZE_VALUES.find((one) => one === value) ?? "bar";
}
