import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { realpathSync, rmSync } from "node:fs";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import type { Track, TreeNode } from "@mint-studio/plugin-sdk";
import { readManifest } from "@mint-studio/plugin-test-host";
import type { RunningPlugin } from "@mint-studio/plugin-test-host";
import { changesOf, failure, launcher, scratchDir, waitFor, wav } from "./fixture.ts";
import type { Scratch } from "./fixture.ts";

const pluginDir = dirname(dirname(fileURLToPath(import.meta.url)));

const scratch: Scratch = scratchDir();
const plugins = launcher();
const start = (folders: string[], readable = folders.length) => plugins.start(folders, { readable });
const changes = (plugin: RunningPlugin) => changesOf(plugin).length;
const core = ({ title, artist, album, durationSec }: Track) => ({ title, artist, ...(album ? { album } : {}), ...(durationSec ? { durationSec } : {}) });
const tracksIn = (nodes: TreeNode[]) => nodes.filter((n) => n.kind === "track").map((n) => n.track as Track);

after(() => {
  plugins.stopAll();
  scratch.remove();
});

describe("local files plugin", () => {
  let music: string;
  let outside: string;
  let linked: { dir: boolean; file: boolean };

  before(() => {
    scratch.write("music/Artist One/Album/01 Alpha.wav", wav({ title: "Alpha Tone", artist: "Artist One", album: "First Album" }));
    scratch.write("music/Artist One/Album/02 beta.mp3", "not really an mp3");
    scratch.write("music/Singles/Dj Fictional - Gamma.wav", wav());
    scratch.write("music/Singles/10 ten.wav", wav({ title: "Ten" }));
    scratch.write("music/Singles/2 two.wav", wav({ title: "Two" }));
    scratch.write("music/notes.txt", "not audio");
    scratch.write("music/.hidden.wav", wav({ title: "Hidden" }));
    scratch.write("outside/secret.wav", wav({ title: "Secret Outside", artist: "Elsewhere" }));
    music = realpathSync(`${scratch.dir}/music`);
    outside = realpathSync(`${scratch.dir}/outside`);
    linked = { dir: scratch.link("outside", "music/escape-dir", "dir"), file: scratch.link("outside/secret.wav", "music/escape-file.wav", "file") };
  });

  test("its manifest satisfies the schema and the plugin offers exactly what it declares", async () => {
    const manifest = readManifest(pluginDir) as { source: { capabilities: string[] } };
    const { capabilities } = await start([music]);
    assert.deepEqual(capabilities, manifest.source.capabilities);
  });

  test("browses granted folders into folders and tracks with tags, falling back to file names", async () => {
    const { plugin } = await start([music]);
    assert.deepEqual(await plugin.call("auth.state", {}), { state: "signed-in" });

    const root = await plugin.call("library.list", { limit: 50 });
    assert.equal(root.nodes.length, 1);
    const rootNode = root.nodes[0] as TreeNode;
    assert.equal(rootNode.kind, "folder");
    assert.equal(rootNode.title, "music");

    const top = await plugin.call("library.list", { node: rootNode.id, limit: 50 });
    assert.deepEqual(top.nodes.map((n) => `${n.kind}:${n.title}`), ["folder:Artist One", "folder:Singles"]);

    const [artist] = top.nodes as [TreeNode, TreeNode];
    const album = (await plugin.call("library.list", { node: artist.id, limit: 50 })).nodes[0] as TreeNode;
    const albumTracks = tracksIn((await plugin.call("library.list", { node: album.id, limit: 50 })).nodes);
    assert.equal(albumTracks.length, 2);
    assert.deepEqual(core(albumTracks[0] as Track), { title: "Alpha Tone", artist: "Artist One", album: "First Album", durationSec: 1 });
    assert.deepEqual(core(albumTracks[1] as Track), { title: "02 beta", artist: "" }, "no placeholder when neither tags nor name say");

    const singles = tracksIn((await plugin.call("library.list", { node: (top.nodes[1] as TreeNode).id, limit: 50 })).nodes);
    assert.deepEqual(singles.map((t) => t.title), ["Two", "Ten", "Gamma"], "natural order; files without tags use their name");
    assert.equal(singles[2]?.artist, "Dj Fictional");
  });

  test("pages through a folder with cursors", async () => {
    const { plugin } = await start([music]);
    const rootId = ((await plugin.call("library.list", { limit: 1 })).nodes[0] as TreeNode).id;
    const seen: string[] = [];
    let cursor: string | undefined;
    do {
      const page = await plugin.call("library.list", { node: `${rootId}/Singles`, limit: 1, ...(cursor ? { cursor } : {}) });
      assert.ok(page.nodes.length <= 1);
      seen.push(...page.nodes.map((n) => n.title));
      cursor = page.next;
    } while (cursor);
    assert.deepEqual(seen, ["Two", "Ten", "Gamma"]);
    assert.equal(await failure(plugin.call("library.list", { node: rootId, cursor: "abc", limit: 5 })), "invalid_params");
  });

  test("searches the index by path and tags, follows the disk through the watcher, and an empty result is not an error", async () => {
    const { plugin } = await start([music]);
    const titles = async (query: string) => (await plugin.call("library.search", { query, limit: 50 })).tracks.map((t) => t.title).sort();
    assert.deepEqual(await titles("alpha"), ["Alpha Tone"]);
    assert.deepEqual(await titles("first album"), ["Alpha Tone"], "album tag");
    assert.deepEqual(await titles("fictional gamma"), ["Gamma"], "every word must match, in any field");
    assert.deepEqual(await titles("singles"), ["Gamma", "Ten", "Two"], "folder names are part of the path");
    assert.deepEqual(await titles("nothing like this"), []);
    assert.deepEqual(await titles("hidden"), [], "hidden files are skipped");
    assert.deepEqual(await titles("secret"), [], "files outside the granted folder are never found");

    const seen = changes(plugin);
    const late = scratch.write("music/Singles/Delta Late.wav", wav({ title: "Delta Late" }));
    await waitFor("library.changed", () => changes(plugin) > seen);
    assert.deepEqual(await titles("delta"), ["Delta Late"], "a file added after start shows up once the watcher reports it");
    const [delta] = (await plugin.call("library.search", { query: "delta", limit: 5 })).tracks as [Track];
    assert.deepEqual(changesOf(plugin).at(-1), { added: [delta.id] });

    const first = await plugin.call("library.search", { query: "wav", limit: 2 });
    assert.equal(first.tracks.length, 2);
    assert.ok(first.next);
    const second = await plugin.call("library.search", { query: "wav", limit: 50, cursor: first.next as string });
    assert.equal(first.tracks.length + second.tracks.length, 5);
    assert.equal(second.next, undefined);

    const before = changes(plugin);
    rmSync(late);
    await waitFor("library.changed", () => changes(plugin) > before);
    assert.deepEqual(await titles("delta"), [], "a deleted file leaves the index");
    assert.deepEqual(changesOf(plugin).at(-1), { removed: [delta.id] });
  });

  test("track.get returns the same track browse showed, and track.resolve returns its file", async () => {
    const { plugin } = await start([music]);
    const [alpha] = (await plugin.call("library.search", { query: "alpha", limit: 5 })).tracks as [Track];
    assert.deepEqual(await plugin.call("track.get", { id: alpha.id }), alpha);
    const resolved = await plugin.call("track.resolve", { id: alpha.id, quality: "original" });
    assert.deepEqual(resolved, { kind: "file", path: join(music, "Artist One", "Album", "01 Alpha.wav"), format: "wav" });
    const [rootId] = alpha.id.split("/");
    assert.equal(await failure(plugin.call("track.resolve", { id: `${rootId}/Singles` })), "not_found", "a folder is not a track");
    assert.equal(await failure(plugin.call("track.get", { id: `${rootId}/Singles/missing.wav` })), "not_found");
    assert.equal(await failure(plugin.call("track.get", { id: `${rootId}/notes.txt` })), "not_found", "not audio");
  });

  test("never reads outside the granted folders: dot-dot, absolute paths, symlinks and junctions", async () => {
    const { plugin } = await start([music]);
    const rootId = ((await plugin.call("library.list", { limit: 1 })).nodes[0] as TreeNode).id;
    for (const id of [`${rootId}/../outside/secret.wav`, `${rootId}/Singles/../../outside/secret.wav`, `${rootId}/..`, `${rootId}//Singles`, `${rootId}/Singles/./x.wav`, `${rootId}/..\\outside\\secret.wav`, `${rootId}/C:\\Windows\\win.ini`]) {
      for (const method of ["track.get", "track.resolve"] as const) {
        const code = await failure(plugin.call(method, { id }));
        assert.ok(code === "permission_denied" || code === "not_found", `${method} ${id} -> ${code}`);
      }
      assert.ok(["permission_denied", "not_found"].includes(await failure(plugin.call("library.list", { node: id, limit: 5 }))));
    }
    assert.equal(await failure(plugin.call("track.get", { id: outside })), "not_found", "a bare path is not a node id");
    assert.equal(await failure(plugin.call("track.resolve", { id: `${rootId}/../outside/secret.wav` })), "permission_denied");

    const listed = (await plugin.call("library.list", { node: rootId, limit: 50 })).nodes.map((n) => n.title);
    assert.ok(!listed.includes("escape-dir") && !listed.includes("escape-file.wav"), `escaping links are not listed: ${listed}`);
    if (linked.dir) assert.equal(await failure(plugin.call("library.list", { node: `${rootId}/escape-dir`, limit: 5 })), "permission_denied");
    if (linked.file) assert.equal(await failure(plugin.call("track.resolve", { id: `${rootId}/escape-file.wav` })), "permission_denied");
    assert.ok(linked.dir || linked.file || process.platform === "win32", "symlinks must be creatable off Windows");
  });

  test("without folders it asks for one; an unreadable folder is an error, not an empty library", async () => {
    const none = (await start([])).plugin;
    assert.deepEqual(await none.call("auth.state", {}), { state: "signed-out" });
    assert.equal(await failure(none.call("library.list", { limit: 5 })), "unauthenticated");
    assert.equal(await failure(none.call("library.search", { query: "x", limit: 5 })), "unauthenticated");

    const gone = (await start([`${scratch.dir}/missing`], 0)).plugin;
    assert.equal(await failure(gone.call("library.list", { limit: 5 })), "unavailable");
    assert.deepEqual(gone.notifications.at(-1)?.method, "status");
    assert.equal((gone.notifications.at(-1)?.params as { state: string }).state, "degraded");
  });

  test("folders.changed replaces the granted folders of a running plugin; shutdown exits cleanly", async () => {
    const { plugin } = await start([]);
    plugin.notify("folders.changed", { folders: [music] });
    assert.deepEqual(await plugin.call("auth.state", {}), { state: "signed-in" });
    assert.equal((await plugin.call("library.list", { limit: 5 })).nodes.length, 1);
    assert.deepEqual(plugin.notifications.at(-1), { method: "status", params: { state: "ready" } });

    plugin.notify("folders.changed", { folders: [] });
    assert.deepEqual(await plugin.call("auth.state", {}), { state: "signed-out" });
    assert.equal(await failure(plugin.call("library.list", { limit: 5 })), "unauthenticated");

    plugin.notify("folders.changed", { folders: [`${scratch.dir}/missing`] });
    assert.equal(await failure(plugin.call("library.list", { limit: 5 })), "unavailable");
    assert.equal((plugin.notifications.at(-1)?.params as { state: string }).state, "degraded");
    assert.equal(await plugin.shutdown(), 0);
  });

  test("a folder that is removed is no longer readable, even by a node id taken while it was granted", async () => {
    const { plugin } = await start([music]);
    const [root] = (await plugin.call("library.list", { limit: 5 })).nodes;
    assert.ok(root);
    plugin.notify("folders.changed", { folders: [] });
    await plugin.call("auth.state", {});
    assert.equal(await failure(plugin.call("library.list", { node: root.id, limit: 5 })), "unauthenticated");
  });
});
