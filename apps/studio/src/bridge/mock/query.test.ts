import { describe, expect, it } from "vitest";
import { camelot, LibraryError, type LibraryQuery, type LibraryTrack, type RuleGroup } from "../library";
import { MockLibrary } from "./library";

const NOW = Date.UTC(2026, 11, 17, 12);
const demo = () => new MockLibrary({ latencyMs: 0, demo: true, now: () => NOW });

async function everything(library: MockLibrary, query: Omit<LibraryQuery, "limit" | "cursor">, limit = 100): Promise<LibraryTrack[]> {
  const out: LibraryTrack[] = [];
  let cursor: string | undefined;
  do {
    const page = await library.tracksQuery({ ...query, limit, ...(cursor ? { cursor } : {}) });
    out.push(...page.tracks);
    cursor = page.next ?? undefined;
  } while (cursor);
  return out;
}

const tagUid = async (library: MockLibrary, category: string, name: string) =>
  (await library.tagsCatalog()).categories.find((one) => one.name === category)!.tags.find((tag) => tag.name === name)!.uid;

describe("mock library queries", () => {
  it("pages the whole collection by keyset without gaps or repeats, in sort order with nulls last", async () => {
    const library = demo();
    const first = await library.tracksQuery({ limit: 100, sort: [{ field: "bpm", dir: "asc" }] });
    expect(first.total).toBe(2000);
    expect(first.tracks).toHaveLength(100);
    const all = await everything(library, { sort: [{ field: "bpm", dir: "asc" }] });
    expect(all).toHaveLength(2000);
    expect(new Set(all.map((track) => track.uid)).size).toBe(2000);
    const bpms = all.map((track) => track.meta.bpm);
    const known = bpms.filter((bpm): bpm is number => bpm !== null);
    expect(known).toEqual([...known].sort((a, b) => a - b));
    expect(bpms.slice(known.length).every((bpm) => bpm === null)).toBe(true);
    expect(known[0]).toBeGreaterThanOrEqual(70);
    expect(known[known.length - 1]).toBeLessThanOrEqual(175);
  });

  it("sorts by several keys: artist ascending, then tempo descending", async () => {
    const tracks = await everything(demo(), { sort: [{ field: "artist", dir: "asc" }, { field: "bpm", dir: "desc" }], filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: true }] } }, 500);
    for (let at = 1; at < tracks.length; at += 1) {
      const [a, b] = [tracks[at - 1]!, tracks[at]!];
      const byArtist = a.meta.artist.toLowerCase().localeCompare(b.meta.artist.toLowerCase());
      expect(byArtist).toBeLessThanOrEqual(0);
      if (byArtist === 0 && a.meta.bpm !== null && b.meta.bpm !== null) expect(a.meta.bpm).toBeGreaterThanOrEqual(b.meta.bpm);
    }
  });

  it("refuses a cursor from another query", async () => {
    const library = demo();
    const page = await library.tracksQuery({ limit: 10, sort: [{ field: "title", dir: "asc" }] });
    await expect(library.tracksQuery({ limit: 10, sort: [{ field: "year", dir: "asc" }], cursor: page.next! })).rejects.toMatchObject({ code: "invalid_cursor" });
    await expect(library.tracksQuery({ limit: 10, cursor: "not a cursor" })).rejects.toBeInstanceOf(LibraryError);
  });

  it("searches with every term required, the last as a prefix, ranking title hits above artist hits, diacritics folded", async () => {
    const library = demo();
    const sample = (await library.tracksQuery({ limit: 1, sort: [{ field: "title", dir: "asc" }] })).tracks[0]!;
    const word = sample.meta.title.split(" ")[0]!;
    const page = await library.tracksQuery({ text: word.slice(0, -1).toLowerCase(), limit: 50 });
    expect(page.total).toBeGreaterThan(0);
    expect(page.tracks[0]!.meta.title.toLowerCase()).toContain(word.slice(0, -1).toLowerCase());
    const both = await library.tracksQuery({ text: `${word} zzzunlikely`, limit: 10 });
    expect(both.total).toBe(0);
    library.addTrack({ ...sample, uid: "01JH00000000000000000CAFE0", meta: { ...sample.meta, title: "Café Society" } });
    expect((await library.tracksQuery({ text: "cafe soc", limit: 5 })).tracks.map((track) => track.meta.title)).toContain("Café Society");
  });

  it("evaluates rules: ranges, compatible keys, tag sets, nested groups and dates", async () => {
    const library = demo();
    const vocal = await tagUid(library, "Components", "Vocal");
    const peak = await tagUid(library, "Situation", "Peak");
    const key = { tonic: 9, mode: "minor" as const };
    const filter: RuleGroup = {
      match: "all",
      rules: [
        { field: "bpm", op: "between", value: [120, 128] },
        { field: "key", op: "compatible_with", value: key },
        { match: "any", rules: [{ field: "tag", op: "has_all", value: [vocal, peak] }, { field: "rating", op: "gte", value: 4 }] },
      ],
    };
    const found = await everything(library, { filter });
    expect(found.length).toBeGreaterThan(0);
    for (const track of found) {
      expect(track.meta.bpm).toBeGreaterThanOrEqual(120);
      expect(track.meta.bpm).toBeLessThanOrEqual(128);
      expect(["8A", "7A", "9A", "8B"]).toContain(camelot(track.meta.key!));
      expect((track.user.tags.includes(vocal) && track.user.tags.includes(peak)) || track.user.rating >= 4).toBe(true);
    }
    const recent = await everything(library, { filter: { match: "all", rules: [{ field: "date_added", op: "in_last_days", value: 7 }] } });
    expect(recent.every((track) => Date.parse(track.added_at) >= NOW - 7 * 86_400_000)).toBe(true);
    const near = await everything(library, { filter: { match: "all", rules: [{ field: "bpm", op: "near", value: { bpm: 87, pct: 2, half_double: true } }] } });
    expect(near.some((track) => track.meta.bpm! > 160)).toBe(true);
  });

  it("refuses rule trees the contract calls invalid", async () => {
    const library = demo();
    const deep: RuleGroup = { match: "all", rules: [{ match: "all", rules: [{ match: "all", rules: [{ match: "all", rules: [{ match: "all", rules: [] }] }] }] }] };
    await expect(library.tracksQuery({ limit: 5, filter: deep })).rejects.toMatchObject({ code: "invalid_rule" });
    await expect(library.tracksQuery({ limit: 5, filter: { match: "all", rules: [{ field: "bpm", op: "between", value: [130, 120] }] } })).rejects.toMatchObject({ code: "invalid_rule" });
    const smart = (await library.cratesTree()).nodes.find((node) => node.kind === "smart")!;
    await expect(library.tracksQuery({ limit: 5, filter: { match: "all", rules: [{ field: "crate", op: "in", value: smart.uid }] } })).rejects.toMatchObject({ code: "invalid_rule" });
  });

  it("gives facets on the first page only, most frequent first", async () => {
    const library = demo();
    const page = await library.tracksQuery({ limit: 20, facets: ["genre", "key", "bpm"] });
    const genres = page.facets!.genre!;
    expect(genres[0]!.value).toBe("House");
    expect(genres.map((one) => one.count)).toEqual([...genres.map((one) => one.count)].sort((a, b) => b - a));
    expect(genres.reduce((sum, one) => sum + one.count, 0)).toBe(2000);
    expect(page.facets!.key!.some((one) => one.value === "8A")).toBe(true);
    const next = await library.tracksQuery({ limit: 20, facets: ["genre"], cursor: page.next! });
    expect(next.facets).toBeUndefined();
  });

  it("evaluates smart crates on read, keeps a crate's hand-set order and refuses tracks in a smart crate", async () => {
    const library = demo();
    const { nodes } = await library.cratesTree();
    const fives = nodes.find((node) => node.name === "Five stars")!;
    const page = await library.tracksQuery({ scope: { crate: fives.uid }, limit: 500 });
    expect(page.total).toBe(fives.count);
    expect(page.tracks.every((track) => track.user.rating === 5)).toBe(true);
    expect(nodes.find((node) => node.name === "Never played")!.count).toBeLessThanOrEqual(200);

    const crate = nodes.find((node) => node.name === "Glasshouse Friday")!;
    const before = (await library.tracksQuery({ scope: { crate: crate.uid }, limit: 500 })).tracks.map((track) => track.uid);
    await library.cratesReorder({ crate: crate.uid, tracks: [...before].reverse() });
    expect((await library.tracksQuery({ scope: { crate: crate.uid }, limit: 500 })).tracks.map((track) => track.uid)).toEqual([...before].reverse());
    await expect(library.cratesAdd({ crate: fives.uid, tracks: [before[0]!] })).rejects.toMatchObject({ code: "invalid_argument" });

    const folder = nodes.find((node) => node.name === "Gigs")!;
    const below = new Set<string>();
    for (const child of nodes.filter((node) => node.parent === folder.uid)) {
      for (const track of (await library.tracksQuery({ scope: { crate: child.uid }, limit: 500 })).tracks) below.add(track.uid);
    }
    expect(folder.count).toBe(below.size);
    expect((await library.tracksQuery({ scope: { crate: folder.uid }, limit: 1 })).total).toBe(below.size);
  });
});
