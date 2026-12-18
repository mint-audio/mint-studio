import assert from "node:assert/strict";
import { dirname } from "node:path";
import { after, before, beforeEach, describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import { PluginError } from "@mint-studio/plugin-sdk";
import type { Track, TreeNode } from "@mint-studio/plugin-sdk";
import { initialize, readManifest, startPlugin } from "@mint-studio/plugin-test-host";
import type { RunningPlugin } from "@mint-studio/plugin-test-host";
import { SimulatedHost } from "./host-sim.ts";
import { AUDIO, AUDIO_TYPE, startMockMint } from "./mock-mint.ts";
import type { MockMint } from "./mock-mint.ts";

const pluginDir = dirname(dirname(fileURLToPath(import.meta.url)));
const TRACK_A = "aaaaaaaa-0000-4000-8000-000000000001";
const TRACK_B = "aaaaaaaa-0000-4000-8000-000000000002";
const TRACK_C = "aaaaaaaa-0000-4000-8000-000000000003";
const TRACK_D = "aaaaaaaa-0000-4000-8000-000000000004";
const TRACK_E = "aaaaaaaa-0000-4000-8000-000000000005";
const PLAYLIST_1 = "bbbbbbbb-0000-4000-8000-000000000001";
const PLAYLIST_2 = "bbbbbbbb-0000-4000-8000-000000000002";
const FOLDER = "cccccccc-0000-4000-8000-000000000001";

const failure = async (promise: Promise<unknown>) => {
  try {
    await promise;
  } catch (error) {
    assert.ok(error instanceof PluginError, String(error));
    return error;
  }
  return assert.fail("expected an error");
};
const trackIds = (nodes: TreeNode[]) => nodes.map((n) => n.track?.id);

describe("mint source plugin against a Mint without the audio endpoint", () => {
  let mint: MockMint;
  let host: SimulatedHost;
  let plugin: RunningPlugin;

  /** Starts the plugin for a revision 0 host unless `apiRevision` says otherwise. */
  const start = async (serverUrl: string, signedIn = false, apiRevision?: number) => {
    plugin?.kill();
    host = new SimulatedHost(serverUrl);
    if (signedIn) await host.signIn();
    plugin = startPlugin({ dir: pluginDir, fetch: host.fetch });
    const { capabilities } = await initialize(plugin, { settings: { serverUrl }, ...(apiRevision === undefined ? {} : { apiRevision }) });
    return capabilities;
  };

  before(async () => {
    mint = await startMockMint();
  });
  beforeEach(async () => {
    await start(mint.url);
    await host.signIn();
    mint.requests.length = 0;
  });
  after(async () => {
    plugin.kill();
    await mint.close();
  });

  test("its manifest satisfies the schema; without the audio endpoint it is browse-only and says why", async () => {
    const manifest = readManifest(pluginDir) as { source: { capabilities: string[] } };
    assert.deepEqual(manifest.source.capabilities, ["browse", "search", "metadata", "resolve", "likes.read"]);

    const signedOut = await start(mint.url);
    assert.deepEqual(signedOut, manifest.source.capabilities, "signed out, the server cannot be asked, so the manifest list stands");
    await host.signIn();
    assert.equal((await failure(plugin.call("track.resolve", { id: TRACK_A }))).code, "unsupported");
    assert.equal((plugin.notifications.at(-1)?.params as { state: string; message: string }).state, "degraded");
    assert.match((plugin.notifications.at(-1)?.params as { message: string }).message, /browse your library but not load songs/);

    const signedIn = await start(mint.url, true);
    assert.deepEqual(signedIn, ["browse", "search", "metadata", "likes.read"]);
    assert.equal((plugin.notifications.at(-1)?.params as { state: string }).state, "degraded");
    assert.equal((await failure(plugin.call("track.resolve", { id: TRACK_A }))).code, "unsupported");
  });

  test("auth.state tells signed-in, signed-out and expired apart, and a dead server is an error", async () => {
    assert.deepEqual(await plugin.call("auth.state", {}), { state: "signed-in", account: { id: "dddddddd-0000-4000-8000-000000000001", name: "Fictional Member" } });
    host.signOut();
    assert.deepEqual(await plugin.call("auth.state", {}), { state: "signed-out" });
    plugin.notify("auth.changed", { state: "expired" });
    assert.deepEqual(await plugin.call("auth.state", {}), { state: "expired" });

    const gone = await startMockMint();
    await start(gone.url, true);
    await gone.close();
    assert.equal((await failure(plugin.call("auth.state", {}))).code, "unavailable");
  });

  test("the root offers liked songs, playlists and all songs without a request", async () => {
    const { nodes } = await plugin.call("library.list", { limit: 50 });
    assert.deepEqual(nodes.map((n) => `${n.kind}:${n.id}:${n.title}`), ["playlist:likes:Liked Songs", "folder:playlists:Playlists", "folder:library:All songs"]);
    assert.deepEqual(mint.requests, []);
  });

  test("liked songs map Mint's track fields and page with cursors of any size", async () => {
    const all = await plugin.call("library.list", { node: "likes", limit: 50 });
    assert.deepEqual(trackIds(all.nodes), [TRACK_C, TRACK_A], "a request returns at most one Mint page of 100");
    assert.deepEqual(all.nodes[0], {
      id: TRACK_C,
      kind: "track",
      title: "Quiet Signal",
      track: { id: TRACK_C, title: "Quiet Signal", artist: "Imaginary Band", album: "Silence Sessions", durationSec: 243, artwork: `${mint.url}/api/artwork/${TRACK_C}` },
    });
    assert.deepEqual(all.next, "1.0");
    const last = await plugin.call("library.list", { node: "likes", cursor: "1.0", limit: 50 });
    assert.deepEqual(last.nodes[0]?.track, { id: TRACK_D, title: "No Cover Song", artist: "Imaginary Band" }, "no album, duration or picture when Mint has none");
    assert.equal(last.next, undefined);
    assert.deepEqual(mint.requests, ["/api/v1/me/likes?page=0", "/api/v1/me/likes?page=1"]);

    const seen: (string | undefined)[] = [];
    let cursor: string | undefined;
    do {
      const page = await plugin.call("library.list", { node: "likes", limit: 1, ...(cursor ? { cursor } : {}) });
      assert.equal(page.nodes.length, 1);
      seen.push(...trackIds(page.nodes));
      cursor = page.next;
    } while (cursor);
    assert.deepEqual(seen, [TRACK_C, TRACK_A, TRACK_D]);
    assert.equal((await failure(plugin.call("library.list", { node: "likes", cursor: "next", limit: 1 }))).code, "invalid_params");
  });

  test("playlists and their folders browse as a tree; a playlist continues across Mint pages", async () => {
    const top = await plugin.call("library.list", { node: "playlists", limit: 50 });
    assert.deepEqual(top.nodes.map((n) => `${n.kind}:${n.id}:${n.title}`), [`folder:folder:${FOLDER}:Sets`, `playlist:playlist:${PLAYLIST_1}:Warm-up set`]);
    const inFolder = await plugin.call("library.list", { node: `folder:${FOLDER}`, limit: 50 });
    assert.deepEqual(inFolder.nodes.map((n) => `${n.kind}:${n.title}`), ["playlist:Peak hour"]);
    assert.deepEqual(trackIds((await plugin.call("library.list", { node: `playlist:${PLAYLIST_2}`, limit: 50 })).nodes), [TRACK_E]);

    const first = await plugin.call("library.list", { node: `playlist:${PLAYLIST_1}`, limit: 50 });
    assert.deepEqual(trackIds(first.nodes), [TRACK_A, TRACK_B]);
    assert.equal(first.nodes[1]?.track?.explicit, true);
    assert.equal(first.next, "1.0");
    const second = await plugin.call("library.list", { node: `playlist:${PLAYLIST_1}`, cursor: first.next as string, limit: 50 });
    assert.deepEqual(trackIds(second.nodes), [TRACK_C]);
    assert.equal(second.next, undefined);

    assert.equal((await failure(plugin.call("library.list", { node: "nonsense", limit: 5 }))).code, "not_found");
    assert.equal((await failure(plugin.call("library.list", { node: "playlist:../me", limit: 5 }))).code, "not_found");
    assert.equal((await failure(plugin.call("library.list", { node: `playlist:${FOLDER}`, limit: 5 }))).code, "not_found", "Mint does not know that playlist");
  });

  test("search and all songs page through the library; no match is an empty list, not an error", async () => {
    const tone = await plugin.call("library.search", { query: "Tone", limit: 50 });
    assert.deepEqual(tone.tracks.map((t) => t.title), ["Test Tone A", "Test Tone B"]);
    assert.equal(tone.next, undefined);
    assert.deepEqual(await plugin.call("library.search", { query: "zzz nothing", limit: 50 }), { tracks: [] });

    const library = await plugin.call("library.list", { node: "library", limit: 50 });
    assert.deepEqual(trackIds(library.nodes), [TRACK_A, TRACK_B, TRACK_C]);
    assert.deepEqual(trackIds((await plugin.call("library.list", { node: "library", cursor: library.next as string, limit: 50 })).nodes), [TRACK_D, TRACK_E]);
    assert.ok(mint.requests.includes("/api/v1/search?query=Tone&page=0"));
    assert.ok(mint.requests.includes("/api/v1/search?query=&page=0"));
  });

  test("a revision 1 host also gets the release year and Mint's update stamp as the change token", async () => {
    await start(mint.url, true, 1);
    const liked = await plugin.call("library.list", { node: "likes", limit: 50 });
    assert.deepEqual(liked.nodes[0]?.track, {
      id: TRACK_C,
      title: "Quiet Signal",
      artist: "Imaginary Band",
      album: "Silence Sessions",
      durationSec: 243,
      artwork: `${mint.url}/api/artwork/${TRACK_C}`,
      year: 2024,
      contentChangeToken: "2026-01-02T03:04:05Z",
    });
    const last = await plugin.call("library.list", { node: "likes", cursor: "1.0", limit: 50 });
    assert.deepEqual(last.nodes[0]?.track, { id: TRACK_D, title: "No Cover Song", artist: "Imaginary Band", contentChangeToken: "2026-01-02T03:04:05Z" }, "no year when Mint has none");
    assert.equal((await plugin.call("track.get", { id: TRACK_C })).year, 2024, "track.get answers the same track");
    assert.equal((await failure(plugin.call("library.scan", { limit: 10 }))).code, "unsupported", "Mint offers no index");
  });

  test("track.get answers from what browse showed, else asks Mint for the track", async () => {
    const [shown] = (await plugin.call("library.search", { query: "tone", limit: 1 })).tracks as [Track];
    mint.requests.length = 0;
    assert.deepEqual(await plugin.call("track.get", { id: shown.id }), shown);
    assert.deepEqual(mint.requests, []);

    assert.deepEqual(await plugin.call("track.get", { id: TRACK_E }), { id: TRACK_E, title: "Last Light", artist: "Made-up Duo", album: "Nowhere", durationSec: 177, artwork: `${mint.url}/api/artwork/${TRACK_E}` });
    assert.deepEqual(mint.requests, [`/api/v1/tracks?ids=${TRACK_E}`]);
    assert.equal((await failure(plugin.call("track.get", { id: "aaaaaaaa-0000-4000-8000-0000000000ff" }))).code, "not_found");
    assert.equal((await failure(plugin.call("track.get", { id: "1,2" }))).code, "not_found");
    assert.equal(mint.requests.length, 2, "an id that is not a UUID is not sent to Mint");
  });

  test("failures keep their meaning: server errors, rate limits and refused scopes are not empty libraries", async () => {
    mint.failNext({ status: 500 });
    assert.equal((await failure(plugin.call("library.list", { node: "likes", limit: 5 }))).code, "unavailable");
    mint.failNext({ status: 429, headers: { "retry-after": "7" } });
    const limited = await failure(plugin.call("library.search", { query: "tone", limit: 5 }));
    assert.deepEqual([limited.code, limited.retryAfterSec], ["rate_limited", 7]);
    mint.failNext({ status: 403, body: JSON.stringify({ error: { status: 403, code: "forbidden", message: "Needs library.read." } }) });
    const forbidden = await failure(plugin.call("library.list", { node: "likes", limit: 5 }));
    assert.deepEqual([forbidden.code, forbidden.message], ["permission_denied", "Needs library.read."]);
    mint.failNext({ status: 200, body: "<html>not json</html>" });
    assert.equal((await failure(plugin.call("library.list", { node: "likes", limit: 5 }))).code, "unavailable");
    mint.failNext({ status: 200, body: JSON.stringify({ tracks: "nope" }) });
    assert.equal((await failure(plugin.call("library.list", { node: "likes", limit: 5 }))).code, "unavailable");
  });

  test("signed out browsing is unauthenticated; an expired access token is refreshed by the host without the plugin noticing", async () => {
    mint.expireAccessTokens();
    assert.equal((await plugin.call("library.list", { node: "likes", limit: 5 })).nodes.length, 2);
    host.signOut();
    assert.equal((await failure(plugin.call("library.list", { node: "likes", limit: 5 }))).code, "unauthenticated");
  });

  test("credentials never reach the plugin: every request asks for host-bearer and sets no Authorization", async () => {
    await plugin.call("library.list", { node: "likes", limit: 5 });
    await plugin.call("track.get", { id: TRACK_E });
    await plugin.call("auth.state", {});
    assert.ok(plugin.fetches.length >= 3);
    for (const fetch of plugin.fetches) {
      assert.equal(fetch.auth, "host-bearer");
      assert.ok(fetch.url.startsWith(`${mint.url}/api/v1/`), fetch.url);
      assert.ok(!Object.keys(fetch.headers ?? {}).some((h) => /authorization|cookie/i.test(h)));
    }
    assert.ok(host.sentAuthorization.every((value) => value?.startsWith("Bearer mnto_")));
  });

  test("auth.configure switches servers and refuses a bad URL", async () => {
    const other = await startMockMint();
    try {
      await host.signIn();
      assert.equal((await failure(plugin.call("auth.configure", { settings: { serverUrl: "ftp://example.invalid" } }))).code, "invalid_params");
      assert.equal((await failure(plugin.call("auth.configure", { settings: { serverUrl: "not a url" } }))).code, "invalid_params");
      assert.deepEqual(await plugin.call("auth.configure", { settings: { serverUrl: `${other.url}/` } }), {});
      assert.equal((await failure(plugin.call("library.list", { node: "likes", limit: 5 }))).code, "permission_denied", "the host only allows the configured server");
    } finally {
      await other.close();
    }
    assert.equal(await plugin.shutdown(), 0);
  });
});

describe("mint source plugin against a Mint with the audio endpoint", () => {
  let mint: MockMint;
  let host: SimulatedHost;
  let plugin: RunningPlugin;

  const start = async (signedIn: boolean) => {
    plugin?.kill();
    host = new SimulatedHost(mint.url);
    if (signedIn) await host.signIn();
    plugin = startPlugin({ dir: pluginDir, fetch: host.fetch });
    return (await initialize(plugin, { settings: { serverUrl: mint.url } })).capabilities;
  };

  before(async () => {
    mint = await startMockMint({ audio: true });
  });
  beforeEach(() => {
    mint.requests.length = 0;
  });
  after(async () => {
    plugin.kill();
    await mint.close();
  });

  test("advertises resolve and returns a host-bearer URL the host can stream with Range", async () => {
    assert.deepEqual(await start(true), ["browse", "search", "metadata", "resolve", "likes.read"]);
    const resolved = await plugin.call("track.resolve", { id: TRACK_B, quality: "low" });
    assert.deepEqual(resolved, { kind: "url", url: `${mint.url}/api/v1/tracks/${TRACK_B}/audio`, auth: "host-bearer" });

    const part = await host.fetch({ url: resolved.kind === "url" ? resolved.url : "", headers: { range: "bytes=10-19" }, auth: "host-bearer" });
    assert.equal(part.status, 206);
    assert.equal(part.headers["content-range"], `bytes 10-19/${AUDIO.length}`);
    assert.equal(part.headers["content-type"], AUDIO_TYPE);
    assert.equal((await host.fetch({ url: `${mint.url}/api/v1/tracks/${TRACK_B}/audio`, headers: { range: "bytes=9000-" }, auth: "host-bearer" })).status, 416);
    assert.ok(host.sentAuthorization.every((value) => value?.startsWith("Bearer mnto_")));
  });

  test("tests the endpoint once per sign-in, and asks again after the account changes", async () => {
    await start(true);
    const probes = () => mint.requests.filter((r) => r.endsWith("/audio")).length;
    assert.equal(probes(), 1, "initialize probed with a song from the library");
    await plugin.call("track.resolve", { id: TRACK_A });
    await plugin.call("track.resolve", { id: TRACK_C });
    assert.equal(probes(), 1);
    plugin.notify("auth.changed", { state: "signed-in", account: { id: "dddddddd-0000-4000-8000-000000000001", name: "Fictional Member" } });
    await plugin.call("track.resolve", { id: TRACK_C });
    assert.equal(probes(), 2);
  });

  test("signed out, resolve is unauthenticated rather than unsupported; a bad id is not_found", async () => {
    assert.deepEqual(await start(false), ["browse", "search", "metadata", "resolve", "likes.read"]);
    assert.equal((await failure(plugin.call("track.resolve", { id: TRACK_A }))).code, "unauthenticated");
    await start(true);
    assert.equal((await failure(plugin.call("track.resolve", { id: "../me" }))).code, "not_found");
  });

  test("a failing server is an error, not a missing endpoint, and the next try works", async () => {
    await start(true);
    plugin.notify("auth.changed", { state: "signed-in", account: { id: "dddddddd-0000-4000-8000-000000000001", name: "Fictional Member" } });
    mint.failNext({ status: 500 });
    assert.equal((await failure(plugin.call("track.resolve", { id: TRACK_A }))).code, "unavailable");
    assert.equal((await plugin.call("track.resolve", { id: TRACK_A })).kind, "url");
    assert.equal(await plugin.shutdown(), 0);
  });
});
