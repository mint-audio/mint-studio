#!/usr/bin/env node
// Agent domain tooling. Usage: npm run agents -- <command>  (see `help`). Ported from Mint's scripts/agents.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { GEN_END, GEN_START, affectedDomains, compileManifest, orderByContracts, replaceBlock, resolveOwnership, routingPlan, splitCard, triage } from "./lib.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const MANIFEST = "agents/domains.json";
const CARDS_DIR = "agents/domains";

const abs = (p) => path.join(ROOT, p);
const read = (p) => readFileSync(abs(p), "utf8");
const git = (...args) => execFileSync("git", args, { cwd: ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
const gitLines = (...args) => git(...args).split("\n").filter(Boolean);
const cardPath = (id) => `${CARDS_DIR}/${id}.md`;
const link = (fromDir, target) => `[${target}](${path.posix.relative(fromDir, target)})`;

function loadContext() {
  const manifest = JSON.parse(read(MANIFEST));
  const compiled = compileManifest(manifest);
  const files = [...new Set(gitLines("ls-files", "-co", "--exclude-standard"))].filter((f) => existsSync(abs(f))).sort();
  return { manifest, compiled, files, ...resolveOwnership(compiled, files) };
}

const byId = (ctx) => new Map(ctx.compiled.domains.map((d) => [d.id, d]));
const filesOf = (ctx, id) => [...ctx.owners].filter(([, d]) => d === id).map(([f]) => f);
const dependents = (ctx, id) => ctx.compiled.domains.filter((d) => d.dependsOn.includes(id)).map((d) => d.id);

// ---------- generated output ----------

function groupFiles(files) {
  const groups = new Map();
  for (const f of files) {
    const dir = path.posix.dirname(f);
    groups.set(dir, [...(groups.get(dir) ?? []), path.posix.basename(f)]);
  }
  return [...groups].sort(([a], [b]) => a.localeCompare(b));
}

function renderCardBlock(ctx, d) {
  const dir = CARDS_DIR;
  const domainLink = (id) => `[\`${id}\`](${id}.md)`;
  const files = filesOf(ctx, d.id);
  const lines = [GEN_START, "", "## Generated map", "", `- **Scope:** ${d.summary}`];
  lines.push(`- **Depends on (their contracts land first):** ${d.dependsOn.length ? d.dependsOn.map(domainLink).join(", ") : "none"}`);
  const users = dependents(ctx, d.id);
  lines.push(`- **Depended on by:** ${users.length ? users.map(domainLink).join(", ") : "none"}`);
  if (d.guides.length) lines.push(`- **Read before editing:** ${d.guides.map((g) => link(dir, g)).join(", ")}`);
  if (d.contracts.length) lines.push(`- **Contracts owned:** ${d.contracts.map((c) => `${c.name} (${link(dir, c.doc)})`).join("; ")}`);
  lines.push("", `### Owned files (${files.length})`, "");
  if (files.length) for (const [folder, names] of groupFiles(files)) lines.push(`- \`${folder}/\` ${names.map((n) => `\`${n}\``).join(", ")}`);
  else lines.push("- none yet");
  if (d.planned?.length) lines.push("", "### Planned paths (claimed, not yet scaffolded)", "", ...d.planned.map((p) => `- \`${p}\``));
  lines.push("", "### Validate", "", "```bash", ...d.validate, "```", "", GEN_END);
  return lines.join("\n");
}

function cardSkeleton(d) {
  return `# ${d.title} (\`${d.id}\`)\n\n> ${d.summary}.\n\n## Boundaries\n\n- TODO\n\n## Invariants\n\n- TODO\n\n## Entry points and gotchas\n\n- TODO\n\n${GEN_START}\n${GEN_END}\n`;
}

function renderIndex(ctx) {
  const rows = ctx.compiled.domains.map((d) => `| [\`${d.id}\`](${d.id}.md) | ${d.summary} |`);
  return `# Domain cards\n\nGenerated from [\`agents/domains.json\`](../domains.json) by \`npm run agents:sync\`. Start at [AGENTS.md](../../AGENTS.md).\n\n| Domain | Covers |\n| --- | --- |\n${rows.join("\n")}\n`;
}

function renderRoutingBlock(ctx) {
  const rows = ctx.compiled.domains.map((d) => `| [\`${d.id}\`](agents/domains/${d.id}.md) | ${d.summary} |`);
  return [GEN_START, "", "| Domain | Covers |", "| --- | --- |", ...rows, "", GEN_END].join("\n");
}

function expectedOutputs(ctx) {
  const out = new Map();
  for (const d of ctx.compiled.domains) {
    const current = existsSync(abs(cardPath(d.id))) ? read(cardPath(d.id)) : cardSkeleton(d);
    out.set(cardPath(d.id), replaceBlock(current, renderCardBlock(ctx, d)));
  }
  out.set(`${CARDS_DIR}/README.md`, renderIndex(ctx));
  out.set("AGENTS.md", replaceBlock(read("AGENTS.md"), renderRoutingBlock(ctx)));
  return out;
}

function cmdSync() {
  const ctx = loadContext();
  let changed = 0;
  for (const [p, content] of expectedOutputs(ctx)) {
    if (existsSync(abs(p)) && read(p) === content) continue;
    writeFileSync(abs(p), content);
    changed++;
    console.log(`updated ${p}`);
  }
  console.log(changed ? `agents:sync wrote ${changed} file(s).` : "agents:sync: already up to date.");
}

// ---------- check ----------

function markdownLinkErrors(ctx) {
  const errors = [];
  for (const file of ctx.files.filter((f) => f.endsWith(".md"))) {
    const text = read(file).replace(/```[\s\S]*?```/g, "");
    for (const [, target] of text.matchAll(/\]\(([^)\s#]+)(?:#[^)]*)?\)/g)) {
      if (/^[a-z][a-z0-9+.-]*:/i.test(target)) continue;
      if (!existsSync(path.join(ROOT, path.posix.dirname(file), target))) errors.push(`${file}: broken link ${target}`);
    }
  }
  return errors;
}

function dependencyErrors(ctx) {
  const ids = new Set(ctx.compiled.domains.map((d) => d.id));
  const errors = [];
  for (const d of ctx.compiled.domains) {
    for (const x of d.dependsOn) if (!ids.has(x)) errors.push(`${d.id}: dependsOn unknown domain ${x}`);
  }
  const deps = new Map(ctx.compiled.domains.map((d) => [d.id, d.dependsOn.filter((x) => ids.has(x))]));
  const state = new Map();
  const visit = (id, trail) => {
    if (state.get(id) === "done") return;
    if (state.get(id) === "open") return errors.push(`dependency cycle: ${[...trail.slice(trail.indexOf(id)), id].join(" -> ")}`);
    state.set(id, "open");
    for (const x of deps.get(id)) visit(x, [...trail, id]);
    state.set(id, "done");
  };
  for (const id of deps.keys()) visit(id, []);
  return errors;
}

function cmdCheck({ strict }) {
  const ctx = loadContext();
  const errors = [];
  const warnings = [];
  const { budgets = {} } = ctx.manifest;

  for (const f of ctx.unowned) errors.push(`unowned file: ${f} (add a path to ${MANIFEST})`);
  for (const a of ctx.ambiguous) errors.push(`ambiguous owner for ${a.file}: ${a.domains.join(", ")} (make one pattern more specific)`);
  for (const d of ctx.compiled.domains) {
    if (!d.patterns.length) errors.push(`${d.id}: needs paths or planned paths`);
    if (!d.validate.length) errors.push(`${d.id}: needs at least one validate command`);
    for (const p of d.patterns) {
      const hit = ctx.patternHits.has(`${d.id}\0${p.glob}`);
      if (!p.planned && !hit) errors.push(`${d.id}: path matches no files: ${p.glob} (move it to "planned" until code exists)`);
      if (p.planned && hit) errors.push(`${d.id}: planned path now matches files: ${p.glob} (move it to "paths")`);
    }
    for (const g of d.guides) if (!existsSync(abs(g))) errors.push(`${d.id}: guide not found: ${g}`);
    for (const c of d.contracts) if (!existsSync(abs(c.doc))) errors.push(`${d.id}: contract "${c.name}" document not found: ${c.doc}`);
    const card = cardPath(d.id);
    if (existsSync(abs(card))) {
      const { manual } = splitCard(read(card));
      const bytes = Buffer.byteLength(manual);
      if (budgets.cardBytes && bytes > budgets.cardBytes) errors.push(`${card}: hand-written section is ${bytes} bytes (budget ${budgets.cardBytes}); move detail to a guide`);
      if (/\bTODO\b/.test(manual)) warnings.push(`${card}: contains TODO placeholders`);
    }
    if (budgets.domainFiles && filesOf(ctx, d.id).length > budgets.domainFiles) warnings.push(`${d.id}: exceeds ${budgets.domainFiles} files; consider splitting`);
  }
  for (const g of ctx.manifest.alwaysRead ?? []) if (!existsSync(abs(g))) errors.push(`alwaysRead guide not found: ${g}`);
  errors.push(...dependencyErrors(ctx));

  for (const [p, content] of expectedOutputs(ctx)) {
    if (!existsSync(abs(p)) || read(p) !== content) errors.push(`stale generated file: ${p} (run npm run agents:sync)`);
  }
  const ids = new Set(ctx.compiled.domains.map((d) => d.id));
  for (const n of existsSync(abs(CARDS_DIR)) ? readdirSync(abs(CARDS_DIR)) : []) {
    if (n !== "README.md" && n.endsWith(".md") && !ids.has(n.slice(0, -3))) errors.push(`orphan card ${CARDS_DIR}/${n}: remove it or add the domain`);
  }
  errors.push(...markdownLinkErrors(ctx));

  if (strict) errors.push(...warnings.splice(0));
  for (const w of warnings) console.warn(`warning: ${w}`);
  for (const e of errors) console.error(`error: ${e}`);
  if (errors.length) {
    console.error(`\nagents:check failed with ${errors.length} error(s).`);
    process.exitCode = 1;
  } else console.log(`agents:check ok — ${ctx.compiled.domains.length} domains, ${ctx.owners.size} owned files${warnings.length ? `, ${warnings.length} warning(s)` : ""}.`);
}

// ---------- queries ----------

function cmdOwner(paths, { json }) {
  const ctx = loadContext();
  const res = resolveOwnership(ctx.compiled, paths.map((p) => p.replace(/^\.\//, "")));
  const out = Object.fromEntries([...res.owners, ...res.unowned.map((f) => [f, null]), ...res.ambiguous.map((a) => [a.file, a.domains])]);
  if (json) return console.log(JSON.stringify(out, null, 2));
  for (const [f, d] of Object.entries(out)) console.log(`${f}: ${d === null ? "UNOWNED" : Array.isArray(d) ? `AMBIGUOUS (${d.join(", ")})` : d}`);
}

function cmdRoute(args, { json }) {
  if (!args.length) throw new Error('usage: npm run agents -- route "<task description>" [paths...]');
  const ctx = loadContext();
  const result = routingPlan(ctx.compiled, ctx.owners, args);
  if (json) return console.log(JSON.stringify(result, null, 2));
  if (!result.domains.length) return console.log("No confident match. Read agents/domains/README.md and pick domains manually, or pass file paths.");
  console.log("Domains (most relevant first):");
  for (const r of result.domains) console.log(`  ${r.id.padEnd(13)} score ${String(r.score).padStart(2)}  ${r.card}  — ${r.why.slice(0, 4).join("; ")}`);
  console.log("\nRead, in order:");
  for (const p of result.read) console.log(`  ${p}`);
  if (result.multiDomain) console.log("\nSpans several domains: follow 'Large or cross-domain tasks' in AGENTS.md (contracts first).");
}

function cmdContext(args, { json }) {
  if (!args.length) throw new Error('usage: npm run agents -- context "<task>" [paths...]');
  const ctx = loadContext();
  const plan = routingPlan(ctx.compiled, ctx.owners, args);
  const map = byId(ctx);
  const domains = orderByContracts(plan.domains).map((r) => {
    const d = map.get(r.id);
    return { id: d.id, card: r.card, dependsOn: r.dependsOn, contracts: d.contracts, validate: d.validate, singleWriter: ctx.manifest.singleWriter ?? [] };
  });
  const result = { request: args[0], read: plan.read, domains, singleWriter: ctx.manifest.singleWriter ?? [] };
  if (json) return console.log(JSON.stringify(result, null, 2));
  console.log(`# Context: ${args[0]}\n\n## Read\n${plan.read.map((p) => `- ${p}`).join("\n")}\n\n## Domains (contract owners first)`);
  for (const d of domains) {
    console.log(`\n### ${d.id}${d.dependsOn.length ? ` (after ${d.dependsOn.join(", ")})` : ""}`);
    for (const c of d.contracts) console.log(`- contract: ${c.name} → ${c.doc}`);
    for (const v of d.validate) console.log(`- validate: \`${v}\``);
  }
  console.log(`\n## Single-writer files\n${result.singleWriter.map((p) => `- ${p}`).join("\n")}`);
}

const TRIAGE_THRESHOLDS = { score: 3, domains: 3, deliverables: 3 };

function cmdTriage(args, { json }) {
  if (!args.length) throw new Error('usage: npm run agents -- triage "<request>" [paths...] [--json]');
  const ctx = loadContext();
  const result = triage(args[0], routingPlan(ctx.compiled, ctx.owners, args), TRIAGE_THRESHOLDS);
  if (json) return console.log(JSON.stringify(result, null, 2));
  console.log(`${result.decision}  (score ${result.score}, orchestrate at ≥ ${result.threshold})`);
  for (const r of result.reasons) console.log(`  ${r}`);
  if (result.breakdown.length) {
    console.log("\nSuggested sub-agents (contract owners first):");
    for (const b of result.breakdown) console.log(`  ${b.domain.padEnd(13)} ${b.card}${b.dependsOn.length ? `  after ${b.dependsOn.join(", ")}` : ""}`);
    console.log("\nSee .github/skills/orchestrate/SKILL.md and agents/orchestration.md.");
  } else console.log("\nWork directly; read only the routed cards.");
}

function hasHead() {
  try {
    git("rev-parse", "--verify", "-q", "HEAD");
    return true;
  } catch {
    return false;
  }
}

function changedFiles(base) {
  const set = new Set();
  if (base) gitLines("diff", "--name-only", `${base}...HEAD`).forEach((f) => set.add(f));
  if (hasHead()) gitLines("diff", "--name-only", "HEAD").forEach((f) => set.add(f));
  gitLines("ls-files", "--others", "--exclude-standard").forEach((f) => set.add(f));
  gitLines("diff", "--name-only", "--cached").forEach((f) => set.add(f));
  return [...set].filter((f) => existsSync(abs(f))).sort();
}

function cmdAffected(args, { json }) {
  const i = args.indexOf("--base");
  const base = i >= 0 ? args[i + 1] : null;
  const ctx = loadContext();
  const changed = changedFiles(base);
  const res = resolveOwnership(ctx.compiled, changed);
  const direct = [...new Set(res.owners.values())].sort();
  const check = affectedDomains(ctx.compiled, direct);
  const map = byId(ctx);
  const commands = [...new Set([...(direct.length ? ["npm run agents:check"] : []), ...check.flatMap((id) => map.get(id).validate)])];
  const result = { base: base ?? "working tree", changed: changed.length, changedDomains: direct, checkDomains: check, unowned: res.unowned, ambiguous: res.ambiguous.map((a) => a.file), commands };
  if (json) return console.log(JSON.stringify(result, null, 2));
  if (!changed.length) return console.log("No changes detected.");
  console.log(`Changed files: ${changed.length} (vs ${result.base})`);
  for (const id of direct) console.log(`  changed  ${id.padEnd(13)} ${[...res.owners].filter(([, d]) => d === id).length} file(s)`);
  for (const id of check.filter((x) => !direct.includes(x))) console.log(`  recheck  ${id.padEnd(13)} depends on a changed domain`);
  for (const f of [...res.unowned, ...result.ambiguous]) console.log(`  ⚠ no single owner: ${f} — update ${MANIFEST}`);
  console.log("\nValidation:");
  for (const c of commands) console.log(`  ${c}`);
}

function cmdMap([id]) {
  const ctx = loadContext();
  const d = byId(ctx).get(id);
  if (!d) throw new Error(`unknown domain "${id}". Known: ${ctx.compiled.domains.map((x) => x.id).join(", ")}`);
  const files = filesOf(ctx, id);
  console.log(`# ${d.title} (${id}) — ${files.length} file(s)`);
  for (const f of files) console.log(`${f} (${read(f).split("\n").length})`);
  console.log(`\ndepends on: ${d.dependsOn.join(", ") || "none"}\ndepended on by: ${dependents(ctx, id).join(", ") || "none"}`);
}

const HELP = `Mint Studio agent domain tooling

  npm run agents -- owner <path…>             Who owns this path?
  npm run agents -- affected [--base <ref>]   Which changed domains (and dependents) need checking, with validation commands
  npm run agents -- route "<task>" [paths…]   Which domains/cards to read for a task
  npm run agents -- context "<task>" [paths…] Cards, contracts, validation and single-writer files, contract owners first
  npm run agents -- triage "<task>" [paths…]  Decide DIRECT vs ORCHESTRATE before starting work
  npm run agents -- map <domain>              Owned files and dependency edges for one domain
  npm run agents:sync                         Regenerate card maps, the card index and the AGENTS.md routing table
  npm run agents:check [-- --strict]          Validate ownership, freshness, dependencies and links (CI)

Add --json to owner/route/context/triage/affected for machine-readable output.`;

const [command, ...rest] = process.argv.slice(2);
const json = rest.includes("--json");
const args = rest.filter((a) => a !== "--json" && a !== "--strict");
try {
  switch (command) {
    case "sync": cmdSync(); break;
    case "check": cmdCheck({ strict: rest.includes("--strict") }); break;
    case "route": cmdRoute(args, { json }); break;
    case "context": cmdContext(args, { json }); break;
    case "affected": cmdAffected(args, { json }); break;
    case "map": cmdMap(args); break;
    case "owner": cmdOwner(args, { json }); break;
    case "triage": cmdTriage(args, { json }); break;
    default:
      console.log(HELP);
      if (command && command !== "help") process.exitCode = 1;
  }
} catch (error) {
  console.error(`agents: ${error.message}`);
  process.exitCode = 1;
}
