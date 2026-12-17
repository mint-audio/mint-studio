// Pure helpers for agent domain routing. No dependencies, so it runs before any install.
// Ported from Mint's scripts/agents/lib.mjs; the JS import graph is replaced by `dependsOn` in the manifest.

export const GEN_START = "<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->";
export const GEN_END = "<!-- agents:generated:end -->";

const escapeRe = (s) => s.replace(/[.+^${}()|[\]\\/*?]/g, "\\$&");

/** Minimal glob: `**`, `*`, `?` and `{a,b}`. Brackets and parentheses are literal. */
export function globToRegExp(glob) {
  let re = "";
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i];
    if (c === "*") {
      if (glob[i + 1] === "*") {
        if (glob[i + 2] === "/") {
          re += "(?:.*/)?";
          i += 2;
        } else {
          re += ".*";
          i += 1;
        }
      } else re += "[^/]*";
    } else if (c === "?") re += "[^/]";
    else if (c === "{") {
      const end = glob.indexOf("}", i);
      if (end === -1) throw new Error(`Unclosed brace in glob: ${glob}`);
      re += `(?:${glob.slice(i + 1, end).split(",").map(escapeRe).join("|")})`;
      i = end;
    } else re += escapeRe(c);
  }
  return new RegExp(`^${re}$`);
}

export const isWildcard = (glob) => /[*?{]/.test(glob);

/** Exact paths always win; otherwise more literal characters means more specific. */
export function specificity(glob) {
  if (!isWildcard(glob)) return 1e6;
  return glob.replace(/\*\*\/?|\*|\?|\{[^}]*\}/g, "").length;
}

/**
 * `paths` must match at least one file. `planned` paths are claimed ahead of the code that will live there;
 * `check` fails once one of them matches, so the entry moves to `paths` and stays honest.
 */
export function compileManifest(manifest) {
  const ids = new Set();
  for (const d of manifest.domains) {
    if (!/^[a-z][a-z0-9-]*$/.test(d.id)) throw new Error(`Invalid domain id: ${d.id}`);
    if (ids.has(d.id)) throw new Error(`Duplicate domain id: ${d.id}`);
    ids.add(d.id);
  }
  const pattern = (planned) => (glob) => ({ glob, planned, re: globToRegExp(glob), score: specificity(glob) });
  return {
    ...manifest,
    ignoreRes: (manifest.ignore ?? []).map(globToRegExp),
    domains: manifest.domains.map((d) => ({
      ...d,
      guides: d.guides ?? [],
      keywords: d.keywords ?? [],
      validate: d.validate ?? [],
      dependsOn: d.dependsOn ?? [],
      contracts: d.contracts ?? [],
      patterns: [...(d.paths ?? []).map(pattern(false)), ...(d.planned ?? []).map(pattern(true))],
    })),
  };
}

/**
 * Resolves each file to exactly one owning domain (most specific pattern wins).
 * Returns { owners: Map<file, domainId>, unowned, ambiguous: [{file, domains}], patternHits: Map<"id\0glob", n> }.
 */
export function resolveOwnership(compiled, files) {
  const owners = new Map();
  const unowned = [];
  const ambiguous = [];
  const patternHits = new Map();
  for (const file of files) {
    if (compiled.ignoreRes.some((re) => re.test(file))) continue;
    let best = -1;
    let winners = [];
    for (const d of compiled.domains) {
      let domainBest = -1;
      for (const p of d.patterns) {
        if (!p.re.test(file)) continue;
        const key = `${d.id}\0${p.glob}`;
        patternHits.set(key, (patternHits.get(key) ?? 0) + 1);
        domainBest = Math.max(domainBest, p.score);
      }
      if (domainBest < 0) continue;
      if (domainBest > best) {
        best = domainBest;
        winners = [d.id];
      } else if (domainBest === best) winners.push(d.id);
    }
    if (winners.length === 0) unowned.push(file);
    else if (winners.length > 1) ambiguous.push({ file, domains: winners });
    else owners.set(file, winners[0]);
  }
  return { owners, unowned, ambiguous, patternHits };
}

export function splitCard(content) {
  const i = content.indexOf(GEN_START);
  if (i === -1) return { manual: content.trimEnd(), hasBlock: false };
  return { manual: content.slice(0, i).trimEnd(), hasBlock: true };
}

export function replaceBlock(content, block) {
  const start = content.indexOf(GEN_START);
  const end = content.indexOf(GEN_END);
  if (start === -1 || end === -1 || end < start) throw new Error("Generated markers missing or malformed");
  return content.slice(0, start) + block + content.slice(end + GEN_END.length);
}

// ---------- routing ----------

const STOP = new Set(["the", "and", "for", "with", "from", "into", "that", "this", "add", "fix", "make", "change", "update", "when", "should", "have", "new", "use", "not"]);

export function tokenize(text) {
  return text
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((w) => w.length >= 3 && !STOP.has(w));
}

/** Ranks domains for free text and/or paths. `owners` maps known files to domains. */
export function routeQuery(compiled, owners, args) {
  const scores = new Map(compiled.domains.map((d) => [d.id, { score: 0, why: new Set() }]));
  const bump = (id, n, why) => {
    const s = scores.get(id);
    s.score += n;
    s.why.add(why);
  };
  const text = ` ${args.join(" ").toLowerCase()} `;
  const words = tokenize(text);

  for (const arg of args) {
    if (!arg.includes("/") && !/\.[a-z]{2,4}$/i.test(arg)) continue;
    const norm = arg.replace(/^\.\//, "").replace(/\/$/, "");
    let matched = false;
    for (const [file, id] of owners) {
      if (file === norm || file.startsWith(`${norm}/`)) {
        bump(id, file === norm ? 20 : 2, `path ${norm}`);
        matched = true;
      }
    }
    if (!matched) {
      const owner = resolveOwnership(compiled, [norm]).owners.get(norm);
      if (owner) bump(owner, 10, `pattern ${norm}`);
    }
  }

  for (const d of compiled.domains) {
    for (const kw of d.keywords) {
      const k = kw.toLowerCase();
      const re = new RegExp(`(?:^|[^a-z0-9])${escapeRe(k)}(?:s|es)?(?:[^a-z0-9]|$)`);
      if (re.test(text)) bump(d.id, k.includes(" ") ? 5 : 3, `keyword "${kw}"`);
    }
    if (words.includes(d.id)) bump(d.id, 4, `domain "${d.id}"`);
  }

  return [...scores]
    .filter(([, s]) => s.score > 0)
    .sort((a, b) => b[1].score - a[1].score || a[0].localeCompare(b[0]))
    .map(([id, s]) => ({ id, score: s.score, why: [...s.why] }));
}

/** Keep explicit path owners even when keyword ranking favors another domain. */
export function routingPlan(compiled, owners, args) {
  const ranked = routeQuery(compiled, owners, args);
  const top = ranked[0]?.score ?? 0;
  const suggestions = ranked.filter((r) => r.score >= Math.max(3, top * 0.4)).slice(0, 4);
  const picked = ranked.filter((r) => suggestions.includes(r) || r.why.some((why) => /^(path|pattern) /.test(why)));
  const byId = new Map(compiled.domains.map((d) => [d.id, d]));
  const domains = picked.map((r) => ({ ...r, card: `agents/domains/${r.id}.md`, dependsOn: byId.get(r.id).dependsOn }));
  return {
    domains,
    read: [...new Set([...(compiled.alwaysRead ?? []), ...domains.map((d) => d.card), ...picked.flatMap((r) => byId.get(r.id).guides)])],
    multiDomain: picked.length > 1,
  };
}

// ---------- triage: direct vs orchestrate ----------

const TRACE_WORDS = /\b(debug|why|investigate|diagnos\w*|trace|root cause|crash|regression|bisect|explain)\b/i;

/** Count independent deliverables: list items, numbered steps, or clauses joined by ";"/"and also"/"plus"/"then". */
export function countDeliverables(request) {
  const items = request.match(/^\s*(?:[-*]|\d+[.)])\s+\S/gm)?.length ?? 0;
  if (items) return items;
  return request.split(/;|\band also\b|\bplus\b|\bthen\b/i).map((s) => s.trim()).filter((s) => s.length > 12).length;
}

/** Deterministic triage: small tasks and continuous traces stay direct; independent, domain-sized pieces get split. */
export function triage(request, plan, thresholds) {
  const domains = plan.domains ?? [];
  const deliverables = countDeliverables(request);
  const ids = new Set(domains.map((d) => d.id));
  const contracts = domains.reduce((n, d) => n + d.dependsOn.filter((x) => ids.has(x)).length, 0);
  const reasons = [];
  let score = 0;
  const add = (points, why) => {
    score += points;
    reasons.push(`${points > 0 ? "+" : ""}${points} ${why}`);
  };
  if (domains.length >= thresholds.domains) add(2, `${domains.length} domains touched`);
  else if (domains.length === 2) add(1, "2 domains touched");
  else add(-1, `${domains.length || "no confident"} domain match`);
  if (deliverables >= thresholds.deliverables) add(2, `${deliverables} separable deliverables`);
  if (TRACE_WORDS.test(request)) add(-2, "single continuous trace (debug/investigate) stays in one context");
  if (domains.length >= 2 && contracts === 0) add(1, "no contract edges between the domains (parallel-safe)");
  else if (contracts) reasons.push(`note: ${contracts} contract edge(s) between domains, so land contracts first`);
  const decision = score >= thresholds.score ? "ORCHESTRATE" : "DIRECT";
  return {
    decision,
    score,
    threshold: thresholds.score,
    reasons,
    breakdown: decision === "ORCHESTRATE" ? orderByContracts(domains).map((d) => ({ domain: d.id, card: d.card, dependsOn: d.dependsOn })) : [],
  };
}

/** Contracts first: a selected domain that another selected domain depends on lands before it. */
export function orderByContracts(domains) {
  const ids = new Set(domains.map((d) => d.id));
  const withDeps = domains.map((d) => ({ ...d, dependsOn: d.dependsOn.filter((x) => ids.has(x) && x !== d.id) }));
  const done = new Set();
  const out = [];
  while (out.length < withDeps.length) {
    const pending = withDeps.filter((d) => !done.has(d.id));
    const ready = pending.filter((d) => d.dependsOn.every((x) => done.has(x)));
    const unmet = (d) => d.dependsOn.filter((x) => !done.has(x)).length;
    const next = ready.length ? ready : [pending.reduce((a, b) => (unmet(b) < unmet(a) ? b : a))];
    for (const d of next) {
      out.push({ ...d, dependsOn: d.dependsOn.filter((x) => done.has(x)) });
      done.add(d.id);
    }
  }
  return out;
}

/** Domains that need re-checking when `changed` domains change: the changed ones plus everything that depends on them. */
export function affectedDomains(compiled, changed) {
  const out = new Set(changed);
  let grew = true;
  while (grew) {
    grew = false;
    for (const d of compiled.domains) {
      if (!out.has(d.id) && d.dependsOn.some((x) => out.has(x))) {
        out.add(d.id);
        grew = true;
      }
    }
  }
  return [...out].sort();
}
