// A tiny source plugin that misbehaves on request, for the host's supervision tests. No dependencies.
import { existsSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import readline from "node:readline";

const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
const pending = new Map();
let nextId = 1000;
let settings = {};
let lastAuth = null;
let folders = [];
const resolveCounts = new Map();
const calls = new Map();
const count = (method) => calls.set(method, (calls.get(method) ?? 0) + 1);

// A generated library for revision 1: tracks with change sequence numbers, a watermark per sequence (taken when a scan
// starts) and cursors that expire when the generation moves on.
let seq = 0;
let generation = 0;
const library = new Map();
const removedAt = new Map();
const PNG = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]);
const put = (id, title, cover = library.get(id)?.cover) => {
  seq += 1;
  const version = (library.get(id)?.version ?? 0) + 1;
  library.set(id, { id, title, version, changedAt: seq, cover });
  removedAt.delete(id);
};
for (let i = 1; i <= 5; i++) put(`t${i}`, `Tone ${i}`);
const trackFor = ({ id, title, version, cover }) => ({
  id,
  title,
  artist: "Generator",
  genre: "Test tones",
  year: 2026,
  trackNumber: Number(id.slice(1)),
  format: "wav",
  sampleRate: 48000,
  ...(id === "t1" ? { artworkEmbedded: true } : cover ? { artwork: cover } : {}),
  contentChangeToken: `${version}-${id}`,
});

function scan({ cursor, since, limit }) {
  if (settings.mode === "late-reset" && cursor) return { result: { tracks: [], reset: true, watermark: `w-${seq}` } };
  let start = 0;
  let mark = seq;
  let from = 0;
  let reset = false;
  if (cursor) {
    const [gen, offset, at, after] = cursor.split(":").map(Number);
    if (gen !== generation) return { error: { code: "invalid_params", message: "This cursor has expired." } };
    [start, mark, from] = [offset, at, after];
  } else if (since) {
    const known = /^w-(\d+)$/.exec(since);
    if (known && Number(known[1]) <= seq) from = Number(known[1]);
    else reset = true;
  }
  const changed = [...library.values()].filter((t) => t.changedAt > from);
  const page = changed.slice(start, start + limit + (settings.mode === "overfull-scan" ? 1 : 0)).map(trackFor);
  const removed = start === 0 && from > 0 ? [...removedAt].filter(([, at]) => at > from).map(([id]) => id) : [];
  const end = start + limit >= changed.length;
  return {
    result: {
      tracks: page,
      ...(removed.length ? { removed } : {}),
      ...(reset ? { reset: true } : {}),
      ...(end ? { watermark: `w-${mark}` } : { next: `${generation}:${start + limit}:${mark}:${from}` }),
    },
  };
}

function locate(file) {
  const root = folders.find((r) => file === r || file.startsWith(r + path.sep));
  if (!root) return { error: { code: "permission_denied", message: "Path is outside the granted folders." } };
  if (!file.endsWith(".wav") || !existsSync(file) || !statSync(file).isFile()) return { error: { code: "not_found", message: "No track for this file." } };
  return { result: { id: path.relative(root, file).split(path.sep).join("/") } };
}

const hostFetch = (params) =>
  new Promise((resolve) => {
    const id = nextId++;
    pending.set(id, resolve);
    send({ id, method: "http.fetch", params });
  });

const track = (title) => ({ tracks: [{ id: "1", title, artist: "test" }] });

async function search(query) {
  if (query === "pid") return { result: track(String(process.pid)) };
  if (query === "folders") return { result: track(JSON.stringify(folders)) };
  if (query === "auth") return { result: track(JSON.stringify(lastAuth)) };
  if (query === "crash") process.exit(1);
  if (query === "hang") return null;
  if (query === "garbage") {
    process.stdout.write("this is not json\n");
    return null;
  }
  if (query === "badresult") return { result: { tracks: [{ id: "1" }] } };
  if (query === "status-failed") {
    send({ method: "status", params: { state: "failed", message: "deliberately failed" } });
    return null;
  }
  if (query === "status-degraded") {
    send({ method: "status", params: { state: "degraded", message: "slow upstream" } });
    return { result: track("still serving") };
  }
  if (query.startsWith("calls:")) return { result: track(String(calls.get(query.slice(6)) ?? 0)) };
  if (query === "rich") return { result: { tracks: [trackFor(library.get("t2"))] } };
  if (query.startsWith("change:")) {
    for (const id of query.slice(7).split(",")) put(id, `${library.get(id)?.title ?? "New"} (edit)`);
    return { result: track(`w-${seq}`) };
  }
  if (query.startsWith("cover:")) {
    const [id, uri] = query.slice(6).split("|");
    put(id, library.get(id).title, uri);
    return { result: track(`w-${seq}`) };
  }
  if (query.startsWith("remove:")) {
    seq += 1;
    library.delete(query.slice(7));
    removedAt.set(query.slice(7), seq);
    return { result: track(`w-${seq}`) };
  }
  if (query === "expire-cursors") {
    generation += 1;
    return { result: track(String(generation)) };
  }
  if (query.startsWith("notify:")) {
    for (const params of JSON.parse(query.slice(7))) send({ method: "library.changed", params });
    return { result: track("sent") };
  }
  if (query.startsWith("fetch:")) {
    const [url, flag] = query.slice("fetch:".length).split("|");
    const variants = {
      bearer: { auth: "host-bearer" },
      "authorization-header": { headers: { Authorization: "Bearer x" } },
      "small-cap": { maxBytes: 100 },
      "short-timeout": { timeoutMs: 200 },
    };
    const params = { url, ...variants[flag] };
    const reply = await hostFetch(params);
    return { result: track(reply.error ? `error:${reply.error.code}:${reply.error.message}` : JSON.stringify(reply.result)) };
  }
  return { result: { tracks: [] } };
}

async function handle({ id, method, params }) {
  let outcome = { result: {} };
  if (method === "initialize") {
    settings = params.settings;
    folders = params.folders;
    if (settings.mode === "crash-on-init") process.exit(3);
    // `revision` is the plugin's own apiRevision; 0 stands for a plugin written before revisions, which never answers the field.
    const own = settings.revision ?? 1;
    const answered = settings.mode === "claims-revision-2" ? 2 : params.apiRevision === undefined || own === 0 ? undefined : Math.min(own, params.apiRevision);
    const capabilities = settings.mode === "claims-extra" ? ["browse", "likes.read"] : settings.mode === "browse-only" ? ["browse"] : JSON.parse(readFileSync("manifest.json", "utf8")).source.capabilities;
    outcome = { result: { capabilities, ...(answered === undefined ? {} : { apiRevision: answered }) } };
  } else if (method === "library.search") {
    outcome = await search(params.query);
  } else if (method === "library.scan") {
    count(method);
    outcome = scan(params);
  } else if (method === "track.get") {
    const found = library.get(params.id);
    outcome = found ? { result: trackFor(found) } : { error: { code: "not_found", message: "No such track." } };
  } else if (method === "track.artwork") {
    count(method);
    if (params.id !== "t1") outcome = { error: { code: "not_found", message: "Track has no embedded artwork." } };
    else outcome = { result: { mime: settings.mode === "bad-artwork" ? "image/jpeg" : "image/png", data: PNG.toString("base64") } };
  } else if (method === "track.locate") {
    count(method);
    outcome = locate(params.path);
  } else if (method === "track.resolve") {
    // An id that is JSON lists the results to give on successive resolves of that id; any other id is a file path.
    if (params.id.startsWith("{")) {
      const { results } = JSON.parse(params.id);
      const n = resolveCounts.get(params.id) ?? 0;
      resolveCounts.set(params.id, n + 1);
      outcome = { result: results[Math.min(n, results.length - 1)] };
    } else {
      outcome = { result: { kind: "file", path: params.id } };
    }
  } else if (method === "shutdown") {
    send({ id, result: {} });
    process.exit(0);
  }
  if (outcome) send({ id, ...outcome });
}

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const message = JSON.parse(line);
  if (message.method === "auth.changed") lastAuth = message.params;
  else if (message.method === "folders.changed") folders = message.params.folders;
  else if (message.method) void handle(message);
  else pending.get(message.id)?.(message);
});
