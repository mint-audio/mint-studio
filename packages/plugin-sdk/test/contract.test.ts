import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import Ajv2020 from "ajv/dist/2020.js";
import addFormats from "ajv-formats";
import { PluginError } from "../src/index.ts";
import type { Handlers, HttpFetchParams } from "../src/index.ts";
import { harness } from "../src/testing.ts";

const root = new URL("../../../../schemas/", import.meta.url);
const ajv = new Ajv2020.default({ strict: true, allErrors: true });
addFormats.default(ajv);
const validate = ajv.compile(JSON.parse(readFileSync(new URL("source-plugin-rpc.schema.json", root), "utf8")));
const check = (exchange: Record<string, unknown>) => {
  assert.ok(validate(exchange), `${JSON.stringify(exchange)} violates the schema: ${ajv.errorsText(validate.errors)}`);
};

interface Fixture {
  method: string;
  params: Record<string, unknown>;
  result?: unknown;
  error?: { code: PluginError["code"]; message: string; data?: { retryAfterSec?: number } };
}
const dir = new URL("fixtures/source-plugin-rpc/valid/", root);
const fixtures = readdirSync(dir).map((name) => ({ name, ...(JSON.parse(readFileSync(new URL(name, dir), "utf8")) as Fixture) }));

const requests = ["initialize", "auth.state", "auth.configure", "library.list", "library.search", "track.get", "track.resolve", "track.artwork", "track.locate", "library.scan", "shutdown"];
const toPluginError = (e: NonNullable<Fixture["error"]>) => new PluginError(e.code, e.message, { retryAfterSec: e.data?.retryAfterSec });

for (const { name, method, params, result, error } of fixtures) {
  if (requests.includes(method)) {
    test(`${name}: a handler answers as the contract shows`, async () => {
      const handler = () => {
        if (error) throw toPluginError(error);
        return result;
      };
      const h = harness({ initialize: method === "initialize" ? handler : () => ({ capabilities: [] }), [method]: handler } as unknown as Handlers, { check });
      try {
        if (method !== "initialize") await h.initialize();
        const call = h.call(method as "initialize", params as never);
        if (error) await assert.rejects(call, (e: PluginError) => e.code === error.code && e.message === error.message && e.retryAfterSec === error.data?.retryAfterSec);
        else assert.deepEqual(await call, result);
      } finally {
        await h.close();
      }
    });
  } else if (method === "http.fetch") {
    test(`${name}: host.fetch sends the params and returns the host's answer`, async () => {
      let sent: HttpFetchParams | undefined;
      const h = harness(
        (host) => ({
          initialize: () => ({ capabilities: [] }),
          "track.get": async () => ({ id: "1", title: JSON.stringify(await host.fetch(params as unknown as HttpFetchParams)), artist: "a" }),
        }),
        {
          check,
          fetch: (p) => {
            sent = p;
            if (error) throw toPluginError(error);
            return result as never;
          },
        },
      );
      try {
        const call = h.call("track.get", { id: "1" });
        if (error) await assert.rejects(call, (e: PluginError) => e.code === error.code && e.message === error.message);
        else assert.equal((await call).title, JSON.stringify(result));
        assert.deepEqual(sent, params);
      } finally {
        await h.close();
      }
    });
  } else if (["log", "status", "library.changed"].includes(method)) {
    test(`${name}: the plugin sends this notification`, async () => {
      const h = harness(
        (host) => ({
          initialize: () => ({ capabilities: [] }),
          "track.get": ({ id }) => {
            if (method === "log") host.log(params as never);
            else if (method === "status") host.status(params as never);
            else host.libraryChanged(params);
            return { id, title: "t", artist: "a" };
          },
        }),
        { check },
      );
      try {
        await h.initialize();
        await h.call("track.get", { id: "1" });
        assert.deepEqual(h.notifications, [{ method, params }]);
      } finally {
        await h.close();
      }
    });
  } else if (method === "auth.changed") {
    test(`${name}: the plugin receives it`, async () => {
      const received: unknown[] = [];
      const h = harness({ initialize: () => ({ capabilities: [] }), "auth.changed": (p) => void received.push(p) }, { check });
      h.notify("auth.changed", params);
      await h.call("initialize", { apiVersion: "1", settings: {}, folders: [], hostInfo: { name: "t", version: "0" } });
      assert.deepEqual(received, [params]);
      await h.close();
    });
  } else if (method === "folders.changed") {
    test(`${name}: the plugin receives it`, async () => {
      const received: unknown[] = [];
      const h = harness({ initialize: () => ({ capabilities: [] }), "folders.changed": (p) => void received.push(p) }, { check });
      h.notify("folders.changed", params);
      await h.call("initialize", { apiVersion: "1", settings: {}, folders: [], hostInfo: { name: "t", version: "0" } });
      assert.deepEqual(received, [params]);
      await h.close();
    });
  } else {
    test(`${name}: the SDK covers method ${method}`, () => assert.fail(`no SDK coverage for ${method}`));
  }
}
