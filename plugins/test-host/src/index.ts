import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { join } from "node:path";
import Ajv2020 from "ajv/dist/2020.js";
import addFormats from "ajv-formats";
import { PluginError } from "@mint-studio/plugin-sdk";
import type { HttpFetchParams, HttpFetchResult, Method, Methods } from "@mint-studio/plugin-sdk";

const schemas = new URL("../../../schemas/", import.meta.url);
const ajv = new Ajv2020.default({ strict: true, allErrors: true });
addFormats.default(ajv);
const compile = (name: string) => ajv.compile(JSON.parse(readFileSync(new URL(name, schemas), "utf8")));
const validateExchange = compile("source-plugin-rpc.schema.json");
const validateManifestSchema = compile("plugin-manifest.schema.json");

type Json = Record<string, unknown>;
type ErrorBody = { code: PluginError["code"]; message: string; data?: { retryAfterSec?: number } };

/** Reads `manifest.json` from a plugin folder and requires it to satisfy the manifest schema. */
export function readManifest(dir: string): Json {
  const manifest = JSON.parse(readFileSync(join(dir, "manifest.json"), "utf8")) as Json;
  if (!validateManifestSchema(manifest)) throw new Error(`manifest.json violates the schema: ${ajv.errorsText(validateManifestSchema.errors)}`);
  return manifest;
}

export interface PluginOptions {
  dir: string;
  /** Answers `http.fetch` the way the host would; throw a PluginError to answer with an error. */
  fetch?: (params: HttpFetchParams) => HttpFetchResult | Promise<HttpFetchResult>;
  /** Extra environment for the plugin process. */
  env?: Record<string, string>;
}

export interface RunningPlugin {
  call<M extends Method>(method: M, params: Methods[M][0]): Promise<Methods[M][1]>;
  notify(method: string, params: unknown): void;
  /** Plugin to host notifications received so far. */
  notifications: { method: string; params: unknown }[];
  /** The `http.fetch` requests the plugin made. */
  fetches: HttpFetchParams[];
  /** Sends `shutdown` and waits for the process to exit; resolves with its exit code. */
  shutdown(): Promise<number | null>;
  kill(): void;
}

/**
 * Starts the plugin from its manifest's `entry.command` in its own folder, as the host does, and speaks the real wire format.
 * Every exchange in both directions must satisfy source-plugin-rpc.schema.json.
 */
export function startPlugin({ dir, fetch, env }: PluginOptions): RunningPlugin {
  const manifest = readManifest(dir);
  const [command, ...args] = (manifest.entry as { command: string[] }).command as [string, ...string[]];
  const child = spawn(command === "node" ? process.execPath : command, args, { cwd: dir, env: { ...process.env, ...env }, stdio: ["pipe", "pipe", "inherit"] });
  const waiting = new Map<number, (message: Json) => void>();
  const notifications: RunningPlugin["notifications"] = [];
  const fetches: HttpFetchParams[] = [];
  const exited = new Promise<number | null>((done) => child.once("exit", done));
  const send = (message: Json) => child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
  const check = (exchange: Json) => {
    if (!validateExchange(exchange)) throw new Error(`${JSON.stringify(exchange)} violates the schema: ${ajv.errorsText(validateExchange.errors)}`);
  };

  createInterface({ input: child.stdout }).on("line", async (line) => {
    const message = JSON.parse(line) as Json;
    if (typeof message.method === "string" && message.id !== undefined) {
      const params = message.params as HttpFetchParams;
      fetches.push(params);
      try {
        if (!fetch) throw new PluginError("permission_denied", "The test host has no fetch handler.");
        const result = await fetch(params);
        check({ method: message.method, params, result });
        send({ id: message.id, result });
      } catch (error) {
        const body: ErrorBody = error instanceof PluginError ? { code: error.code, message: error.message } : { code: "internal", message: String(error) };
        send({ id: message.id, error: body });
      }
    } else if (typeof message.method === "string") {
      check({ method: message.method, params: message.params });
      notifications.push({ method: message.method, params: message.params });
    } else if (typeof message.id === "number") {
      waiting.get(message.id)?.(message);
      waiting.delete(message.id);
    }
  });

  let nextId = 1;
  const call: RunningPlugin["call"] = async (method, params) => {
    const id = nextId++;
    const reply = new Promise<Json>((resolve) => waiting.set(id, resolve));
    send({ id, method, params });
    const message = await reply;
    check({ method, params, ...("error" in message ? { error: message.error } : { result: message.result }) });
    if ("error" in message) {
      const error = message.error as ErrorBody;
      throw new PluginError(error.code, error.message, { retryAfterSec: error.data?.retryAfterSec });
    }
    return message.result as never;
  };

  return {
    call,
    notify: (method, params) => send({ method, params }),
    notifications,
    fetches,
    async shutdown() {
      await call("shutdown", {});
      return exited;
    },
    kill: () => child.kill(),
  };
}

export const hostInfo = { name: "Mint Studio test host", version: "0.0.0" };

/**
 * Sends `initialize` the way the host does: `folders` is always present, empty when nothing is granted. `apiRevision` is the
 * host's revision; leave it out to act as a revision 0 host.
 */
export function initialize(plugin: RunningPlugin, { settings = {}, folders = [], apiRevision }: { settings?: Record<string, unknown>; folders?: string[]; apiRevision?: number } = {}) {
  return plugin.call("initialize", { apiVersion: "1", ...(apiRevision === undefined ? {} : { apiRevision }), settings, folders, hostInfo } as never);
}
