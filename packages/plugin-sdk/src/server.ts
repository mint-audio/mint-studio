import { createInterface } from "node:readline";
import type { Readable, Writable } from "node:stream";
import { PluginError } from "./errors.ts";
import type { AccountState, ErrorCode, Handlers, Host, HttpFetchParams, HttpFetchResult, LogParams, Method, StatusParams } from "./types.ts";

export interface Io {
  input: Readable;
  output: Writable;
}

export interface Server {
  host: Host;
  /** Settles when the host closes the input or after `shutdown` has been answered. */
  closed: Promise<void>;
}

type Json = unknown;
interface Message {
  jsonrpc?: string;
  id?: number | string;
  method?: string;
  params?: unknown;
  result?: unknown;
  error?: { code: ErrorCode; message: string; data?: { retryAfterSec?: number } };
}

const METHODS = new Set<string>(["initialize", "auth.state", "auth.configure", "library.list", "library.search", "track.get", "track.resolve", "shutdown"]);

/**
 * Serves a source plugin (handlers, or a function that receives the host and returns them) over newline-delimited JSON-RPC 2.0. The default streams are stdin and stdout:
 * a plugin must never print anything else to stdout, since the host treats it as a protocol violation.
 */
export function serve(make: Handlers | ((host: Host) => Handlers), io: Io = { input: process.stdin, output: process.stdout }): Server {
  const pending = new Map<number, { resolve: (value: HttpFetchResult) => void; reject: (error: PluginError) => void }>();
  let nextId = 1;
  const send = (message: Record<string, Json>) => {
    io.output.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
  };
  const notify = (method: string, params: Json) => send({ method, params });

  const host: Host = {
    fetch: (params: HttpFetchParams) =>
      new Promise((resolve, reject) => {
        const id = nextId++;
        pending.set(id, { resolve, reject });
        send({ id, method: "http.fetch", params });
      }),
    log: (params: LogParams) => notify("log", params),
    status: (params: StatusParams) => notify("status", params),
    libraryChanged: (node) => notify("library.changed", node === undefined ? {} : { node }),
  };

  const handlers = typeof make === "function" ? make(host) : make;
  let shuttingDown = false;
  const lines = createInterface({ input: io.input });
  const closed = new Promise<void>((done) => lines.once("close", done));

  const answer = async (message: Message & { id: number | string; method: string }) => {
    const { id, method, params } = message;
    try {
      const handler = METHODS.has(method) ? (handlers[method as Method] as ((p: unknown) => unknown) | undefined) : undefined;
      if (!handler && method !== "shutdown") throw new PluginError("unsupported", `The plugin does not implement ${method}.`);
      const result = await handler?.(params ?? {});
      send({ id, result: result ?? {} });
    } catch (error) {
      send({ id, error: toError(error) });
    }
    if (method === "shutdown") {
      shuttingDown = true;
      lines.close();
    }
  };

  lines.on("line", (line) => {
    if (!line.trim() || shuttingDown) return;
    const message = JSON.parse(line) as Message;
    if (message.method !== undefined && message.id !== undefined) {
      void answer(message as Message & { id: number | string; method: string });
    } else if (message.method === "folders.changed") {
      void handlers["folders.changed"]?.(message.params as { folders: string[] });
    } else if (message.method === "auth.changed") {
      void handlers["auth.changed"]?.(message.params as AccountState);
    } else if (message.method === undefined && typeof message.id === "number") {
      const waiting = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) waiting?.reject(new PluginError(message.error.code, message.error.message, { retryAfterSec: message.error.data?.retryAfterSec }));
      else waiting?.resolve(message.result as HttpFetchResult);
    }
  });
  void closed.then(() => {
    for (const waiting of pending.values()) waiting.reject(new PluginError("unavailable", "The host closed the connection."));
    pending.clear();
  });
  return { host, closed };
}

function toError(error: unknown): NonNullable<Message["error"]> {
  if (error instanceof PluginError) {
    return { code: error.code, message: error.message, ...(error.retryAfterSec === undefined ? {} : { data: { retryAfterSec: error.retryAfterSec } }) };
  }
  return { code: "internal", message: error instanceof Error ? error.message || "Unexpected plugin error." : "Unexpected plugin error." };
}
