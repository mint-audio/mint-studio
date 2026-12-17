// A tiny source plugin that misbehaves on request, for the host's supervision tests. No dependencies.
import { readFileSync } from "node:fs";
import readline from "node:readline";

const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
const pending = new Map();
let nextId = 1000;
let settings = {};
let lastAuth = null;
let folders = [];
const resolveCounts = new Map();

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
    outcome = { result: { capabilities: settings.mode === "claims-extra" ? ["browse", "likes.read"] : settings.mode === "browse-only" ? ["browse"] : JSON.parse(readFileSync("manifest.json", "utf8")).source.capabilities } };
  } else if (method === "library.search") {
    outcome = await search(params.query);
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
