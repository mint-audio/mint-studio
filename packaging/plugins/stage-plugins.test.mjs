import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { stagePlugins } from "./stage-plugins.mjs";

function fixture() {
  const root = mkdtempSync(join(tmpdir(), "plugins-"));
  const plugin = join(root, "plugins", "demo");
  mkdirSync(join(plugin, "dist"), { recursive: true });
  mkdirSync(join(plugin, "src"));
  mkdirSync(join(root, "plugins", "test-host"));
  writeFileSync(join(plugin, "manifest.json"), '{"id":"org.example.demo"}');
  writeFileSync(join(plugin, "dist", "server.mjs"), "export {};");
  writeFileSync(join(plugin, "src", "server.ts"), "");
  return root;
}

test("only manifest and built output are staged, and directories without a manifest are skipped", () => {
  const root = fixture();
  try {
    const staged = stagePlugins({ pluginsDir: join(root, "plugins"), outDir: join(root, "out") });
    assert.deepEqual(staged, [{ dir: "demo", id: "org.example.demo" }]);
    assert.ok(existsSync(join(root, "out", "demo", "dist", "server.mjs")));
    assert.equal(existsSync(join(root, "out", "demo", "src")), false);
  } finally {
    rmSync(root, { recursive: true });
  }
});

test("a plugin that was not built fails the staging", () => {
  const root = fixture();
  try {
    rmSync(join(root, "plugins", "demo", "dist"), { recursive: true });
    assert.throws(() => stagePlugins({ pluginsDir: join(root, "plugins"), outDir: join(root, "out") }), /dist\/ is missing/);
  } finally {
    rmSync(root, { recursive: true });
  }
});
