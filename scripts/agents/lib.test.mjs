import assert from "node:assert/strict";
import test from "node:test";
import { affectedDomains, compileManifest, globToRegExp, orderByContracts, resolveOwnership, routingPlan, triage } from "./lib.mjs";

const manifest = {
  domains: [
    { id: "engine", paths: ["crates/engine/**"], keywords: ["audio"], dependsOn: [] },
    { id: "hardware", paths: ["crates/hardware/**"], planned: ["mappings/**"], keywords: ["midi"], dependsOn: ["engine"] },
    { id: "ui", paths: ["apps/**", "apps/studio/src-tauri/**/*.rs"], keywords: ["panel"], dependsOn: ["engine", "hardware"] },
  ],
};
const compiled = compileManifest(manifest);

test("globs", () => {
  assert.ok(globToRegExp("a/**").test("a/b/c.rs"));
  assert.ok(globToRegExp("a/*.rs").test("a/b.rs"));
  assert.ok(!globToRegExp("a/*.rs").test("a/b/c.rs"));
  assert.ok(globToRegExp("a/{b,c}.rs").test("a/c.rs"));
});

test("most specific pattern wins and equal ones are ambiguous", () => {
  const res = resolveOwnership(compiled, ["apps/studio/src-tauri/main.rs", "apps/studio/x.ts", "mappings/a.json", "nowhere.txt"]);
  assert.equal(res.owners.get("apps/studio/src-tauri/main.rs"), "ui");
  assert.equal(res.owners.get("mappings/a.json"), "hardware");
  assert.deepEqual(res.unowned, ["nowhere.txt"]);
  const clash = resolveOwnership(compileManifest({ domains: [{ id: "a", paths: ["x/**"] }, { id: "b", paths: ["x/**"] }] }), ["x/f"]);
  assert.deepEqual(clash.ambiguous[0].domains, ["a", "b"]);
});

test("contract owners are ordered first and dependents are re-checked", () => {
  const order = orderByContracts([...compiled.domains].reverse()).map((d) => d.id);
  assert.deepEqual(order, ["engine", "hardware", "ui"]);
  assert.deepEqual(affectedDomains(compiled, ["engine"]), ["engine", "hardware", "ui"]);
  assert.deepEqual(affectedDomains(compiled, ["ui"]), ["ui"]);
});

test("triage keeps a debugging trace direct and splits cross-domain work", () => {
  const trace = triage("debug why audio crackles", routingPlan(compiled, new Map(), ["debug why audio crackles"]), { score: 3, domains: 3, deliverables: 3 });
  assert.equal(trace.decision, "DIRECT");
  const big = triage("- audio output\n- midi mapping\n- a panel", routingPlan(compiled, new Map(), ["audio midi panel"]), { score: 3, domains: 3, deliverables: 3 });
  assert.equal(big.decision, "ORCHESTRATE");
  assert.equal(big.breakdown[0].domain, "engine");
});
