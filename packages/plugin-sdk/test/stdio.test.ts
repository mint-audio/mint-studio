import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

function startPlugin() {
  const child = spawn(process.execPath, [fileURLToPath(new URL("stdio-plugin.js", import.meta.url))], { stdio: ["pipe", "pipe", "inherit"] });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const send = (message: object) => child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
  const next = async () => JSON.parse((await lines.next()).value as string) as Record<string, any>;
  return { child, send, next };
}

test("a plugin process answers requests, reports errors and asks the host to fetch", async () => {
  const { child, send, next } = startPlugin();
  try {
    send({ id: 1, method: "initialize", params: { apiVersion: "1", settings: {}, folders: [], hostInfo: { name: "t", version: "0" } } });
    assert.deepEqual(await next(), { jsonrpc: "2.0", id: 1, result: { capabilities: ["browse", "search"] } });

    send({ id: 2, method: "library.search", params: { query: "rate", limit: 5 } });
    assert.deepEqual(await next(), { jsonrpc: "2.0", id: 2, error: { code: "rate_limited", message: "Slow down.", data: { retryAfterSec: 3 } } });

    send({ id: 3, method: "library.search", params: { query: "other", limit: 5 } });
    assert.deepEqual(await next(), { jsonrpc: "2.0", id: 3, error: { code: "internal", message: "boom" } });

    send({ id: 4, method: "track.get", params: { id: "x" } });
    assert.deepEqual(await next(), { jsonrpc: "2.0", id: 4, error: { code: "unsupported", message: "The plugin does not implement track.get." } });

    send({ id: 5, method: "library.search", params: { query: "fetch", limit: 5 } });
    const request = await next();
    assert.equal(request.method, "http.fetch");
    assert.deepEqual(request.params, { url: "https://example.com/x", auth: "host-bearer" });
    send({ id: request.id, result: { status: 200, headers: {}, body: "hello" } });
    assert.deepEqual(await next(), { jsonrpc: "2.0", id: 5, result: { tracks: [{ id: "1", title: "hello", artist: "200" }] } });

    send({ id: 6, method: "shutdown", params: {} });
    assert.deepEqual(await next(), { jsonrpc: "2.0", id: 6, result: {} });
    const code = await new Promise((resolve) => child.once("exit", resolve));
    assert.equal(code, 0);
  } finally {
    child.kill();
  }
});
