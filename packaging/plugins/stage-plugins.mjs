// Copies every built plugin (plugins/<dir> with a manifest.json) to <out>/<dir>/ with the files it runs from:
// manifest.json, dist/ and, when present, README.md and LICENSE. Nothing else (sources, node_modules, tests) ships.
//   node packaging/plugins/stage-plugins.mjs <plugins-dir> <out-dir>
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export function stagePlugins({ pluginsDir, outDir }) {
  const staged = [];
  rmSync(outDir, { recursive: true, force: true });
  for (const entry of readdirSync(pluginsDir, { withFileTypes: true }).filter((e) => e.isDirectory())) {
    const source = join(pluginsDir, entry.name);
    if (!existsSync(join(source, "manifest.json"))) continue;
    const manifest = JSON.parse(readFileSync(join(source, "manifest.json"), "utf8"));
    if (!existsSync(join(source, "dist"))) throw new Error(`${entry.name}: dist/ is missing; build the plugin first (npm run build)`);
    const target = join(outDir, entry.name);
    mkdirSync(target, { recursive: true });
    for (const name of ["manifest.json", "dist", "README.md", "LICENSE"]) {
      if (existsSync(join(source, name))) cpSync(join(source, name), join(target, name), { recursive: true });
    }
    staged.push({ dir: entry.name, id: manifest.id });
  }
  if (staged.length === 0) throw new Error(`no plugin with a manifest.json under ${pluginsDir}`);
  return staged;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [pluginsDir, outDir] = process.argv.slice(2);
  if (!pluginsDir || !outDir) {
    console.error("usage: stage-plugins.mjs <plugins-dir> <out-dir>");
    process.exit(2);
  }
  try {
    for (const { dir, id } of stagePlugins({ pluginsDir, outDir })) console.log(`${id} -> ${join(outDir, dir)}`);
  } catch (error) {
    console.error(error.message);
    process.exit(1);
  }
}
