import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { buildPack } from "./build-pack.mjs";

const scratch = () => mkdtempSync(join(tmpdir(), "pack-"));
const write = (dir, names) => names.forEach((n) => writeFileSync(join(dir, n), `content of ${n}`));

test("DirectML pack gets its libraries, notices, manifest and checksums", () => {
  const src = scratch();
  const out = scratch();
  try {
    write(src, ["onnxruntime.dll", "DirectML.dll", "LICENSE", "ThirdPartyNotices.txt", "unrelated.txt"]);
    const manifest = buildPack({ packId: "directml-windows", sourceDir: src, outDir: out, ortVersion: "1.32.0" });
    assert.deepEqual(readdirSync(join(out, "directml")).sort(), ["DirectML.dll", "LICENSE", "SHA256SUMS", "ThirdPartyNotices.txt", "onnxruntime.dll", "pack.json"]);
    assert.equal(manifest.files.length, 4);
    assert.match(readFileSync(join(out, "directml", "SHA256SUMS"), "utf8"), /^[0-9a-f]{64} {2}DirectML\.dll$/m);
  } finally {
    rmSync(src, { recursive: true });
    rmSync(out, { recursive: true });
  }
});

test("CUDA pack without the NVIDIA license or a provider library is refused", () => {
  const src = scratch();
  const out = scratch();
  try {
    write(src, ["onnxruntime.dll", "onnxruntime_providers_shared.dll", "LICENSE", "ThirdPartyNotices.txt", "cudart64_13.dll"]);
    assert.throws(
      () => buildPack({ packId: "cuda-windows", sourceDir: src, outDir: out, ortVersion: "1.32.0" }),
      (e) => e.message.includes("onnxruntime_providers_cuda") && e.message.includes("LICENSE-NVIDIA.txt") && e.message.includes("cublas64"),
    );
    assert.equal(existsSync(join(out, "cuda")), false);
  } finally {
    rmSync(src, { recursive: true });
    rmSync(out, { recursive: true });
  }
});

test("unknown pack ids and malformed versions are rejected", () => {
  assert.throws(() => buildPack({ packId: "nope", sourceDir: ".", outDir: ".", ortVersion: "1.32.0" }), /unknown pack/);
  assert.throws(() => buildPack({ packId: "cpu-linux", sourceDir: ".", outDir: ".", ortVersion: "latest" }), /major\.minor\.patch/);
});
