import { describe, expect, it } from "vitest";
import { PAD_INDICES } from "../../bridge/engine";
import { emptySlot, IDLE_TRANSPORT, type DeckSlot } from "../../state/decks";
import { EMPTY_PAD, type PadCell } from "../../state/pads";
import { mixOnlyReason } from "./CaptureStrip";
import {
  barsPlayed, beatsText, blinkOn, captureName, clipPeaks, countdownText, gridColumns, keyForPad, moveCursor, padForKey, padLook, padName, padTitle, passBeat,
  passFraction,
} from "./padModel";

const playing: PadCell = { ...EMPTY_PAD, state: "playing", mode: "loop", beats: 8, followTempo: true, positionBeats: 2, atBeat: null };

describe("pad model", () => {
  it("names a pad as DESIGN.md says, with its state and beat", () => {
    expect(padName({ row: 2, column: 5, cell: EMPTY_PAD, clip: null, beat: null, countdown: null })).toBe("Row 2, column 5, empty");
    const clip = { name: "Vocal chop" } as never;
    expect(padName({ row: 2, column: 5, cell: playing, clip, beat: 3, countdown: null })).toBe("Row 2, column 5, Vocal chop, loop, playing, beat 3 of 8");
    const queued: PadCell = { ...playing, state: "queued", positionBeats: null, atBeat: 16 };
    expect(padName({ row: 1, column: 1, cell: queued, clip, beat: null, countdown: 2 })).toBe("Row 1, column 1, Vocal chop, loop, queued, in 2 beats");
    expect(padName({ row: 1, column: 1, cell: { ...EMPTY_PAD, pending: true }, clip: null, beat: null, countdown: null }, true)).toBe("Row 1, column 1, capturing");
  });

  it("keeps pending, failed and the engine states apart", () => {
    expect(padLook({ ...playing, pending: true })).toBe("pending");
    expect(padLook({ ...playing, failure: "pad_busy" })).toBe("failed");
    expect(padLook(playing)).toBe("playing");
  });

  it("extrapolates a pass from the latest clip.state and the clock, and wraps it", () => {
    expect(passFraction({ positionBeats: 2, beats: 8, sinceClockBeats: 2, followTempo: true, clipBpm: 124, clockBpm: 124 })).toBe(0.5);
    expect(passFraction({ positionBeats: 6, beats: 8, sinceClockBeats: 4, followTempo: true, clipBpm: 124, clockBpm: 124 })).toBe(0.25);
    // A clip at its own 62 BPM under a 124 BPM clock moves half as fast.
    expect(passFraction({ positionBeats: 0, beats: 8, sinceClockBeats: 4, followTempo: false, clipBpm: 62, clockBpm: 124 })).toBe(0.25);
    expect(passBeat(0.5, 8)).toBe(5);
    expect(passBeat(0.999, 8)).toBe(8);
  });

  it("counts down in whole beats and blinks with the clock at no more than 2 Hz", () => {
    expect(countdownText(2.2)).toBe("in 3");
    expect(countdownText(0)).toBe("now");
    expect(blinkOn(10.2, 120)).toBe(true);
    expect(blinkOn(10.7, 120)).toBe(false);
    // At 128 BPM one blink spans two beats (1.07 Hz), never 2.13 Hz.
    expect(blinkOn(11.2, 128)).toBe(false);
    expect(blinkOn(10.9, 128)).toBe(true);
  });

  it("maps keys to pads: 4 × 4 follows the focused block, 8 × 8 uses Shift for rows 5–8", () => {
    expect(keyForPad("4x4", { row: 1, column: 1 }, { row: 1, column: 1 })?.label).toBe("1");
    expect(keyForPad("4x4", { row: 6, column: 7 }, { row: 5, column: 5 })?.label).toBe("E");
    expect(keyForPad("4x4", { row: 1, column: 7 }, { row: 1, column: 1 })).toBeNull();
    expect(keyForPad("8x8", { row: 7, column: 8 }, { row: 1, column: 1 })?.label).toBe("⇧K");
    expect(padForKey("8x8", "KeyK", true, { row: 1, column: 1 })).toEqual({ row: 7, column: 8 });
    expect(padForKey("4x4", "KeyW", false, { row: 5, column: 5 })).toEqual({ row: 6, column: 6 });
    expect(padForKey("off", "KeyW", false, { row: 1, column: 1 })).toBeNull();
  });

  it("gives every pad of both registry maps one key that plays it back", () => {
    for (const mode of ["4x4", "8x8"] as const) {
      for (const focus of [{ row: 1, column: 1 }, { row: 6, column: 7 }] as const) {
        const seen = new Set<string>();
        for (const row of PAD_INDICES) {
          for (const column of PAD_INDICES) {
            const key = keyForPad(mode, { row, column }, focus);
            if (!key) continue;
            seen.add(`${key.code}${key.shift}`);
            expect(padForKey(mode, key.code, key.shift, focus)).toEqual({ row, column });
          }
        }
        expect(seen.size).toBe(mode === "4x4" ? 16 : 64);
      }
    }
  });

  it("moves the grid cursor by cell, row ends and corners, never onto the empty header corner", () => {
    const columns = gridColumns(false);
    expect(moveCursor({ row: 1, col: 1 }, "ArrowLeft", false, columns)).toEqual({ row: 1, col: "cue" });
    expect(moveCursor({ row: 0, col: 1 }, "ArrowLeft", false, columns)).toEqual({ row: 0, col: 1 });
    expect(moveCursor({ row: 1, col: "stop" }, "ArrowUp", false, columns)).toEqual({ row: 1, col: "stop" });
    expect(moveCursor({ row: 1, col: 4 }, "ArrowUp", false, columns)).toEqual({ row: 0, col: 4 });
    expect(moveCursor({ row: 3, col: 4 }, "End", false, columns)).toEqual({ row: 3, col: 8 });
    expect(moveCursor({ row: 3, col: 4 }, "End", true, columns)).toEqual({ row: 8, col: 8 });
    expect(moveCursor({ row: 3, col: 4 }, "Home", true, columns)).toEqual({ row: 1, col: 1 });
    expect(gridColumns(true)).toContain("gain");
  });

  it("keeps Home and End on the row's pads, never its controls", () => {
    const columns = gridColumns(true);
    expect(moveCursor({ row: 4, col: 6 }, "Home", false, columns)).toEqual({ row: 4, col: 1 });
    expect(moveCursor({ row: 4, col: "gain" }, "End", false, columns)).toEqual({ row: 4, col: 8 });
  });

  it("counts the bars a capture can take before the playhead, as the engine does", () => {
    expect(barsPlayed({ beat: 9.5, timelineBeat: null, downbeat: 1, beatsPerBar: 4 })).toBe(2);
    expect(barsPlayed({ beat: 0.5, timelineBeat: null, downbeat: 1, beatsPerBar: 4 })).toBe(0);
    expect(barsPlayed({ beat: 40, timelineBeat: 12.2, downbeat: 0, beatsPerBar: 4 })).toBe(3);
    expect(barsPlayed({ beat: null, timelineBeat: null, downbeat: 0, beatsPerBar: 4 })).toBeNull();
  });

  it("names captures by their stems; the pad shows the track, its stem dots the stems", () => {
    expect(captureName(["voice"], "Slow Night Bus")).toBe("Vox · Slow Night Bus");
    expect(captureName(["bass", "drums"], "X")).toBe("Drums+Bass · X");
    expect(captureName(["voice", "drums", "bass"], "X")).toBe("No Music · X");
    expect(captureName("mix", "X")).toBe("Full · X");
    const loaded: PadCell = { ...EMPTY_PAD, state: "loaded", beats: 16 };
    const capture = (name: string, stems: "mix" | readonly ("voice" | "drums")[]) => ({ name, source: { stems } }) as never;
    expect(padTitle(loaded, capture("Vox · Slow Night Bus", ["voice"]))).toBe("Slow Night Bus");
    expect(padTitle(loaded, capture("Full · Slow Night Bus", "mix"))).toBe("Slow Night Bus");
    expect(padTitle(loaded, capture("Renamed by hand", ["voice", "drums"]))).toBe("Renamed by hand");
    expect(padTitle(loaded, { name: "Vocal chop – hey" } as never)).toBe("Vocal chop – hey");
    expect(padTitle(loaded, null)).toBe("Clip, 16 beats");
  });

  it("folds the row controls to the stop alone beside the clip browser", () => {
    const folded = gridColumns(true, true);
    expect(folded).toEqual(["stop", 1, 2, 3, 4, 5, 6, 7, 8]);
    expect(moveCursor({ row: 2, col: 1 }, "ArrowLeft", false, folded)).toEqual({ row: 2, col: "stop" });
  });

  it("cuts a captured clip's regions out of the track's waveform", () => {
    const peak = new Uint8Array(1000);
    peak.fill(255, 100, 200);
    // 120 BPM: beat n at n/2 s; 100 bins per second; beats 2–4 are 1.0–2.0 s, the loud bins.
    const beats = Array.from({ length: 16 }, (_, at) => at / 2);
    expect(clipPeaks({ regions: [{ source_beat: 2, beats: 2 }], beats, bpm: 120, peak, binsPerSecond: 100, columns: 4 })).toEqual([1, 1, 1, 1]);
    const quiet = clipPeaks({ regions: [{ source_beat: 6, beats: 2 }], beats, bpm: 120, peak, binsPerSecond: 100, columns: 4 });
    expect(Math.max(...quiet)).toBe(0);
    expect(beatsText(0.5)).toBe("1/2 beat");
    expect(beatsText(4)).toBe("4 beats");
  });

  it("says why a capture takes the mix: splitting with its percent, ready to switch, failed, or no stems", () => {
    const mix: DeckSlot = { ...emptySlot(), stage: "ready", transport: { ...IDLE_TRANSPORT, stems: null } };
    expect(mixOnlyReason(emptySlot())).toBeNull();
    expect(mixOnlyReason({ ...mix, transport: { ...IDLE_TRANSPORT, stems: 4 as never } })).toBeNull();
    expect(mixOnlyReason({ ...mix, jobId: "ui-1", splitFraction: 0.424 })).toEqual({
      short: "Mix only: stems splitting, 42%", long: "Stems are splitting, 42%: until they are ready the capture takes the mix",
    });
    expect(mixOnlyReason({ ...mix, jobId: "ui-1", stemsReady: {} as never })?.short).toBe("Mix only: the switch to stems was refused");
    expect(mixOnlyReason({ ...mix, splitFailure: { component: "Stems", message: "model_missing" } })?.long).toBe("The stem split failed (model_missing): the capture takes the mix");
    expect(mixOnlyReason(mix)?.short).toBe("Mix only: this deck has no stems");
    // No stem model installed: no split was ever possible, so no failure is claimed.
    expect(mixOnlyReason({ ...mix, splitFailure: { component: "Stems", message: "model_missing" } }, true)?.short).toBe("Mix only: no stem model installed");
    expect(mixOnlyReason(mix, true)?.long).toBe("No stem model is installed, so this deck has no stems: the capture takes the mix. Set up stems installs one.");
  });
});
