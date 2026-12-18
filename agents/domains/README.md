# Domain cards

Generated from [`agents/domains.json`](../domains.json) by `npm run agents:sync`. Start at [AGENTS.md](../../AGENTS.md).

| Domain | Covers |
| --- | --- |
| [`engine`](engine.md) | Rust audio engine: output, decks, clock, time-stretch, mixing and the engine command and event protocol. Reuses Mint's mix-rs |
| [`stems`](stems.md) | GPU/CPU stem splitting, model management and the per-track stem cache |
| [`hardware`](hardware.md) | MIDI/HID input, the controller mapping format, learn mode, hot-plug, sync devices and shipped mappings |
| [`plugin-host`](plugin-host.md) | Plugin runtime, manifests, permissions, lifecycle and the SourcePlugin contract |
| [`sources`](sources.md) | The Mint and Local-files source plugins: sign-in, library browsing, search, metadata and audio resolution |
| [`library`](library.md) | The DJ collection: SQLite store with track identity, crates, smart crates, tags, history, saved cues, loops, grids, edits, clips and sets, and the rekordbox XML codec and club export |
| [`analysis`](analysis.md) | Beat grid, key, sections, energy, loudness and three-band waveform data per track, cached and batched; DSP with the neural models of ADR 0006 when installed |
| [`control`](control.md) | The command registry every action goes through, the mint command-line tool and the MCP server for scripting and AI assistants |
| [`ui`](ui.md) | Tauri shell, React UI, docking workspace, settings and themes (Mint's look) |
| [`automix`](automix.md) | Ordering and arrangement of songs, from Mint's order.rs and arrange.rs, with manual editing |
| [`release`](release.md) | Packaging, signing, updates and CI for Windows, macOS and Linux |
| [`agent-tooling`](agent-tooling.md) | Manifest, cards, CLI, orchestration docs, skills, the contract-adjacent project documents (architecture, glossary, ADRs) and the repository root |
