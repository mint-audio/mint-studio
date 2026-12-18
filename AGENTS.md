# Working on Mint Studio

Mint Studio is a standalone desktop DJ and mixing application for Windows, macOS and Linux, spun out of the mix feature of the Mint music server. It takes songs from pluggable sources, splits them into stems on the GPU, and mixes them on two to four decks with hardware controllers, effects, automix and recording. It looks like Mint and is modular: sources, mappings, effects, panels, themes and more are plugins DJs can swap and share.

Mint (`~/mint`, branch `develop`) is **reference only**. Read it, port from it with attribution in an ADR, never modify it, and never copy secrets, user data or private library content from it.

## Architecture in brief

Full detail: [docs/architecture.md](docs/architecture.md). Proposed in [ADR 0001](docs/adr/0001-architecture.md); spikes confirm or overturn it.

- **Tauri 2 shell, Rust core, React/TypeScript webview.** The audio thread never runs on the UI thread; they talk by message passing ([engine protocol](docs/engine-protocol.md)).
- **Engine** (cpal, signalsmith-stretch, Mint's `mix-rs` as a crate): decks, one clock, master and cue outputs.
- **Stems**: ONNX Runtime with CUDA, DirectML, CoreML or CPU chosen at runtime, cached per track.
- **Hardware**: midir and HID with declarative mapping files ([controller mapping](docs/controller-mapping.md)).
- **Plugins run out of process** behind a versioned manifest and permissions ([plugin API](docs/plugin-api.md)). Built-in sources (Mint, Local files) use the same API as third-party ones.
- **Look**: Mint's tokens and dark theme ([DESIGN.md](DESIGN.md)).

Use the words in the [glossary](docs/glossary.md) (deck, stem, scene, lane, beat grid, source plugin, mapping) in code, docs and briefs.

## Find the owner

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

| Domain | Covers |
| --- | --- |
| [`engine`](agents/domains/engine.md) | Rust audio engine: output, decks, clock, time-stretch, mixing and the engine command and event protocol. Reuses Mint's mix-rs |
| [`stems`](agents/domains/stems.md) | GPU/CPU stem splitting, model management and the per-track stem cache |
| [`hardware`](agents/domains/hardware.md) | MIDI/HID input, the controller mapping format, learn mode, hot-plug, sync devices and shipped mappings |
| [`plugin-host`](agents/domains/plugin-host.md) | Plugin runtime, manifests, permissions, lifecycle and the SourcePlugin contract |
| [`sources`](agents/domains/sources.md) | The Mint and Local-files source plugins: sign-in, library browsing, search, metadata and audio resolution |
| [`library`](agents/domains/library.md) | The DJ collection: SQLite store with track identity, crates, smart crates, tags, history, saved cues, loops, grids, edits, clips and sets, and the rekordbox XML codec and club export |
| [`analysis`](agents/domains/analysis.md) | Beat grid, key, sections, energy, loudness and three-band waveform data per track, cached and batched; DSP with the neural models of ADR 0006 when installed |
| [`control`](agents/domains/control.md) | The command registry every action goes through, the mint command-line tool and the MCP server for scripting and AI assistants |
| [`ui`](agents/domains/ui.md) | Tauri shell, React UI, docking workspace, settings and themes (Mint's look) |
| [`automix`](agents/domains/automix.md) | Ordering and arrangement of songs, from Mint's order.rs and arrange.rs, with manual editing |
| [`release`](agents/domains/release.md) | Packaging, signing, updates and CI for Windows, macOS and Linux |
| [`agent-tooling`](agents/domains/agent-tooling.md) | Manifest, cards, CLI, orchestration docs, skills, the contract-adjacent project documents (architecture, glossary, ADRs) and the repository root |

<!-- agents:generated:end -->

Answer "who owns this path?" with `npm run agents -- owner <path…>` and "what needs checking?" with `npm run agents -- affected`. For a task, `npm run agents -- context "<task>" [paths…]` returns the cards, contracts, validation commands and single-writer files. After adding, moving or removing files, run `npm run agents:sync` and `npm run agents:check`. The manifest, [agents/domains.json](agents/domains.json), is the source of truth.

## Standing rules

- **No technical debt.** Fix the cause. No temporary shims, TODOs standing in for decisions, or "later" code paths.
- **Delete unused code** instead of silencing warnings (`allow(dead_code)`, `_unused` renames, `eslint-disable`).
- **Surgical changes.** Touch only what the task needs; do not reformat or fix unrelated issues. Do fix bugs your change causes.
- **Contracts first.** Change a contract document and schema before its consumers, and keep them in step. Decisions go in short ADRs under [docs/adr/](docs/adr/).
- **One owner per path.** Edit only your domain's files. If you need another domain's contract changed, stop and report it; do not edit it.
- **Nobody commits, pushes, publishes or deploys without the user's say-so.** Delegation is not authorization.
- **Never write secrets, tokens, transcripts or private library data** into the repository, docs, notes, fixtures or logs. Tests use generated audio and fictional accounts.
- **Real numbers.** Report measured latency and split times from this machine, not estimates from reading code.
- The user tests locally (WSL here, a Windows desktop). Ask them to test a build rather than driving every UI test yourself.

## Large or cross-domain tasks

1. `npm run agents -- triage "<request>" [paths…]` decides **DIRECT** or **ORCHESTRATE**. Small tasks and one continuous debugging trace stay direct.
2. Land contracts first, review them, then build consumers. `triage` and `context` order domains contract owners first.
3. Give each sub-agent a standalone brief: goal, domain card, contracts it may rely on, files it owns, files it must not touch, validation command, and "done" with evidence.
4. Single writer for `agents/domains.json`, lockfiles, generated maps and shared schema files.
5. Integrate: review the combined diff, run combined validation, fix cross-domain breakage. A green workstream is not a green release.

Read [agents/orchestration.md](agents/orchestration.md) and use the [orchestrate](.github/skills/orchestrate/SKILL.md) and [task-tracking](.github/skills/task-tracking/SKILL.md) skills.

## Contract documents

[docs/architecture.md](docs/architecture.md) · [docs/plugin-api.md](docs/plugin-api.md) · [docs/engine-protocol.md](docs/engine-protocol.md) · [docs/controller-mapping.md](docs/controller-mapping.md) · [docs/stems.md](docs/stems.md) · [docs/automix.md](docs/automix.md) · [DESIGN.md](DESIGN.md) · [docs/glossary.md](docs/glossary.md) · [docs/adr/](docs/adr/)
