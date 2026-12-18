import { describe, expect, it } from "vitest";
import type { Uid } from "../../bridge/library";
import { buildQuery, filtered } from "./query";
import type { LibraryUi } from "./model";

const base: Pick<LibraryUi, "node" | "search" | "tags" | "keyFits" | "bpmNear" | "colours" | "bpms" | "keys" | "sort"> = {
  node: { kind: "all" }, search: "", tags: {}, keyFits: false, bpmNear: false, colours: [], bpms: [], keys: [], sort: [],
};
const master = { key: { tonic: 9, mode: "minor" as const }, bpm: 124 };

describe("library query", () => {
  it("lists everything newest first with no sort the library would refuse", () => {
    const built = buildQuery({ ...base, sort: [{ field: "position", dir: "asc" }, { field: "relevance", dir: "desc" }] }, null, master);
    expect(built.query).toEqual({ facets: ["colour", "key", "bpm"] });
    expect(filtered(built)).toBe(false);
  });

  it("turns chosen BPM buckets and keys into any-of groups, one value into its rule", () => {
    expect(buildQuery({ ...base, bpms: [124], keys: ["8A", "9A"] }, null, master).query.filter).toEqual({
      match: "all",
      rules: [
        { match: "all", rules: [{ field: "bpm", op: "gte", value: 124 }, { field: "bpm", op: "lt", value: 125 }] },
        { match: "any", rules: [{ field: "key", op: "is", value: { tonic: 9, mode: "minor" } }, { field: "key", op: "is", value: { tonic: 4, mode: "minor" } }] },
      ],
    });
    const two = buildQuery({ ...base, bpms: [120, 128] }, null, master).query.filter!.rules[0] as { match: string; rules: unknown[] };
    expect(two.match).toBe("any");
    expect(two.rules).toHaveLength(2);
  });

  it("scopes to the tree node and keeps crate order in a crate", () => {
    const built = buildQuery({ ...base, node: { kind: "crate", uid: "k1" as Uid }, sort: [{ field: "position", dir: "asc" }] }, null, master);
    expect(built.query).toMatchObject({ scope: { crate: "k1" }, sort: [{ field: "position", dir: "asc" }] });
  });

  it("joins search rules, tag modes and the master deck's key and tempo in one all-of filter", () => {
    const built = buildQuery({
      ...base, search: "warm bpm:120-130", tags: { a: "any", b: "all", c: "none" } as LibraryUi["tags"], keyFits: true, bpmNear: true, colours: ["red"],
    }, null, master);
    expect(built.query.text).toBe("warm");
    expect(built.query.filter).toEqual({
      match: "all",
      rules: [
        { field: "bpm", op: "between", value: [120, 130] },
        { field: "tag", op: "has_any", value: ["a"] },
        { field: "tag", op: "has_all", value: ["b"] },
        { field: "tag", op: "has_none", value: ["c"] },
        { field: "key", op: "compatible_with", value: master.key },
        { field: "bpm", op: "near", value: { bpm: 124, pct: 6, half_double: true } },
        { field: "colour", op: "in", value: ["red"] },
      ],
    });
    expect(filtered(built)).toBe(true);
  });

  it("drops the deck filters when the master deck has no key or tempo", () => {
    expect(buildQuery({ ...base, keyFits: true, bpmNear: true }, null, { key: null, bpm: null }).query.filter).toBeUndefined();
  });
});
