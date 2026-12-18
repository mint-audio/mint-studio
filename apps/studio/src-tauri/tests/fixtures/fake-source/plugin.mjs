// A fake folder source for the app shell's library tests: every .wav directly inside a granted folder is a track whose
// id is its file name. Scans come two tracks a page. No dependencies.
import { existsSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import readline from "node:readline";

const PAGE = 2;
let folders = [];
const send = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
const files = () => folders.flatMap((root) => readdirSync(root).filter((name) => name.endsWith(".wav")).sort().map((name) => path.join(root, name)));
const trackOf = (file) => {
  const stat = statSync(file);
  return { id: path.basename(file), title: path.basename(file, ".wav"), artist: "Fake Artist", durationSec: 1, contentChangeToken: `${Math.round(stat.mtimeMs)}-${stat.size}` };
};
const byId = (id) => files().find((file) => path.basename(file) === id);
const notFound = { error: { code: "not_found", message: "No such track." } };

function handle(method, params) {
  if (method === "initialize") {
    folders = params.folders;
    return { result: { capabilities: ["browse", "search", "metadata", "resolve", "index", "locate"], apiRevision: 1 } };
  }
  if (method === "library.scan") {
    const all = files();
    const start = params.cursor ? Number(params.cursor) : 0;
    const end = Math.min(start + Math.min(PAGE, params.limit), all.length);
    return { result: { tracks: all.slice(start, end).map(trackOf), ...(end < all.length ? { next: String(end) } : { watermark: `w-${all.length}` }) } };
  }
  if (method === "track.get") return byId(params.id) ? { result: trackOf(byId(params.id)) } : notFound;
  if (method === "track.resolve") return byId(params.id) ? { result: { kind: "file", path: byId(params.id) } } : notFound;
  if (method === "track.locate") {
    const inside = folders.some((root) => path.dirname(params.path) === root);
    return inside && existsSync(params.path) ? { result: { id: path.basename(params.path) } } : notFound;
  }
  if (method === "library.search") return { result: { tracks: files().map(trackOf) } };
  if (method === "library.list") return { result: { nodes: [] } };
  return { error: { code: "unsupported", message: `${method} is not offered.` } };
}

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const { id, method, params } = JSON.parse(line);
  if (method === "folders.changed") folders = params.folders;
  else if (method === "shutdown") {
    send({ id, result: {} });
    process.exit(0);
  } else if (method && id !== undefined) send({ id, ...handle(method, params) });
});
