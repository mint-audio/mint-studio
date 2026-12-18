# Agent tooling and project docs (`agent-tooling`)

> Manifest, cards, CLI, orchestration docs, skills, the contract-adjacent project documents (architecture, glossary, ADRs) and the repository root.

## Boundaries

- Owns `agents/`, `scripts/agents/`, `.github/skills/`, `AGENTS.md`, the root files, and the project-wide documents `docs/architecture.md`, `docs/glossary.md` and `docs/adr/`.
- Ported from Mint's agent tooling; the JS import graph is replaced by `dependsOn` in the manifest.

## Invariants

- The manifest is the source of truth; cards' generated blocks and the AGENTS.md routing table come only from `npm run agents:sync`.
- `npm run agents:check` fails on unowned or ambiguous files, stale generated output, dead patterns, planned paths that now exist, dependency cycles and broken links.
- The lead is the single writer of the manifest.

## Entry points and gotchas

- `npm run agents -- owner <path>`, `affected`, `route`, `context`, `triage`, `map <domain>`.
- Orchestration protocol: `agents/orchestration.md`.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** Manifest, cards, CLI, orchestration docs, skills, the contract-adjacent project documents (architecture, glossary, ADRs) and the repository root
- **Depends on (their contracts land first):** none
- **Depended on by:** none
- **Read before editing:** [agents/orchestration.md](../orchestration.md), [docs/glossary.md](../../docs/glossary.md)
- **Contracts owned:** Shared glossary ([docs/glossary.md](../../docs/glossary.md))

### Owned files (43)

- `./` `.gitattributes`, `.gitignore`, `AGENTS.md`, `Cargo.toml`, `README.md`, `package.json`
- `.github/skills/orchestrate/` `SKILL.md`
- `.github/skills/task-tracking/` `SKILL.md`
- `.github/workflows/` `agents.yml`
- `agents/` `README.md`, `domains.json`, `engineering.md`, `orchestration.md`, `product-decisions.md`
- `agents/domains/` `README.md`, `agent-tooling.md`, `analysis.md`, `automix.md`, `control.md`, `engine.md`, `hardware.md`, `library.md`, `plugin-host.md`, `release.md`, `sources.md`, `stems.md`, `ui.md`
- `docs/` `architecture.md`, `glossary.md`, `milestones.md`, `mint-core-requirements.md`
- `docs/adr/` `0001-architecture.md`, `0002-domains.md`, `0003-audio-backend.md`, `0004-stem-providers.md`, `0005-mint-code-reuse.md`, `0006-neural-beat-and-key-analysis.md`, `0007-studio-and-booth-hybrid.md`, `README.md`
- `scripts/agents/` `cli.mjs`, `lib.mjs`, `lib.test.mjs`
- `scripts/contracts/` `check.mjs`

### Planned paths (claimed, not yet scaffolded)

- `Cargo.lock`

### Validate

```bash
npm run agents:check
npm run test:agents
```

<!-- agents:generated:end -->
