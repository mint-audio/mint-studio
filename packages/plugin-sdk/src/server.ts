import { createInterface } from "node:readline";
import type { Readable, Writable } from "node:stream";
import { PluginError } from "./errors.ts";
import type { AccountState, ErrorCode, Handlers, Host, HttpFetchParams, HttpFetchResult, InitializeParams, InitializeResult, LibraryChangedParams, LogParams, Method, StatusParams, Track, TreeNode } from "./types.ts";

/** The revision of plugin API v1 this SDK speaks; `serve` negotiates it with the host in `initialize`. */
export const API_REVISION = 1;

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

const METHODS = new Set<string>(["initialize", "auth.state", "auth.configure", "library.list", "library.search", "track.get", "track.resolve", "track.artwork", "track.locate", "library.scan", "shutdown"]);

/** What revision 1 added; a host at revision 0 is never sent any of it. */
const REVISION_ONE_METHODS = new Set<string>(["track.artwork", "track.locate", "library.scan"]);
const REVISION_ONE_CAPABILITIES = new Set<string>(["index", "locate"]);
const REVISION_ONE_TRACK_FIELDS = ["genre", "year", "label", "comment", "remixer", "trackNumber", "dateAdded", "fileSize", "format", "bitrate", "sampleRate", "artworkEmbedded", "contentChangeToken"] as const;

/** The track as a revision 0 host knows it. */
function revisionZeroTrack(track: Track): Track {
  const copy: Record<string, unknown> = { ...track };
  for (const field of REVISION_ONE_TRACK_FIELDS) delete copy[field];
  return copy as unknown as Track;
}

/** Brings a result down to what `revision` defines. */
function downgrade(method: string, result: unknown, revision: number): unknown {
  if (revision >= 1 || result === null || typeof result !== "object") return result;
  if (method === "track.get") return revisionZeroTrack(result as Track);
  if (method === "library.search") {
    const page = result as { tracks: Track[] };
    return { ...page, tracks: page.tracks.map(revisionZeroTrack) };
  }
  if (method === "library.list") {
    const page = result as { nodes: TreeNode[] };
    return { ...page, nodes: page.nodes.map((node) => (node.track ? { ...node, track: revisionZeroTrack(node.track) } : node)) };
  }
  return result;
}

/**
 * Agrees on a revision: the lower of the plugin's (the handler's `apiRevision`, else API_REVISION) and the host's,
 * answered only when the host sent one. At revision 0 the revision 1 capabilities are withheld.
 */
function negotiate(params: InitializeParams, answer: InitializeResult): { result: InitializeResult; revision: number } {
  const { apiRevision: own = API_REVISION, ...rest } = answer;
  if (params.apiRevision === undefined) {
    return { result: { ...rest, capabilities: rest.capabilities.filter((c) => !REVISION_ONE_CAPABILITIES.has(c)) }, revision: 0 };
  }
  const revision = Math.min(own, API_REVISION, params.apiRevision);
  const capabilities = revision >= 1 ? rest.capabilities : rest.capabilities.filter((c) => !REVISION_ONE_CAPABILITIES.has(c));
  return { result: { ...rest, capabilities, apiRevision: revision }, revision };
}

/**
 * Serves a source plugin (handlers, or a function that receives the host and returns them) over newline-delimited JSON-RPC 2.0. The default streams are stdin and stdout:
 * a plugin must never print anything else to stdout, since the host treats it as a protocol violation.
 * `serve` negotiates `apiRevision` and keeps every answer and notification within the agreed revision.
 */
export function serve(make: Handlers | ((host: Host) => Handlers), io: Io = { input: process.stdin, output: process.stdout }): Server {
  const pending = new Map<number, { resolve: (value: HttpFetchResult) => void; reject: (error: PluginError) => void }>();
  let nextId = 1;
  let revision = 0;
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
    libraryChanged: (change) => {
      const params: LibraryChangedParams = typeof change === "string" ? { node: change } : { ...change };
      if (revision < 1) {
        delete params.added;
        delete params.changed;
        delete params.removed;
      }
      notify("library.changed", params);
    },
    get apiRevision() {
      return revision;
    },
  };

  const handlers = typeof make === "function" ? make(host) : make;
  let shuttingDown = false;
  const lines = createInterface({ input: io.input });
  const closed = new Promise<void>((done) => lines.once("close", done));

  const handle = async (method: string, params: unknown): Promise<unknown> => {
    if (method === "initialize") {
      const initParams = params as InitializeParams;
      const negotiated = negotiate(initParams, await handlers.initialize(initParams));
      revision = negotiated.revision;
      return negotiated.result;
    }
    const known = METHODS.has(method) && (revision >= 1 || !REVISION_ONE_METHODS.has(method));
    const handler = known ? (handlers[method as Method] as ((p: unknown) => unknown) | undefined) : undefined;
    if (!handler && method !== "shutdown") throw new PluginError("unsupported", `The plugin does not implement ${method}.`);
    return downgrade(method, await handler?.(params), revision);
  };

  const answer = async (message: Message & { id: number | string; method: string }) => {
    const { id, method, params } = message;
    try {
      const result = await handle(method, params ?? {});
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
