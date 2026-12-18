import { describe, expect, it } from "vitest";
import type { TagCatalog, Uid } from "../../bridge/library";
import { keyFit, keyText, shifted } from "./keys";
import { parseKey, parseSearch } from "./search";

const TAGS: TagCatalog = {
  categories: [
    { uid: "c1" as Uid, name: "Mood", position: 0, tags: [{ uid: "t1" as Uid, name: "Dark", position: 0, count: 3 }] },
    { uid: "c2" as Uid, name: "Set", position: 1, tags: [{ uid: "t2" as Uid, name: "Dark", position: 0, count: 1 }, { uid: "t3" as Uid, name: "Opener", position: 1, count: 2 }] },
  ],
};

describe("search prefixes", () => {
  it("keeps free text and turns text prefixes into contains rules", () => {
    expect(parseSearch('deep artist:"Otis Valli" "night bus"', null)).toEqual({
      text: 'deep "night bus"', rules: [{ field: "artist", op: "contains", value: "Otis Valli" }], problems: [],
    });
  });

  it("reads tempo as a range, a comparison, or a whole BPM as shown", () => {
    expect(parseSearch("bpm:120-126", null).rules).toEqual([{ field: "bpm", op: "between", value: [120, 126] }]);
    expect(parseSearch("bpm:124", null).rules).toEqual([{ field: "bpm", op: "between", value: [124, 124.99] }]);
    expect(parseSearch("rating:>=4 year:<2000", null).rules).toEqual([{ field: "rating", op: "gte", value: 4 }, { field: "year", op: "lt", value: 2000 }]);
    expect(parseSearch("energy:>6", null).rules[0]).toMatchObject({ field: "energy", op: "gt" });
    expect((parseSearch("energy:>6", null).rules[0] as { value: number }).value).toBeCloseTo(0.6);
  });

  it("reads keys in both notations, with ~ for compatible keys", () => {
    expect(parseKey("8A")).toEqual({ tonic: 9, mode: "minor" });
    expect(parseKey("Am")).toEqual({ tonic: 9, mode: "minor" });
    expect(parseSearch("key:8A~", null).rules).toEqual([{ field: "key", op: "compatible_with", value: { tonic: 9, mode: "minor" } }]);
  });

  it("finds tags by name or Category/Name, colours and flags", () => {
    expect(parseSearch("tag:dark", TAGS).rules).toEqual([{ field: "tag", op: "has_any", value: ["t1", "t2"] }]);
    expect(parseSearch("tag:Set/Dark", TAGS).rules).toEqual([{ field: "tag", op: "has_any", value: ["t2"] }]);
    expect(parseSearch("colour:red has:stems no:grid is:missing", null).rules).toEqual([
      { field: "colour", op: "in", value: ["red"] }, { field: "has_stems", op: "is", value: true }, { field: "bpm", op: "is_empty" }, { field: "missing", op: "is", value: true },
    ]);
  });

  it("names what it could not read and leaves it out; an unknown prefix is plain text", () => {
    const parsed = parseSearch("bpm:fast key:zz tag:none 12:30", TAGS);
    expect(parsed.rules).toEqual([]);
    expect(parsed.problems).toEqual([expect.stringMatching(/^bpm: needs a number/), expect.stringMatching(/^key: /), "tag: no tag is called “none”"]);
    expect(parsed.text).toBe("12:30");
  });
});

describe("keys", () => {
  it("writes Camelot or musical keys and follows pitch", () => {
    expect(keyText({ tonic: 9, mode: "minor" }, "camelot")).toBe("8A");
    expect(keyText({ tonic: 9, mode: "minor" }, "musical")).toBe("Am");
    expect(keyText(shifted({ tonic: 9, mode: "minor" }, 1), "camelot")).toBe("3A");
  });

  it("marks the same key, one step on the wheel and the relative key, nothing else", () => {
    const am = { tonic: 9, mode: "minor" } as const;
    expect(keyFit(am, am)).toBe("same");
    expect(keyFit({ tonic: 4, mode: "minor" }, am)).toBe("adjacent");
    expect(keyFit({ tonic: 0, mode: "major" }, am)).toBe("relative");
    expect(keyFit({ tonic: 3, mode: "minor" }, am)).toBeNull();
    expect(keyFit(null, am)).toBeNull();
  });
});
