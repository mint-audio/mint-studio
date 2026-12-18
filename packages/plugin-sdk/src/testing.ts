import { PassThrough } from "node:stream";
import { createInterface } from "node:readline";
import { PluginError } from "./errors.ts";
import { API_REVISION, serve } from "./server.ts";
import type { Handlers, Host, HttpFetchParams, HttpFetchResult, InitializeParams, Method, Methods } from "./types.ts";

export interface HarnessOptions {
  /** Answers the plugin's `http.fetch` requests the way the host would. */
  fetch?: (params: HttpFetchParams) => HttpFetchResult | Promise<HttpFetchResult>;
  /** Called with every exchange (`{method, params, result | error}`) and plugin notification; throw to fail the test. */
  check?: (exchange: Record<string, unknown>) => void;
}

export interface Notification {
  method: string;
  params: unknown;
}

export interface Harness {
  /**
   * Sends `initialize` as a host would: with the SDK's revision by default, `apiRevision: null` for a host at
   * revision 0 (the field left out), and the other params filled with empty defaults.
   */
  initialize(params?: Partial<Omit<InitializeParams, "apiRevision">> & { apiRevision?: number | null }): Promise<Methods["initialize"][1]>;
  call<M extends Method>(method: M, params: Methods[M][0]): Promise<Methods[M][1]>;
  /** The revision the plugin answered in the last `initialize` (0 before it, or when it answered none). */
  readonly apiRevision: number;
  /** Sends a host to plugin notification such as `auth.changed`. */
  notify(method: string, params: unknown): void;
  /** Plugin to host notifications received so far. */
  notifications: Notification[];
  close(): Promise<void>;
}

/** Runs a plugin in-process against a simulated host, speaking the real wire format. */
export function harness(handlers: Handlers | ((host: Host) => Handlers), options: HarnessOptions = {}): Harness {
  const toPlugin = new PassThrough();
  const fromPlugin = new PassThrough();
  const server = serve(handlers, { input: toPlugin, output: fromPlugin });
  const waiting = new Map<number, (message: Record<string, unknown>) => void>();
  const notifications: Notification[] = [];
  let revision = 0;
  const send = (message: Record<string, unknown>) => toPlugin.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);

  createInterface({ input: fromPlugin }).on("line", async (line) => {
    const message = JSON.parse(line) as Record<string, unknown>;
    if (typeof message.method === "string" && message.id !== undefined) {
      const params = message.params as HttpFetchParams;
      try {
        if (!options.fetch) throw new PluginError("permission_denied", "The harness has no fetch handler.");
        const result = await options.fetch(params);
        options.check?.({ method: message.method, params, result });
        send({ id: message.id, result });
      } catch (error) {
        const e = error instanceof PluginError ? { code: error.code, message: error.message } : { code: "internal", message: String(error) };
        options.check?.({ method: message.method, params, error: e });
        send({ id: message.id, error: e });
      }
    } else if (typeof message.method === "string") {
      options.check?.({ method: message.method, params: message.params });
      notifications.push({ method: message.method, params: message.params });
    } else if (typeof message.id === "number") {
      waiting.get(message.id)?.(message);
      waiting.delete(message.id);
    }
  });

  let nextId = 1;
  const call = async <M extends Method>(method: M, params: Methods[M][0]): Promise<Methods[M][1]> => {
    const id = nextId++;
    const reply = new Promise<Record<string, unknown>>((resolve) => waiting.set(id, resolve));
    send({ id, method, params });
    const message = await reply;
    options.check?.({ method, params, ...("error" in message ? { error: message.error } : { result: message.result }) });
    if ("error" in message) {
      const error = message.error as { code: PluginError["code"]; message: string; data?: { retryAfterSec?: number } };
      throw new PluginError(error.code, error.message, { retryAfterSec: error.data?.retryAfterSec });
    }
    if (method === "initialize") revision = (message.result as Methods["initialize"][1]).apiRevision ?? 0;
    return message.result as never;
  };
  return {
    notifications,
    get apiRevision() {
      return revision;
    },
    initialize({ apiRevision = API_REVISION, ...rest } = {}) {
      const params: InitializeParams = { apiVersion: "1", settings: {}, folders: [], hostInfo: { name: "Plugin SDK harness", version: "0" }, ...rest };
      return call("initialize", apiRevision === null ? params : { ...params, apiRevision });
    },
    call,
    notify(method, params) {
      options.check?.({ method, params });
      send({ method, params });
    },
    async close() {
      toPlugin.end();
      await server.closed;
    },
  };
}
