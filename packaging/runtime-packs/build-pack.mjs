// Assembles one ONNX Runtime pack (<out>/<provider>/) from a directory of already downloaded files.
// Fails when a required library or license file is missing, so a pack never ships without its notices.
//   node packaging/runtime-packs/build-pack.mjs <pack-id> <source-dir> <out-dir> <ort-version>
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const specPath = join(dirname(fileURLToPath(import.meta.url)), "packs.json");

const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

export function buildPack({ packId, sourceDir, outDir, ortVersion }) {
  const spec = JSON.parse(readFileSync(specPath, "utf8"));
  const pack = spec.packs[packId];
  if (!pack) throw new Error(`unknown pack "${packId}"; known: ${Object.keys(spec.packs).join(", ")}`);
  if (!/^\d+\.\d+\.\d+$/.test(ortVersion)) throw new Error(`ORT version "${ortVersion}" is not major.minor.patch`);

  const files = readdirSync(sourceDir).filter((f) => statSync(join(sourceDir, f)).isFile());
  const selected = new Set();
  const missing = [];
  for (const pattern of [...pack.runtime, ...pack.nvidia]) {
    const matches = files.filter((f) => new RegExp(pattern).test(f));
    if (matches.length === 0) missing.push(pattern);
    matches.forEach((f) => selected.add(f));
  }
  const notices = [...spec.notices.runtime, ...(pack.nvidia.length > 0 ? spec.notices.nvidia : [])];
  for (const notice of notices) {
    if (files.includes(notice)) selected.add(notice);
    else missing.push(notice);
  }
  if (missing.length > 0) throw new Error(`${packId}: nothing in ${sourceDir} matches: ${missing.join(", ")}`);

  const packDir = join(outDir, pack.provider);
  mkdirSync(packDir, { recursive: true });
  const entries = [...selected].sort().map((name) => {
    copyFileSync(join(sourceDir, name), join(packDir, name));
    return { name, sha256: sha256(join(packDir, name)), size_bytes: statSync(join(packDir, name)).size };
  });
  const manifest = { schema_version: 1, pack: packId, provider: pack.provider, os: pack.os, ort_version: ortVersion, files: entries };
  writeFileSync(join(packDir, "pack.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  writeFileSync(join(packDir, "SHA256SUMS"), entries.map((e) => `${e.sha256}  ${e.name}`).join("\n") + "\n");
  return manifest;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [packId, sourceDir, outDir, ortVersion] = process.argv.slice(2);
  if (!ortVersion || !existsSync(sourceDir)) {
    console.error("usage: build-pack.mjs <pack-id> <source-dir> <out-dir> <ort-version>");
    process.exit(2);
  }
  try {
    const manifest = buildPack({ packId, sourceDir, outDir, ortVersion });
    console.log(`${manifest.pack}: ${manifest.files.length} files -> ${join(outDir, manifest.provider)}`);
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}
