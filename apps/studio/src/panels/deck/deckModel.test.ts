import { describe, expect, it } from "vitest";
import { emptySlot, IDLE_TRANSPORT, type DeckSlot } from "../../state/decks";
import { analysisKeyName, beatsLabel, cueColourName, cueColourPaint, deckTimes, effectiveRange, endLevel, heardKey, keyMatchShift, keyUnsure, loopBeats, refusalLabel, stemsState } from "./deckModel";

const playing = (change: Partial<DeckSlot["transport"]> = {}, slot: Partial<DeckSlot> = {}): DeckSlot => ({
  ...emptySlot(), stage: "ready", ...slot,
  transport: { ...IDLE_TRANSPORT, playing: true, durationFrames: 48000 * 200, sampleRate: 48000, bpm: 120, ...change },
});

describe("key match", () => {
  it("finds the smallest shift onto the master key or its relative", () => {
    expect(keyMatchShift("8A", "8A")).toBe(0);
    expect(keyMatchShift("8A", "8B")).toBe(0);
    expect(keyMatchShift("8A", "3A")).toBe(1);
    expect(keyMatchShift("3A", "8A")).toBe(-1);
    expect(keyMatchShift("8A", "10A")).toBe(2);
  });

  it("breaks a tie toward the negative and refuses unknown keys", () => {
    expect(keyMatchShift("1A", "7A")).toBe(-6);
    expect(keyMatchShift(null, "7A")).toBeNull();
    expect(keyMatchShift("8A", "unknown")).toBeNull();
  });

  it("hears pitch and, without key lock, the tempo", () => {
    expect(heardKey(playing({ pitchSemitones: 1, keylock: true }), "Am")).toBe("3A");
    expect(heardKey(playing({ pitchSemitones: 0, keylock: false, tempoRatio: 2 ** (1 / 12) }), "Am")).toBe("3A");
    expect(heardKey(playing({ pitchSemitones: 0, keylock: true, tempoRatio: 1.06 }), "Am")).toBe("8A");
  });

  it("names analysis keys so the wheel reads them", () => {
    expect(analysisKeyName({ tonic: 9, mode: "minor", confidence: 1, source: "dsp" })).toBe("Am");
    expect(analysisKeyName({ tonic: 10, mode: "major", confidence: 1, source: "dsp" })).toBe("Bb");
  });
});

describe("remaining time and the end warning", () => {
  it("divides what is left by the tempo ratio", () => {
    expect(deckTimes(playing({ tempoRatio: 2 }), 100).remaining).toBeCloseTo(50);
    expect(deckTimes(playing(), 100).elapsed).toBe(100);
  });

  it("counts on the edit-list timeline when one is set", () => {
    const grid = { beats: [0, 0.5], bpm: 120, downbeat_index: 0 };
    const slot = playing({ positionFrame: 0, edit: { region: 0, timelineBeat: 60, timelineBeats: 100 } }, { grid });
    const times = deckTimes(slot, 0);
    expect(times.elapsed).toBeCloseTo(30);
    expect(times.remaining).toBeCloseTo(20);
  });

  it("warns at 30 s, alarms at 15 s, only while playing and not held by a loop", () => {
    expect(endLevel(playing(), 45)).toBe(0);
    expect(endLevel(playing(), 29)).toBe(30);
    expect(endLevel(playing(), 14)).toBe(15);
    expect(endLevel(playing({ playing: false }), 14)).toBe(0);
    expect(endLevel(playing({ beat: 10, loop: { active: true, startBeat: 8, endBeat: 12 } }), 14)).toBe(0);
  });

  it("writes beat sizes as DJs read them", () => {
    expect(beatsLabel(0.0625)).toBe("1/16");
    expect(beatsLabel(4)).toBe("4");
  });
});

describe("cue colours", () => {
  it("stores the eight named track colours as the schema's RGB and paints them from the theme", () => {
    expect(cueColourName("#FFA500")).toBe("orange");
    expect(cueColourPaint("#ffa500")).toBe("var(--track-orange)");
    expect(cueColourName("#123456")).toBeNull();
    expect(cueColourPaint("#123456")).toBe("#123456");
    expect(cueColourPaint(null)).toBeNull();
  });
});

describe("tempo range", () => {
  it("keeps the chosen range, and widens it while the tempo lies outside", () => {
    expect(effectiveRange(0.08, 1.05)).toBe(0.08);
    expect(effectiveRange(0.08, 1 - 0.157)).toBe(0.16);
    expect(effectiveRange(0.08, 1.3)).toBe(0.5);
    expect(effectiveRange(0.16, 1.02)).toBe(0.16);
  });
});

describe("loop length", () => {
  it("names a measured span by the loop size it is within 5 % of, else to at most two decimals", () => {
    expect(loopBeats(10, 17.804166666666666)).toBe(8);
    expect(loopBeats(2, 2.5)).toBe(0.5);
    expect(beatsLabel(loopBeats(0, 3.240246406570842))).toBe("3.24");
    expect(beatsLabel(0.125)).toBe("1/8");
    expect(beatsLabel(16)).toBe("16");
    expect(beatsLabel(0.3)).toBe("0.3");
  });
});

describe("refusal label", () => {
  it("says a refusal in plain words, never the engine's code", () => {
    expect(refusalLabel("deck_empty")).toBe("Not loaded");
    expect(refusalLabel("invalid_value")).toBe("Refused");
    expect(refusalLabel("internal")).toBe("Engine");
  });
});

describe("stems state", () => {
  const stems = { track_hash: "h", model_id: "htdemucs" };
  const run = { provider: "cuda" as const, device: "RTX" };
  it("says a split is under way with its percent while the deck plays its mix, never that the stems are split", () => {
    const splitting = stemsState(playing({}, { jobId: "job", run, splitFraction: 0.42 }));
    expect(splitting.status).toBe("Splitting stems 42%");
    expect(splitting.reason).toMatch(/^Stems are splitting, 42%/);
    expect(splitting.short).toBe("Split 42%");
  });

  it("names where playing stems came from, and gives no reason", () => {
    expect(stemsState(playing({ stems }, { jobId: "job", run, splitFraction: 1 }))).toEqual({ status: "Stems split on CUDA", reason: null, short: null });
    expect(stemsState(playing({ stems }, { cached: true, run })).status).toBe("Stems from cache");
    expect(stemsState(playing({ stems })).status).toBe("Stems ready");
  });

  it("says when the engine refused the switch to split stems, when a split failed, and when none runs", () => {
    expect(stemsState(playing({}, { jobId: "job", stemsReady: stems })).short).toBe("Not switched");
    expect(stemsState(playing({}, { splitFailure: { component: "Stems", message: "no model" } })).reason).toMatch(/split failed \(Stems: no model\)/);
    expect(stemsState(playing()).status).toBe("Mix only");
    // With no stem model installed the cause is the missing model, not a failed split.
    const missing = stemsState(playing({}, { splitFailure: { component: "Stems", message: "not installed" } }), true);
    expect(missing.status).toBe("No stem model: playing the full mix");
    expect(missing.reason).toMatch(/install one in Setup$/);
  });
});

describe("unsure key", () => {
  const result = (confidence: number, source: "dsp" | "user" = "dsp") => ({ key: { tonic: 9, mode: "minor" as const, confidence, source } }) as unknown as Parameters<typeof keyUnsure>[0];
  it("marks the lowest-confidence analysed key unsure, never a user's key or a missing one", () => {
    expect(keyUnsure(result(0.08))).toBe(true);
    expect(keyUnsure(result(0.37))).toBe(false);
    expect(keyUnsure(result(0.08, "user"))).toBe(false);
    expect(keyUnsure(null)).toBe(false);
  });
});
