import { describe, expect, it } from "vitest";
import { UNKNOWN_ARTIST, artistOrPlaceholder, camelot, formatTempo, keysCompatible, ratioSemitones, shiftKey } from "./format";

describe("keys", () => {
  it("reads Camelot and musical names to the same wheel position", () => {
    expect(camelot("8A")).toEqual({ number: 8, letter: "A" });
    expect(camelot("08b")).toEqual({ number: 8, letter: "B" });
    expect(camelot("Am")).toEqual({ number: 8, letter: "A" });
    expect(camelot("C")).toEqual({ number: 8, letter: "B" });
    expect(camelot("F#m")).toEqual({ number: 11, letter: "A" });
    expect(camelot("Bb")).toEqual({ number: 6, letter: "B" });
    expect(camelot("E minor")).toEqual({ number: 9, letter: "A" });
    expect(camelot("not a key")).toBeNull();
  });

  it("calls same key, one step and relative major or minor compatible, and nothing else", () => {
    expect(keysCompatible("8A", "8A")).toBe(true);
    expect(keysCompatible("8A", "9A")).toBe(true);
    expect(keysCompatible("12A", "1A")).toBe(true);
    expect(keysCompatible("8A", "8B")).toBe(true);
    expect(keysCompatible("8A", "9B")).toBe(false);
    expect(keysCompatible("8A", "10A")).toBe(false);
    expect(keysCompatible("8A", undefined)).toBe(false);
  });

  it("shifts a key 7 wheel steps per semitone", () => {
    expect(shiftKey("8A", 1)).toBe("3A");
    expect(shiftKey("8A", -1)).toBe("1A");
    expect(shiftKey("8B", 12)).toBe("8B");
    expect(shiftKey("8A", ratioSemitones(1.06))).toBe("3A");
  });

  it("formats tempo as a signed percentage", () => {
    expect(formatTempo(1.024)).toBe("+2.40%");
    expect(formatTempo(0.95)).toBe("−5.00%");
    expect(formatTempo(1)).toBe("±0.00%");
  });
});

describe("artistOrPlaceholder", () => {
  it("shows the one placeholder for an artist the source left empty", () => {
    expect(artistOrPlaceholder("")).toBe(UNKNOWN_ARTIST);
    expect(artistOrPlaceholder("  ")).toBe(UNKNOWN_ARTIST);
    expect(artistOrPlaceholder(undefined)).toBe(UNKNOWN_ARTIST);
    expect(artistOrPlaceholder("Aster Vale")).toBe("Aster Vale");
  });
});
