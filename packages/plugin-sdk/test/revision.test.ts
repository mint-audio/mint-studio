import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { API_REVISION, artworkResult, MAX_ARTWORK_BYTES, PluginError, resolveInRoots } from "../src/index.ts";
import type { Handlers, Host, IndexedTrack } from "../src/index.ts";
import { harness } from "../src/testing.ts";

const rich: IndexedTrack = { id: "t1", title: "Tone", artist: "Generator", genre: "Test tones", year: 2026, sampleRate: 48000, artworkEmbedded: true, contentChangeToken: "1-2048" };
const plain = { id: "t1", title: "Tone", artist: "Generator" };

/** A revision 1 plugin: every capability, rich tracks, and id lists in its change notifications. */
const plugin = (own?: number) => (host: Host): Handlers => ({
  initialize: () => ({ capabilities: ["browse", "search", "metadata", "index", "locate"], ...(own === undefined ? {} : { apiRevision: own }) }),
  "track.get": () => {
    host.libraryChanged({ node: "n", added: ["t1"] });
    return rich;
  },
  "library.search": () => ({ tracks: [rich] }),
  "library.list": () => ({ nodes: [{ id: "t1", kind: "track", title: "Tone", track: rich }, { id: "f", kind: "folder", title: "Folder" }] }),
  "library.scan": ({ cursor, limit }) => (limit === 1 && !cursor ? { tracks: [rich], next: "c-1" } : { tracks: limit === 1 ? [] : [rich], watermark: "w-1" }),
});

test("a host at revision 1 gets revision 1", async () => {
  const h = harness(plugin());
  try {
    assert.equal(API_REVISION, 1);
    assert.deepEqual(await h.initialize(), { capabilities: ["browse", "search", "metadata", "index", "locate"], apiRevision: 1 });
    assert.equal(h.apiRevision, 1);
    assert.deepEqual(await h.call("track.get", { id: "t1" }), rich);
    assert.deepEqual(await h.call("library.scan", { limit: 10 }), { tracks: [rich], watermark: "w-1" });
    assert.deepEqual(await h.call("library.scan", { limit: 1 }), { tracks: [rich], next: "c-1" }, "a page before the last carries its cursor");
    assert.deepEqual(await h.call("library.scan", { cursor: "c-1", limit: 1 }), { tracks: [], watermark: "w-1" });
    assert.deepEqual(h.notifications, [{ method: "library.changed", params: { node: "n", added: ["t1"] } }]);
  } finally {
    await h.close();
  }
});

test("an old host (no apiRevision) gets only what revision 0 defines", async () => {
  const h = harness(plugin());
  try {
    assert.deepEqual(await h.initialize({ apiRevision: null }), { capabilities: ["browse", "search", "metadata"] }, "no apiRevision field and no index or locate");
    assert.deepEqual(await h.call("track.get", { id: "t1" }), plain);
    assert.deepEqual(await h.call("library.search", { query: "tone", limit: 5 }), { tracks: [plain] });
    assert.deepEqual(await h.call("library.list", { limit: 5 }), { nodes: [{ id: "t1", kind: "track", title: "Tone", track: plain }, { id: "f", kind: "folder", title: "Folder" }] });
    await assert.rejects(h.call("library.scan", { limit: 5 }), (e: PluginError) => e.code === "unsupported");
    assert.deepEqual(h.notifications, [{ method: "library.changed", params: { node: "n" } }], "id lists are left out");
  } finally {
    await h.close();
  }
});

test("a plugin at revision 0 answers 0 to a newer host and behaves as revision 0", async () => {
  const h = harness(plugin(0));
  try {
    assert.deepEqual(await h.initialize(), { capabilities: ["browse", "search", "metadata"], apiRevision: 0 });
    assert.equal(h.apiRevision, 0);
    assert.deepEqual(await h.call("track.get", { id: "t1" }), plain);
  } finally {
    await h.close();
  }
});

test("a host at a later revision gets the SDK's", async () => {
  const h = harness(plugin());
  try {
    assert.equal((await h.initialize({ apiRevision: 7 })).apiRevision, API_REVISION);
  } finally {
    await h.close();
  }
});

test("artworkResult answers JPEG, PNG and WebP covers and not_found for anything else or too large", () => {
  const png = Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2]);
  assert.deepEqual(artworkResult(png), { mime: "image/png", data: Buffer.from(png).toString("base64") });
  assert.equal(artworkResult(Uint8Array.from([0xff, 0xd8, 0xff, 0xe0])).mime, "image/jpeg");
  assert.equal(artworkResult(Buffer.from("RIFF\0\0\0\0WEBPVP8 ")).mime, "image/webp");
  assert.throws(() => artworkResult(Buffer.from("GIF89a")), (e: PluginError) => e.code === "not_found");
  const huge = new Uint8Array(MAX_ARTWORK_BYTES + 1);
  huge.set(png);
  assert.throws(() => artworkResult(huge), (e: PluginError) => e.code === "not_found");
});

test("resolveInRoots keeps to the granted roots and does not follow links out of them", async () => {
  const scratch = mkdtempSync(path.join(tmpdir(), "plugin-sdk-"));
  try {
    const music = path.join(scratch, "music");
    const elsewhere = path.join(scratch, "elsewhere");
    mkdirSync(path.join(music, "House"), { recursive: true });
    mkdirSync(elsewhere);
    writeFileSync(path.join(music, "House", "Night Drive.wav"), "RIFF");
    writeFileSync(path.join(elsewhere, "Pulse.wav"), "RIFF");
    symlinkSync(elsewhere, path.join(music, "link"), "junction");

    const found = await resolveInRoots([music], path.join(music, "House", "Night Drive.wav"));
    assert.deepEqual({ root: found.root, relative: found.relative }, { root: music, relative: "House/Night Drive.wav" });
    const code = (file: string) => resolveInRoots([music], file).then(() => "ok", (e: PluginError) => e.code);
    assert.equal(await code(path.join(music, "House", "Missing.wav")), "not_found");
    assert.equal(await code(path.join(elsewhere, "Pulse.wav")), "permission_denied");
    assert.equal(await code(path.join(music, "..", "elsewhere", "Pulse.wav")), "permission_denied");
    assert.equal(await code(path.join(music, "link", "Pulse.wav")), "permission_denied");
    assert.equal(await code("relative/Pulse.wav"), "invalid_params");
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
