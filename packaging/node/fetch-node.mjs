// Fetches the pinned Node.js release for one OS, verifies its SHA-256 and writes <out>/node[.exe] and <out>/LICENSE.
// macOS has two archives (arm64, x64) that are merged into one universal binary with lipo.
//   node packaging/node/fetch-node.mjs <windows|macos|linux> <out-dir>
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const specPath = join(dirname(fileURLToPath(import.meta.url)), "node-runtime.json");

export const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

async function httpDownload(url) {
  const response = await fetch(url, { redirect: "follow" });
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  return Buffer.from(await response.arrayBuffer());
}

/**
 * Windows' own tar (bsdtar) reads zip archives; a GNU tar earlier on PATH (Git Bash, MSYS) does not, so on Windows the system one is named.
 */
function tarCommand() {
  return process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
}

export async function fetchNode({ target, outDir, download = httpDownload, spec = JSON.parse(readFileSync(specPath, "utf8")) }) {
  const archives = spec.targets[target];
  if (!archives) throw new Error(`unknown target "${target}"; known: ${Object.keys(spec.targets).join(", ")}`);

  const work = join(outDir, ".download");
  rmSync(work, { recursive: true, force: true });
  mkdirSync(work, { recursive: true });
  try {
    const binaries = [];
    let license;
    for (const [index, entry] of archives.entries()) {
      const bytes = await download(`${spec.base_url}/v${spec.version}/${entry.archive}`);
      const actual = sha256(bytes);
      if (actual !== entry.sha256) throw new Error(`${entry.archive}: sha256 ${actual} does not match the pinned ${entry.sha256}`);
      const archive = join(work, entry.archive);
      const extracted = join(work, `x${index}`);
      writeFileSync(archive, bytes);
      mkdirSync(extracted);
      execFileSync(tarCommand(), ["-xf", archive, "-C", extracted, "--strip-components=1"], { stdio: "inherit" });
      binaries.push(join(extracted, entry.binary));
      license ??= join(extracted, "LICENSE");
    }

    mkdirSync(outDir, { recursive: true });
    const output = join(outDir, target === "windows" ? "node.exe" : "node");
    if (binaries.length === 1) copyFileSync(binaries[0], output);
    else execFileSync("lipo", ["-create", "-output", output, ...binaries], { stdio: "inherit" });
    chmodSync(output, 0o755);
    copyFileSync(license, join(outDir, "LICENSE"));
    return { version: spec.version, binary: output };
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [target, outDir] = process.argv.slice(2);
  if (!target || !outDir) {
    console.error("usage: fetch-node.mjs <windows|macos|linux> <out-dir>");
    process.exit(2);
  }
  fetchNode({ target, outDir }).then(
    ({ version, binary }) => console.log(`Node.js ${version} -> ${binary}`),
    (error) => {
      console.error(error.message);
      process.exit(1);
    },
  );
}
