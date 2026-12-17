// Validates every mappings/*.json against schemas/mapping.schema.json (the loader in crates/hardware
// enforces the semantic rules on top of this).
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import Ajv2020 from "ajv/dist/2020.js";
import addFormats from "ajv-formats";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const ajv = new Ajv2020({ strict: true, allErrors: true });
addFormats(ajv);
const validate = ajv.compile(JSON.parse(readFileSync(join(root, "schemas/mapping.schema.json"), "utf8")));

const dir = join(root, "mappings");
const files = readdirSync(dir).filter((f) => f.endsWith(".json")).sort();
let failed = 0;
for (const file of files) {
  const ok = validate(JSON.parse(readFileSync(join(dir, file), "utf8")));
  if (ok) {
    console.log(`ok   mappings/${file}`);
  } else {
    failed++;
    console.error(`FAIL mappings/${file}`);
    for (const e of validate.errors) console.error(`  ${e.instancePath || "/"} ${e.message}`);
  }
}
if (files.length === 0) {
  console.error("no mappings found");
  process.exit(1);
}
process.exit(failed ? 1 : 0);
