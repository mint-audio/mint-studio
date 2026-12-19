// Validates every contract schema against its fixtures.
// Layout: schemas/<name>.schema.json with schemas/fixtures/<name>/valid/*.json and schemas/fixtures/<name>/invalid/*.json.
// Usage: node scripts/contracts/check.mjs [schema-name-prefix]
import { existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import Ajv2020 from "ajv/dist/2020.js";
import addFormats from "ajv-formats";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SCHEMAS = path.join(ROOT, "schemas");
const prefix = process.argv[2] ?? "";
const load = (file) => JSON.parse(readFileSync(file, "utf8"));
const jsonIn = (dir) => (existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".json")).map((f) => path.join(dir, f)) : []);

const all = existsSync(SCHEMAS) ? readdirSync(SCHEMAS).filter((f) => f.endsWith(".schema.json")).map((f) => f.slice(0, -".schema.json".length)) : [];
const names = all.filter((n) => n.startsWith(prefix));
const ajv = new Ajv2020({ strict: true, allErrors: true });
addFormats(ajv);
// Every schema is registered, so a checked schema can $ref one outside the prefix.
for (const n of all) ajv.addSchema(load(path.join(SCHEMAS, `${n}.schema.json`)));

let failures = 0;
const fail = (msg) => {
  failures++;
  console.error(`error: ${msg}`);
};
for (const n of names) {
  const schema = load(path.join(SCHEMAS, `${n}.schema.json`));
  const validate = ajv.getSchema(schema.$id ?? `${n}.schema.json`) ?? ajv.compile(schema);
  const valid = jsonIn(path.join(SCHEMAS, "fixtures", n, "valid"));
  const invalid = jsonIn(path.join(SCHEMAS, "fixtures", n, "invalid"));
  if (!valid.length || !invalid.length) fail(`${n}: needs at least one valid and one invalid fixture`);
  for (const f of valid) if (!validate(load(f))) fail(`${path.relative(ROOT, f)} should be valid: ${ajv.errorsText(validate.errors)}`);
  for (const f of invalid) if (validate(load(f))) fail(`${path.relative(ROOT, f)} should be rejected`);
  console.log(`${n}: ${valid.length} valid, ${invalid.length} invalid fixtures`);
}
if (!names.length) console.log("no schemas matched");
if (failures) process.exitCode = 1;
