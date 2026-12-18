import { PAD_INDICES, STEM_NAMES, type LaunchMode, type PadIndex, type Quantize, type StemName } from "../../bridge/engine";
import type { LibraryClip } from "../../bridge/library";
import type { PadCell } from "../../state/pads";

/** What a pad shows (DESIGN.md, Pad grid: pad states), the engine's `clip.state` plus what this UI waits for or was refused. */
export type PadLook = "empty" | "loaded" | "queued" | "playing" | "stopping" | "pending" | "failed";

export function padLook(cell: PadCell): PadLook {
  if (cell.pending) return "pending";
  if (cell.failure) return "failed";
  return cell.state;
}

/** A pad that holds a clip the engine is using or about to: it cannot be loaded over, unloaded or captured into (`pad_busy`). */
export const isBusy = (cell: PadCell): boolean => cell.state === "queued" || cell.state === "playing" || cell.state === "stopping";

export const MODE_LABEL: Readonly<Record<LaunchMode, string>> = { loop: "Loop", retrigger: "Retrigger", oneshot: "One-shot", gate: "Gate" };
export const LAUNCH_MODES: readonly LaunchMode[] = ["loop", "retrigger", "oneshot", "gate"];

export const QUANTIZE_LABEL: Readonly<Record<Quantize, string>> = { off: "Off", beat: "Beat", bar: "Bar", "2bars": "2 bars", "4bars": "4 bars" };

export const CAPTURE_BARS = [1, 2, 4, 8, 16] as const;
export type CaptureBars = (typeof CAPTURE_BARS)[number];

/**
 * Whole bars a capture can take before the playhead (docs/engine-protocol.md, Clip capture: the span ends at the last bar start at or
 * before the playhead, and fewer bars than asked is refused). From the latest `deck.state`: on an edit list its timeline beat, else the
 * source beat counted from the grid's downbeat. Null on a gridless deck.
 */
export function barsPlayed(input: { readonly beat: number | null; readonly timelineBeat: number | null; readonly downbeat: number; readonly beatsPerBar: number }): number | null {
  const { beat, timelineBeat, downbeat, beatsPerBar } = input;
  if (beatsPerBar <= 0) return null;
  if (timelineBeat !== null) return Math.max(0, Math.floor(timelineBeat / beatsPerBar + 1e-9));
  if (beat === null) return null;
  const end = Math.floor((beat - downbeat) / beatsPerBar + 1e-9) * beatsPerBar + downbeat;
  return Math.max(0, Math.floor(end / beatsPerBar + 1e-9));
}

/** The longest capture choice that fits in `played` bars, or null when not even one bar has played. */
export const fitBars = (played: number): CaptureBars | null => [...CAPTURE_BARS].reverse().find((bars) => bars <= played) ?? null;

const STEM_TAG: Readonly<Record<StemName, string>> = { voice: "Vox", drums: "Drums", bass: "Bass", rest: "Music" };

/**
 * What a capture holds, said in its name so a vocal capture never reads like a full one at arm's length: one or two stems by name
 * ("Vox", "Drums+Bass"), three as the one left out ("No Vox"), all four or a mix-only deck as "Full".
 */
export function stemTag(stems: "mix" | readonly StemName[]): string {
  if (stems === "mix" || stems.length === 0 || stems.length >= STEM_NAMES.length) return "Full";
  if (stems.length === STEM_NAMES.length - 1) return `No ${STEM_TAG[STEM_NAMES.find((one) => !stems.includes(one))!]}`;
  return STEM_NAMES.filter((one) => stems.includes(one)).map((one) => STEM_TAG[one]).join("+");
}

/** The library name of a captured clip: its stems, then the track ("Vox · Slow Night Bus"). */
export const captureName = (stems: "mix" | readonly StemName[], title: string): string => `${stemTag(stems)} · ${title}`;

/** The stems a clip holds when they are fewer than all four, for the pad's stem glyph; null for a full or unknown clip. */
export function clipStems(clip: LibraryClip | null): readonly StemName[] | null {
  const stems = clip?.source?.stems;
  if (!stems || stems === "mix" || stems.length === 0 || stems.length >= STEM_NAMES.length) return null;
  return STEM_NAMES.filter((one) => stems.includes(one));
}

const SEPARATOR = / (?:·|–|—|-) /;

/**
 * A pad's name in two lines that keep the part that tells pads apart: split at its first separator ("Vocal chop – hey" → "Vocal chop",
 * "hey"; "Vox · Slow Night Bus" → "Vox", "Slow Night Bus"), each line cut on its own. Null for a name without one (it wraps instead).
 */
export function nameLines(name: string): readonly [head: string, tail: string] | null {
  const match = SEPARATOR.exec(name);
  if (!match || match.index === 0) return null;
  const tail = name.slice(match.index + match[0].length).trim();
  return tail ? [name.slice(0, match.index), tail] : null;
}

const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? "" : "s"}`;

/** Beats as a pad caption: whole beats, or a fraction for the short clips ("1/2 beat"). */
export function beatsText(beats: number): string {
  if (beats >= 1 && Number.isInteger(beats)) return plural(beats, "beat");
  const quarters = Math.round(beats * 4);
  return quarters % 2 === 0 ? `${quarters / 2}/2 beat` : `${quarters}/4 beat`;
}

/** The clip beat the pass is on, 1-based ("beat 3 of 8"), from the progress fraction of the pass. */
export const passBeat = (fraction: number, beats: number): number => Math.min(Math.max(1, Math.ceil(beats)), Math.floor(fraction * beats) + 1);

/**
 * Where a playing pad is in its pass, 0–1: the latest `clip.state`'s `position_beats` advanced by the clock beats since it arrived (the UI
 * never owns time: it extrapolates the engine's last word). A clip that does not follow the tempo runs at its own `bpm`.
 */
export function passFraction(input: {
  readonly positionBeats: number; readonly beats: number; readonly sinceClockBeats: number; readonly followTempo: boolean;
  readonly clipBpm: number | null; readonly clockBpm: number;
}): number {
  const { positionBeats, beats, sinceClockBeats, followTempo, clipBpm, clockBpm } = input;
  if (beats <= 0) return 0;
  const rate = followTempo || !clipBpm || clockBpm <= 0 ? 1 : clipBpm / clockBpm;
  const at = positionBeats + Math.max(0, sinceClockBeats) * rate;
  return (((at % beats) + beats) % beats) / beats;
}

/** Clock beats left until a queued launch or a pending stop lands; never below zero. */
export const beatsUntil = (atBeat: number, clockBeat: number): number => Math.max(0, atBeat - clockBeat);

/** The countdown a queued or stopping pad shows: whole beats left, rounded up ("in 3"); "now" inside the last beat's end. */
export function countdownText(beatsLeft: number): string {
  const whole = Math.ceil(beatsLeft - 1e-6);
  return whole <= 0 ? "now" : `in ${whole}`;
}

/**
 * Blinking follows the clock (DESIGN.md: queued and stopping blink, at most 2 Hz): on for the first half of each blink period, the period
 * a whole number of beats long enough to stay at or under 2 flashes a second.
 */
export function blinkOn(clockBeat: number, bpm: number): boolean {
  const period = Math.max(1, Math.ceil(bpm / 120));
  const phase = (((clockBeat % period) + period) % period) / period;
  return phase < 0.5;
}

export interface PadNameParts {
  readonly row: PadIndex;
  readonly column: PadIndex;
  readonly cell: PadCell;
  readonly clip: LibraryClip | null;
  /** 1-based beat of a playing pad's pass, when known. */
  readonly beat: number | null;
  /** Whole beats until a queued or stopping pad changes. */
  readonly countdown: number | null;
}

/** The pad's display name: its library clip's name, else what the engine says it holds. */
export function clipName(cell: PadCell, clip: LibraryClip | null): string {
  if (clip) return clip.name;
  return cell.beats ? `Clip, ${beatsText(cell.beats)}` : "Clip";
}

const STATE_WORD: Readonly<Record<PadLook, string>> = {
  empty: "empty", loaded: "loaded", queued: "queued", playing: "playing", stopping: "stopping", pending: "loading", failed: "failed",
};

/** The accessible name of a pad (DESIGN.md, Pad grid keyboard and screen reader): "Row 2, column 5, Vocal chop, loop, playing, beat 3 of 8". */
export function padName({ row, column, cell, clip, beat, countdown }: PadNameParts, capturing = false): string {
  const where = `Row ${row}, column ${column}`;
  const look = padLook(cell);
  if (look === "pending") return `${where}, ${capturing ? "capturing" : "loading"}`;
  if (cell.state === "empty") return look === "failed" ? `${where}, empty, failed: ${cell.failure}` : `${where}, empty`;
  const parts = [where, clipName(cell, clip)];
  if (cell.mode) parts.push(MODE_LABEL[cell.mode].toLowerCase());
  parts.push(STATE_WORD[look]);
  if (look === "failed" && cell.failure) parts.push(cell.failure);
  if (look === "playing" && beat !== null && cell.beats) parts.push(`beat ${beat} of ${Math.max(1, Math.ceil(cell.beats))}`);
  if ((look === "queued" || look === "stopping") && countdown !== null) parts.push(countdown <= 0 ? "now" : `in ${plural(countdown, "beat")}`);
  return parts.join(", ");
}

/** Keyboard pad maps (the registry's `clip.launch`, bound to physical keys while the grid has focus). */
export type KeyMapMode = "off" | "4x4" | "8x8";
export const KEY_MAP_MODES: readonly KeyMapMode[] = ["off", "4x4", "8x8"];
export const KEY_MAP_LABEL: Readonly<Record<KeyMapMode, string>> = { off: "Off", "4x4": "4×4", "8x8": "8×8" };

/** The four letter rows of a US keyboard, eight keys each, as `KeyboardEvent.code` and as printed. */
const KEY_ROWS: readonly (readonly (readonly [code: string, label: string])[])[] = [
  [["Digit1", "1"], ["Digit2", "2"], ["Digit3", "3"], ["Digit4", "4"], ["Digit5", "5"], ["Digit6", "6"], ["Digit7", "7"], ["Digit8", "8"]],
  [["KeyQ", "Q"], ["KeyW", "W"], ["KeyE", "E"], ["KeyR", "R"], ["KeyT", "T"], ["KeyY", "Y"], ["KeyU", "U"], ["KeyI", "I"]],
  [["KeyA", "A"], ["KeyS", "S"], ["KeyD", "D"], ["KeyF", "F"], ["KeyG", "G"], ["KeyH", "H"], ["KeyJ", "J"], ["KeyK", "K"]],
  [["KeyZ", "Z"], ["KeyX", "X"], ["KeyC", "C"], ["KeyV", "V"], ["KeyB", "B"], ["KeyN", "N"], ["KeyM", "M"], ["Comma", ","]],
];

export interface KeyCap {
  readonly code: string;
  readonly shift: boolean;
  readonly label: string;
}

export interface PadAt {
  readonly row: PadIndex;
  readonly column: PadIndex;
}

/** The 4 × 4 block (top-left, top-right, bottom-left, bottom-right) that holds a pad. */
const blockOf = ({ row, column }: PadAt) => ({ top: row <= 4 ? 0 : 4, left: column <= 4 ? 0 : 4 });

/**
 * The key of a pad in a map, if it has one. 4 × 4: keys `1–4`, `Q–R`, `A–F`, `Z–V` play the block that holds the focused pad. 8 × 8:
 * the four key rows play rows 1–4 and, with Shift, rows 5–8.
 */
export function keyForPad(mode: KeyMapMode, pad: PadAt, focus: PadAt): KeyCap | null {
  if (mode === "off") return null;
  if (mode === "4x4") {
    const block = blockOf(focus);
    const r = pad.row - 1 - block.top;
    const c = pad.column - 1 - block.left;
    if (r < 0 || r > 3 || c < 0 || c > 3) return null;
    const [code, label] = KEY_ROWS[r]![c]!;
    return { code, shift: false, label };
  }
  const shift = pad.row > 4;
  const [code, label] = KEY_ROWS[(pad.row - 1) % 4]![pad.column - 1]!;
  return { code, shift, label: shift ? `⇧${label}` : label };
}

/** The pad a key press plays in a map, if any (modifiers other than Shift never map). */
export function padForKey(mode: KeyMapMode, code: string, shift: boolean, focus: PadAt): PadAt | null {
  if (mode === "off") return null;
  const r = KEY_ROWS.findIndex((keys) => keys.some(([one]) => one === code));
  if (r < 0) return null;
  const c = KEY_ROWS[r]!.findIndex(([one]) => one === code);
  if (mode === "4x4") {
    if (shift || c > 3) return null;
    const block = blockOf(focus);
    return { row: (block.top + r + 1) as PadIndex, column: (block.left + c + 1) as PadIndex };
  }
  return { row: (r + 1 + (shift ? 4 : 0)) as PadIndex, column: (c + 1) as PadIndex };
}

/**
 * A mini waveform of a captured clip: the peaks of its source regions in the track's mix waveform, `columns` bars, 0–1. Beats are seconds
 * from the track's grid (`beats`, seconds of each beat); a region past the last listed beat continues at the grid's tempo.
 */
export function clipPeaks(input: {
  readonly regions: readonly { readonly source_beat: number; readonly beats: number }[];
  readonly beats: readonly number[];
  readonly bpm: number;
  readonly peak: ArrayLike<number>;
  readonly binsPerSecond: number;
  readonly columns: number;
}): number[] {
  const { regions, beats, bpm, peak, binsPerSecond, columns } = input;
  const secondOf = (beat: number) => {
    if (beat < beats.length && beat >= 0) return beats[Math.floor(beat)]! + (beat % 1) * (60 / bpm);
    const last = beats.length - 1;
    return (beats[last] ?? 0) + (beat - last) * (60 / bpm);
  };
  const spans = regions.map((region) => [secondOf(region.source_beat), secondOf(region.source_beat + region.beats)] as const);
  const total = spans.reduce((sum, [from, to]) => sum + Math.max(0, to - from), 0);
  if (total <= 0 || columns <= 0) return [];
  const out: number[] = [];
  for (let at = 0; at < columns; at += 1) {
    const from = (at / columns) * total;
    const to = ((at + 1) / columns) * total;
    let top = 0;
    let offset = 0;
    for (const [spanFrom, spanTo] of spans) {
      const length = Math.max(0, spanTo - spanFrom);
      const a = Math.max(from, offset);
      const b = Math.min(to, offset + length);
      if (b > a) {
        const first = Math.floor((spanFrom + a - offset) * binsPerSecond);
        const last = Math.max(first + 1, Math.ceil((spanFrom + b - offset) * binsPerSecond));
        for (let bin = Math.max(0, first); bin < last && bin < peak.length; bin += 1) top = Math.max(top, peak[bin]! / 255);
      }
      offset += length;
    }
    out.push(top);
  }
  return out;
}

/** A column of the grid as the keyboard moves through it: the row controls left of the pads, then pad columns 1–8. */
export type RowControl = "stop" | "mute" | "cue" | "gain";
export type ColumnId = RowControl | PadIndex;

/** Row 0 is the column launch buttons. */
export interface Cursor {
  readonly row: 0 | PadIndex;
  readonly col: ColumnId;
}

/**
 * The grid's columns left to right: Studio adds the row gain (DESIGN.md, Pad grid). `folded`: the Studio clip browser is open in a panel
 * too narrow for both, so the row's mute, cue and gain fold away and only its stop stays (the browser is for preparing, not mixing rows).
 */
export const gridColumns = (studio: boolean, folded = false): readonly ColumnId[] => {
  const controls: readonly RowControl[] = folded ? ["stop"] : studio ? ["stop", "mute", "cue", "gain"] : ["stop", "mute", "cue"];
  return [...controls, ...PAD_INDICES];
};

/** Whether a cursor names a cell that can hold focus: the header row has only the column launch buttons. */
export const focusable = (cursor: Cursor): boolean => cursor.row !== 0 || typeof cursor.col === "number";

/**
 * Where an arrow, Home or End key moves the cursor (DESIGN.md, Pad grid keyboard): by one cell, to the row's first or last pad (never
 * onto its controls), or with Ctrl to the corners of the pads. Answers null for keys it does not handle.
 */
export function moveCursor(cursor: Cursor, key: string, ctrl: boolean, columns: readonly ColumnId[]): Cursor | null {
  const index = Math.max(0, columns.indexOf(cursor.col));
  const firstPad = columns.indexOf(1);
  const clampCol = (at: number) => columns[Math.max(cursor.row === 0 ? firstPad : 0, Math.min(columns.length - 1, at))]!;
  const pad = (row: PadIndex, column: PadIndex): Cursor => ({ row, col: column });
  switch (key) {
    case "ArrowLeft": return { row: cursor.row, col: clampCol(index - 1) };
    case "ArrowRight": return { row: cursor.row, col: clampCol(index + 1) };
    case "ArrowUp": {
      const row = Math.max(typeof cursor.col === "number" ? 0 : 1, cursor.row - 1) as 0 | PadIndex;
      return { row, col: cursor.col };
    }
    case "ArrowDown": return { row: Math.min(8, cursor.row + 1) as PadIndex, col: cursor.col };
    case "Home": return ctrl ? pad(1, 1) : { row: cursor.row, col: 1 };
    case "End": return ctrl ? pad(8, 8) : { row: cursor.row, col: 8 };
    default: return null;
  }
}
