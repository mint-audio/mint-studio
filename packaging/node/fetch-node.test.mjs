import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fetchNode, sha256 } from "./fetch-node.mjs";

const spec = (bytes) => ({
  version: "22.0.0",
  base_url: "https://example.invalid",
  targets: { linux: [{ archive: "node.tar.xz", sha256: sha256(bytes), binary: "bin/node" }] },
});

test("an archive that does not match its pinned checksum is rejected before extraction", async () => {
  const out = mkdtempSync(join(tmpdir(), "node-"));
  try {
    const pinned = Buffer.from("expected archive");
    await assert.rejects(
      fetchNode({ target: "linux", outDir: out, spec: spec(pinned), download: async () => Buffer.from("tampered archive") }),
      /does not match the pinned/,
    );
  } finally {
    rmSync(out, { recursive: true });
  }
});

test("an unknown target is rejected", async () => {
  await assert.rejects(fetchNode({ target: "plan9", outDir: ".", spec: spec(Buffer.alloc(0)) }), /unknown target/);
});
