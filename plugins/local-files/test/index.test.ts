import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { after, before, describe, test } from "node:test";
import type { IndexedTrack, LibraryScanResult, Track } from "@mint-studio/plugin-sdk";
import type { RunningPlugin } from "@mint-studio/plugin-test-host";
import { IndexStore } from "../src/store.ts";
import type { RootRecord } from "../src/store.ts";
import { changeToken } from "../src/tags.ts";
import { changesOf, failure, launcher, png, scratchDir, statusOf, waitFor, wav } from "./fixture.ts";

const scratch = scratchDir();
const plugins = launcher();
after(() => {
  plugins.stopAll();
  scratch.remove();
});

const dataDir = () => mkdtempSync(join(scratch.dir, "data-"));
const tokenOf = (path: string) => changeToken(statSync(path, { bigint: true }));
const idByTitle = async (plugin: RunningPlugin, title: string) => {
  const [track] = (await plugin.call("library.search", { query: title, limit: 5 })).tracks.filter((t) => t.title === title);
  assert.ok(track, `no track titled ${title}`);
  return track.id;
};

/** Every page of one scan, checking the page rules on the way: one of `next` and `watermark`, `reset` only first. */
async function scan(plugin: RunningPlugin, since: string | undefined, limit: number) {
  const pages: LibraryScanResult[] = [];
  let cursor: string | undefined;
  for (;;) {
    const page = await plugin.call("library.scan", { limit, ...(since ? { since } : {}), ...(cursor ? { cursor } : {}) });
    assert.ok(page.tracks.length <= limit);
    assert.equal(Number("next" in page && page.next !== undefined) + Number("watermark" in page && page.watermark !== undefined), 1, "exactly one of next and watermark");
    if (pages.length > 0) assert.equal(page.reset, undefined, "reset only on the first page");
    pages.push(page);
    if (page.watermark !== undefined) break;
    cursor = page.next;
  }
  const tracks = pages.flatMap((p) => p.tracks);
  assert.equal(new Set(tracks.map((t) => t.id)).size, tracks.length, "each track once");
  return { tracks, removed: pages.flatMap((p) => p.removed ?? []), reset: pages[0]?.reset === true, watermark: pages.at(-1)?.watermark as string };
}

const titles = (tracks: Track[]) => tracks.map((t) => t.title).sort();

describe("the local files index", () => {
  before(() => {
    scratch.write("lib/House/01 Alpha.wav", wav({ title: "Alpha", artist: "Fictional One" }));
    scratch.write("lib/House/02 Beta.wav", wav({ title: "Beta", artist: "Fictional One" }));
    scratch.write("lib/Techno/03 Gamma.wav", wav({ title: "Gamma", artist: "Fictional Two" }));
    scratch.write("lib/Techno/04 Delta.wav", wav({ title: "Delta", artist: "Fictional Two" }));
    scratch.write("lib/Techno/05 Epsilon.wav", wav({ title: "Epsilon", artist: "Fictional Two" }));
  });

  test("reads the revision 1 metadata and serves the embedded cover through track.artwork", async () => {
    const cover = png([200, 40, 90]);
    const tagged = scratch.write("tagged/Tagged.wav", wav({ title: "Tagged", artist: "Studio Tester", album: "Generated", genre: "Deep House", year: 2019, label: "Fictional Records", comment: "Made by the test.", remixer: "Remix Person", trackNumber: 7, cover: { mime: "image/png", data: cover } }));
    scratch.write("tagged/Bare.wav", wav({ title: "Bare" }));
    scratch.write("tagged/Gif cover.wav", wav({ title: "Gif cover", genre: "Ambient", cover: { mime: "image/gif", data: Buffer.from("GIF89a-not-allowed") } }));
    const started = Date.now();
    const { plugin } = await plugins.start([join(scratch.dir, "tagged")]);
    const id = await idByTitle(plugin, "Tagged");
    const track = await plugin.call("track.get", { id });
    const { dateAdded, ...rest } = track;
    assert.deepEqual(rest, {
      id,
      title: "Tagged",
      artist: "Studio Tester",
      album: "Generated",
      durationSec: 1,
      genre: "Deep House",
      year: 2019,
      label: "Fictional Records",
      comment: "Made by the test.",
      remixer: "Remix Person",
      trackNumber: 7,
      format: "wav",
      bitrate: 64,
      sampleRate: 8000,
      artworkEmbedded: true,
      fileSize: statSync(tagged).size,
      contentChangeToken: tokenOf(tagged),
    });
    assert.ok(Date.parse(dateAdded as string) >= started - 1000, "dateAdded is when the plugin first saw the file");

    const art = await plugin.call("track.artwork", { id });
    assert.equal(art.mime, "image/png");
    assert.deepEqual(Buffer.from(art.data, "base64"), cover, "the cover bytes as they are in the tags");

    const bare = await plugin.call("track.get", { id: await idByTitle(plugin, "Bare") });
    assert.equal(bare.artworkEmbedded, undefined);
    assert.equal(await failure(plugin.call("track.artwork", { id: bare.id })), "not_found", "no cover");
    const gif = await plugin.call("track.get", { id: await idByTitle(plugin, "Gif cover") });
    assert.equal(gif.artworkEmbedded, undefined, "a cover the host cannot take is not offered");
    assert.equal(await failure(plugin.call("track.artwork", { id: gif.id })), "not_found");
  });

  test("a revision 0 host gets neither the new capabilities nor the new fields", async () => {
    const { plugin, capabilities } = await plugins.start([join(scratch.dir, "lib")], { apiRevision: null });
    assert.deepEqual(capabilities, ["browse", "search", "metadata", "resolve"]);
    const id = await idByTitle(plugin, "Alpha");
    assert.deepEqual(Object.keys(await plugin.call("track.get", { id })).sort(), ["artist", "durationSec", "id", "title"]);
    assert.equal(await failure(plugin.call("library.scan", { limit: 10 })), "unsupported");
  });

  test("library.scan pages a full snapshot, then reports only what changed since a watermark", async () => {
    const root = join(scratch.dir, "lib");
    const { plugin, capabilities } = await plugins.start([root], { data: dataDir() });
    assert.deepEqual(capabilities, ["browse", "search", "metadata", "resolve", "index", "locate"]);
    const full = await scan(plugin, undefined, 2);
    assert.deepEqual(titles(full.tracks), ["Alpha", "Beta", "Delta", "Epsilon", "Gamma"]);
    assert.equal(full.reset, false);
    assert.deepEqual(full.removed, []);
    for (const track of full.tracks as IndexedTrack[]) assert.match(track.contentChangeToken, /^\d+-\d+-r\d+$/, "mtime, size and the tag reader version");
    const id = (title: string) => (full.tracks.find((t) => t.title === title) as Track).id;

    const nothing = await scan(plugin, full.watermark, 2);
    assert.deepEqual(nothing, { tracks: [], removed: [], reset: false, watermark: full.watermark }, "no change, same watermark");

    const seen = changesOf(plugin).length;
    scratch.write("lib/House/02 Beta.wav", wav({ title: "Beta (edit)", artist: "Fictional One" }));
    const zeta = scratch.write("lib/Techno/06 Zeta.wav", wav({ title: "Zeta", artist: "Fictional Two" }));
    rmSync(join(root, "Techno", "04 Delta.wav"));
    await waitFor("library.changed for all three", () => {
      const lists = changesOf(plugin).slice(seen);
      return lists.flatMap((c) => [...(c.added ?? []), ...(c.changed ?? []), ...(c.removed ?? [])]).length >= 3 && lists;
    });
    const merged = changesOf(plugin).slice(seen);
    const zetaId = `${id("Gamma").split("/")[0]}/Techno/06 Zeta.wav`;
    assert.deepEqual(merged.flatMap((c) => c.added ?? []), [zetaId]);
    assert.deepEqual(merged.flatMap((c) => c.changed ?? []), [id("Beta")]);
    assert.deepEqual(merged.flatMap((c) => c.removed ?? []), [id("Delta")]);

    const since = await scan(plugin, full.watermark, 1);
    assert.deepEqual(titles(since.tracks), ["Beta (edit)", "Zeta"]);
    assert.deepEqual(since.removed, [id("Delta")]);
    assert.equal(since.reset, false);
    assert.notEqual(since.watermark, full.watermark);
    assert.equal((since.tracks.find((t) => t.title === "Zeta") as IndexedTrack).contentChangeToken, tokenOf(zeta));
    assert.deepEqual((await scan(plugin, since.watermark, 5)).tracks, [], "a new watermark starts after those changes");

    const reset = await scan(plugin, "0123456789abcdef.3", 10);
    assert.equal(reset.reset, true, "an unknown watermark is answered with a full scan");
    assert.deepEqual(titles(reset.tracks), ["Alpha", "Beta (edit)", "Epsilon", "Gamma", "Zeta"]);
    assert.equal(await failure(plugin.call("library.scan", { limit: 5, cursor: "not-a-cursor" })), "invalid_params");

    scratch.write("lib/Techno/04 Delta.wav", wav({ title: "Delta", artist: "Fictional Two" }));
    rmSync(zeta);
  });

  test("the index survives a restart: unchanged files keep their dateAdded and old watermarks still work", async () => {
    const root = scratch.dir + "/persist";
    scratch.write("persist/One.wav", wav({ title: "One" }));
    scratch.write("persist/Two.wav", wav({ title: "Two" }));
    const data = dataDir();
    const first = (await plugins.start([root], { data })).plugin;
    const before = await scan(first, undefined, 10);
    assert.equal(await first.shutdown(), 0);

    const two = scratch.write("persist/Two.wav", wav({ title: "Two, retagged" }));
    utimesSync(two, new Date(), new Date(Date.now() + 5000));
    rmSync(join(root, "One.wav"));
    scratch.write("persist/Three.wav", wav({ title: "Three" }));

    const second = (await plugins.start([root], { data })).plugin;
    const since = await scan(second, before.watermark, 10);
    assert.equal(since.reset, false, "the watermark from before the restart is still understood");
    assert.deepEqual(titles(since.tracks), ["Three", "Two, retagged"]);
    assert.deepEqual(since.removed, [(before.tracks.find((t) => t.title === "One") as Track).id]);
    const oldTwo = before.tracks.find((t) => t.title === "Two") as Track;
    const newTwo = since.tracks.find((t) => t.id === oldTwo.id) as Track;
    assert.equal(newTwo.dateAdded, oldTwo.dateAdded, "a changed file keeps the time it was first seen");
    assert.notEqual((newTwo as IndexedTrack).contentChangeToken, (oldTwo as IndexedTrack).contentChangeToken);
  });

  test("a folder that disappears keeps its tracks, is reported unavailable, and is reindexed when it returns", async () => {
    scratch.write("drive/Away One.wav", wav({ title: "Away One" }));
    scratch.write("drive/Away Two.wav", wav({ title: "Away Two" }));
    scratch.write("home/Stays.wav", wav({ title: "Stays" }));
    const drive = join(scratch.dir, "drive");
    const { plugin } = await plugins.start([drive, join(scratch.dir, "home")], { data: dataDir() });
    const full = await scan(plugin, undefined, 10);
    const awayTwo = (full.tracks.find((t) => t.title === "Away Two") as Track).id;

    renameSync(drive, join(scratch.dir, "drive-unplugged"));
    await waitFor("status degraded", () => statusOf(plugin)?.state === "degraded");
    assert.match(statusOf(plugin)?.message ?? "", /drive/);
    assert.deepEqual(titles((await plugin.call("library.search", { query: "wav", limit: 50 })).tracks), ["Stays"], "only readable folders are searched");
    assert.equal(await failure(plugin.call("track.get", { id: awayTwo })), "unavailable", "unavailable, not gone");
    assert.equal((await plugin.call("library.list", { limit: 10 })).nodes.length, 1);
    const whileAway = await scan(plugin, full.watermark, 10);
    assert.deepEqual(whileAway.removed, [], "nothing is removed while the folder is away");
    assert.ok(!changesOf(plugin).some((c) => c.removed?.length), "and nothing was reported removed");

    rmSync(join(scratch.dir, "drive-unplugged", "Away One.wav"));
    renameSync(join(scratch.dir, "drive-unplugged"), drive);
    await waitFor("status ready", () => statusOf(plugin)?.state === "ready");
    await waitFor("the returning folder to be reindexed", async () => (await plugin.call("library.search", { query: "away", limit: 10 })).tracks.length === 1);
    assert.equal((await plugin.call("track.get", { id: awayTwo })).title, "Away Two", "the same id as before");
    const after = await scan(plugin, full.watermark, 10);
    assert.deepEqual(after.removed, [(full.tracks.find((t) => t.title === "Away One") as Track).id], "what was deleted while away is removed once it is back");
    assert.deepEqual(after.tracks, []);
  });

  test("revoking a folder removes its tracks from the index", async () => {
    const { plugin } = await plugins.start([join(scratch.dir, "lib")], { data: dataDir() });
    const full = await scan(plugin, undefined, 50);
    const seen = changesOf(plugin).length;
    plugin.notify("folders.changed", { folders: [] });
    await waitFor("library.changed", () => changesOf(plugin).length > seen);
    assert.deepEqual([...(changesOf(plugin).at(-1)?.removed ?? [])].sort(), full.tracks.map((t) => t.id).sort());
    const since = await scan(plugin, full.watermark, 50);
    assert.deepEqual(since.removed.sort(), full.tracks.map((t) => t.id).sort());
    assert.deepEqual(since.tracks, []);
  });

  test("track.locate turns a path inside a granted folder into the track id, indexing it on demand", async () => {
    const root = join(scratch.dir, "lib");
    const { plugin } = await plugins.start([root], { data: dataDir() });
    const real = realpathSync(root);
    const alpha = await idByTitle(plugin, "Alpha");
    assert.deepEqual(await plugin.call("track.locate", { path: join(real, "House", "01 Alpha.wav") }), { id: alpha });
    assert.deepEqual(await plugin.call("track.locate", { path: join(root, "House", "..", "House", "01 Alpha.wav") }), { id: alpha }, "a path is normalised first");
    if (scratch.link("lib", "lib-alias", "dir")) {
      const viaAlias = (await plugins.start([join(scratch.dir, "lib-alias")])).plugin;
      const id = await idByTitle(viaAlias, "Alpha");
      assert.deepEqual(await viaAlias.call("track.locate", { path: join(scratch.dir, "lib-alias", "House", "01 Alpha.wav") }), { id }, "the folder as granted");
      assert.deepEqual(await viaAlias.call("track.locate", { path: join(real, "House", "01 Alpha.wav") }), { id }, "and its real path");
    }
    const { watermark } = await scan(plugin, undefined, 50);
    const fresh = scratch.write("lib/House/07 Fresh.wav", wav({ title: "Fresh" }));
    const { id } = await plugin.call("track.locate", { path: fresh });
    assert.equal((await plugin.call("track.get", { id })).title, "Fresh");
    const since = await scan(plugin, watermark, 50);
    assert.deepEqual(since.tracks.map((t) => t.id), [id], "a located file is in the next incremental scan");

    scratch.write("lib/House/notes.txt", "not audio");
    scratch.write("lib/House/.hidden.wav", wav({ title: "Hidden" }));
    scratch.write("elsewhere/Out.wav", wav({ title: "Out" }));
    assert.equal(await failure(plugin.call("track.locate", { path: join(real, "House", "missing.wav") })), "not_found");
    assert.equal(await failure(plugin.call("track.locate", { path: join(real, "House", "notes.txt") })), "not_found");
    assert.equal(await failure(plugin.call("track.locate", { path: join(real, "House", ".hidden.wav") })), "not_found");
    assert.equal(await failure(plugin.call("track.locate", { path: join(real, "House") })), "not_found", "a folder is not a track");
    assert.equal(await failure(plugin.call("track.locate", { path: join(scratch.dir, "elsewhere", "Out.wav") })), "permission_denied");
    assert.equal(await failure(plugin.call("track.locate", { path: join(root, "..", "elsewhere", "Out.wav") })), "permission_denied");
    rmSync(fresh);
  });

  test("track.locate answers the walked id for a path through a linked folder or in another letter case, and adds no track", async (t) => {
    const song = scratch.write("linked/Set/Artist - Song.wav", wav({ title: "Linked Song" }));
    scratch.write("linked/.stash/Kept.wav", wav({ title: "Kept" }));
    // "0 Link" sorts before "Set", so a walk in name order would reach the file through the link first.
    if (!scratch.link("linked/Set", "linked/0 Link", "dir") || !scratch.link("linked/Set", "linked/Zed", "dir") || !scratch.link("linked/.stash", "linked/Shown", "dir")) {
      t.skip("the platform refuses symbolic links");
      return;
    }
    const root = join(scratch.dir, "linked");
    const real = realpathSync(root);
    const { plugin } = await plugins.start([root], { data: dataDir() });
    const full = await scan(plugin, undefined, 50);
    const [rootId] = (full.tracks[0] as Track).id.split("/");
    const walked = `${rootId}/Set/Artist - Song.wav`;
    assert.deepEqual(full.tracks.map((t) => t.id).sort(), [walked, `${rootId}/Shown/Kept.wav`].sort(), "the real folder is walked, a hidden one only through its link");
    const announced = changesOf(plugin).length;

    for (const via of ["0 Link", "Zed", "Set"]) {
      assert.deepEqual(await plugin.call("track.locate", { path: join(root, via, "Artist - Song.wav") }), { id: walked }, via);
    }
    assert.deepEqual(await plugin.call("track.locate", { path: join(real, "Shown", "Kept.wav") }), { id: `${rootId}/Shown/Kept.wav` }, "a file held only through a link keeps that id");
    assert.equal(await failure(plugin.call("track.locate", { path: join(real, ".stash", "Kept.wav") })), "not_found", "its hidden path is not a second track");
    const otherCase = join(real, "set", "artist - song.wav");
    if (existsSync(otherCase)) {
      assert.deepEqual(await plugin.call("track.locate", { path: otherCase }), { id: walked }, "case as the file system resolves it");
    } else {
      assert.equal(await failure(plugin.call("track.locate", { path: otherCase })), "not_found", "a case-sensitive file system holds no such file");
    }
    assert.ok(existsSync(song));

    const since = await scan(plugin, full.watermark, 50);
    assert.deepEqual(since.tracks, [], "locating added no track");
    assert.deepEqual(since.removed, []);
    await new Promise((done) => setTimeout(done, 600));
    assert.equal(changesOf(plugin).length, announced, "and announced none");
  });

  test("a watermark is saved before it is handed out, so a killed plugin never reuses its sequence numbers", async () => {
    const data = dataDir();
    const meta = (title: string) => ({ title, artist: "Fictional One" });
    const now = new Date();
    const first = (await IndexStore.open(data)).store;
    const root = first.addRoot("r", "/music", "/music");
    first.put(root, "a.wav", "1-1", 1, meta("A"), now);
    first.put(root, "b.wav", "1-1", 1, meta("B"), now);
    await first.save();
    first.put(root, "c.wav", "1-1", 1, meta("C"), now);
    first.remove(root, "b.wav");
    const host = await first.scan(undefined, undefined, 500);
    assert.ok(host.watermark);
    // Killed here: no save after the scan.

    const { store: second, recovered } = await IndexStore.open(data);
    assert.equal(recovered, false);
    const again = second.roots.get("r") as RootRecord;
    assert.equal(second.put(again, "a.wav", "2-2", 2, meta("A, edited"), now), "changed");
    second.put(again, "d.wav", "1-1", 1, meta("D"), now);
    second.remove(again, "c.wav");
    const since = await second.scan(undefined, host.watermark, 500);
    assert.equal(since.reset, undefined);
    assert.deepEqual(since.tracks.map((t) => t.title).sort(), ["A, edited", "D"]);
    assert.deepEqual(since.removed, ["r/c.wav"]);
  });

  test("a version 1 index keeps its tracks but reads every file's tags again, so its placeholder artists are replaced", async () => {
    const data = dataDir();
    const v1 = { version: 1, epoch: "0a0b", seq: 3, horizon: 0, roots: [{ id: "r", given: "/music", real: "/music", files: [["a.wav", "7-7", 7, "2025-01-02T03:04:05.000Z", 3, { title: "a", artist: "Unknown artist" }]] }], tombstones: [] };
    writeFileSync(join(data, "index.json"), JSON.stringify(v1));
    const { store, recovered } = await IndexStore.open(data);
    assert.equal(recovered, false);
    assert.equal(store.watermark, "0a0b.3", "same index, so the host's watermark still holds");
    const root = store.roots.get("r") as RootRecord;
    assert.equal(store.put(root, "a.wav", "7-7", 7, { title: "a", artist: "" }, new Date()), "changed", "the unchanged file is read again");
    assert.deepEqual(store.track(root, "a.wav"), { id: "r/a.wav", title: "a", artist: "", dateAdded: "2025-01-02T03:04:05.000Z", fileSize: 7, contentChangeToken: "7-7" });
    const since = await store.scan(undefined, "0a0b.3", 10);
    assert.deepEqual([since.reset, since.tracks.map((t) => t.artist)], [undefined, [""]]);
    assert.equal(JSON.parse(readFileSync(join(data, "index.json"), "utf8")).version, 2, "and it is saved as version 2");
  });

  test("a scan whose watermark cannot be saved fails as unavailable instead of handing it out", async () => {
    const data = dataDir();
    const { store } = await IndexStore.open(data);
    store.put(store.addRoot("r", "/music", "/music"), "a.wav", "1-1", 1, { title: "A", artist: "Fictional One" }, new Date());
    mkdirSync(join(data, "index.json.tmp"));
    assert.equal(await failure(store.scan(undefined, undefined, 10)), "unavailable");
    rmSync(join(data, "index.json.tmp"), { recursive: true });
    assert.equal((await store.scan(undefined, undefined, 10)).tracks.length, 1, "and the next scan saves and answers");
  });

  test("more than 1000 changes at once are announced bare, so the host rescans", async () => {
    scratch.write("bulk/Seed.wav", wav({ title: "Seed" }));
    const { plugin } = await plugins.start([join(scratch.dir, "bulk")]);
    const seen = changesOf(plugin).length;
    for (let i = 0; i < 1001; i++) scratch.write(`bulk/Many/${i}.wav`, "generated, not audio");
    await waitFor("library.changed", () => changesOf(plugin).slice(seen).some((c) => Object.keys(c).length === 0), 20_000);
    await waitFor("all 1002 tracks", async () => (await plugin.call("library.search", { query: "wav", limit: 500 })).next !== undefined && (await plugin.call("library.search", { query: "wav", limit: 500, cursor: "1000" })).tracks.length === 2);
  });
});
