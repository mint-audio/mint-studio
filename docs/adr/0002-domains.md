# ADR 0002: Initial domains and contract order

Status: **Accepted** (adjustable by a later ADR).

## Decision

Nine domains, defined in [agents/domains.json](../../agents/domains.json): `engine`, `stems`, `hardware`, `plugin-host`, `sources`, `ui`, `automix`, `release`, `agent-tooling`, as in the project brief, plus the dependency edges below. Edges mean "consumes the contracts of" and drive build order (contract owners first).

| Domain | Depends on |
| --- | --- |
| stems, plugin-host, agent-tooling | none |
| engine | stems (cache layout) |
| hardware, automix | engine (protocol) |
| sources | plugin-host |
| ui | engine, plugin-host, hardware, stems, automix, sources |
| release | ui |

Single writers: `agents/domains.json`, `Cargo.toml`, lockfiles, generated maps, shared schemas. `agent-tooling` also owns project-wide documents (architecture, glossary, ADRs) and the repository root files, so the lead is their only writer.

## Consequences

Contracts land in this order: stems cache layout, plugin manifest and SourcePlugin, engine protocol, mapping format, automix plan, theme tokens. Directories not yet scaffolded are `planned` in the manifest and move to `paths` when code lands; `agents:check` enforces that.
