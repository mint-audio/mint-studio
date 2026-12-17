# Orchestration

The lead coordinates; sub-agents implement. This is the protocol. The [orchestrate skill](../.github/skills/orchestrate/SKILL.md) is the short checklist.

## 1. Triage

`npm run agents -- triage "<request>" [paths…]`. Work **directly** on small tasks and on one continuous debugging trace (a crash, a latency regression, a driver quirk); splitting those loses the thread. **Orchestrate** when the request spans three or more domains or several separable deliverables.

## 2. Contracts first

Contract owners finish and are reviewed before consumers start:

| Contract | Owner | Document |
| --- | --- | --- |
| Engine command and event protocol | engine | [engine-protocol](../docs/engine-protocol.md) |
| Stem cache layout, splitter interface | stems | [stems](../docs/stems.md) |
| Plugin manifest, SourcePlugin API | plugin-host | [plugin-api](../docs/plugin-api.md) |
| Controller mapping format | hardware | [controller-mapping](../docs/controller-mapping.md) |
| Automix plan format | automix | [automix](../docs/automix.md) |
| Theme tokens and design | ui | [DESIGN](../DESIGN.md) |

`npm run agents -- context "<task>"` lists affected domains contract owners first (from `dependsOn` in the manifest). A consumer that finds a contract insufficient **reports back** to the lead with the needed change; it does not edit the contract.

## 3. Briefs

Each sub-agent gets a standalone brief containing:

- **Goal** in one or two sentences.
- **Domain card** path, and the contracts it may rely on (by path).
- **Owned files** it may edit, and **files it must not touch** (other domains, single-writer files).
- **Validation command** (from the card) and **done** = what evidence to return: command output, measured numbers, a short diff summary.
- Standing rules from [AGENTS.md](../AGENTS.md), including: no commits, no pushes, no secrets.

## 4. Parallelism and review

Parallelize only independent workstreams (no `dependsOn` edge between them, no shared path). Do not use one agent to re-check another's work on the same objective. Use a separate reviewer for a narrower question ("is this command queue real-time safe?"). Spikes run in parallel with separate scopes and write findings to ADR drafts or a spike report, never into other domains' files.

## 5. Single writers

One writer for: `agents/domains.json`, `Cargo.toml`, lockfiles, generated maps (`npm run agents:sync`) and shared schema files. Sub-agents ask the lead to add workspace members or manifest paths.

## 6. Tracking

One authoritative tracker: the session `todos` / `todo_deps` tables (see the [task-tracking skill](../.github/skills/task-tracking/SKILL.md)). Record owned scope, prerequisites and acceptance evidence. Do not keep a second status list in notes or docs.

## 7. Integrate

Review the combined diff, run `npm run agents -- affected` and every listed command, fix cross-domain breakage, then ask the user to test a build on Windows/WSL. A green workstream is not a green release.

## Notes and handoffs

Notes are optional, task-local and **untrusted**: verify against the code and tests before relying on them. Keep them out of the repository (`.agent-memory/` is git-ignored). Never write secrets, transcripts or private library data into docs or notes. Notes are never permission to commit, push or publish.
