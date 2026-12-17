---
name: orchestrate
description: Coordinate a large or cross-domain Mint Studio change with independent owners, contracts first.
---

# Coordinate work

1. `npm run agents -- triage "<request>" [paths…]`. One continuous debugging trace or a small task: work directly.
2. `npm run agents -- context "<request>"`: domains, contracts and validation, contract owners first.
3. Record each workstream in the session tracker ([task-tracking](../task-tracking/SKILL.md)) with owned scope, prerequisites and acceptance evidence.
4. Land and review contract owners first. Then start only independent workstreams in parallel.
5. Give every sub-agent a standalone brief: goal, domain card, contracts it may rely on, owned files, files it must not touch, validation command, "done" with evidence. A sub-agent needing another domain's contract changed reports back.
6. Single writer for `agents/domains.json`, `Cargo.toml`, lockfiles, generated maps and shared schemas.
7. Integrate: review the combined diff, `npm run agents -- affected`, run every command it lists, fix cross-domain breakage.
8. Ask the user to test a build locally. Do not commit, push, publish or deploy unless the user asks.

Full protocol: [agents/orchestration.md](../../../agents/orchestration.md).
