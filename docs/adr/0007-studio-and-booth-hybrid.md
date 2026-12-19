# ADR 0007: Studio and Booth, the DJ and clip-launching hybrid

Status: Accepted (user request, 2026-12-17). This is the build plan; each wave updates the status table at the end.

## Context

Mint Studio today is a two-deck stem DJ app. The user wants the hybrid nobody has finished: rekordbox's deck and library workflow joined to LoopCraft's clip launching and scripting, in one engine with one clock, with a clean split between preparing and performing. Research for this ADR (rekordbox, LoopCraft, Serato, Traktor, VirtualDJ, djay, Mixxx, Engine DJ, Ableton) and a map of every domain found:

- No library: nothing but the stem cache survives a restart. No crates, tags, ratings, history, saved cues, grids or key.
- No clip or sampler voices, no master clock apart from decks, no effects UI, two decks in the UI although the engine has four.
- Analysis is tempo-only DSP inside the app shell, re-run on every load. `crates/analysis` (ADR 0006) does not exist.
- A fresh install cannot split a song: models and the ONNX runtime are installed by a CLI only.
- The engine refuses to start without an output device.
- No export of any kind for club gear.

## Decision

### Product shape

One engine, one clock, two workspaces over the same state:

- **Studio** (prepare): library management, analysis, beat grid and cue editing, the track editor (edit-on-deck), clip preparation, set planning with a timeline, export.
- **Booth** (perform): large fixed-position decks and waveforms, mixer, effects, the pad grid, a slim library. No dialogs, no editing chrome, hold-to-confirm for anything that could stop the music. Switching is one explicit gesture and never interrupts audio.

### What gets built

| # | Capability | Owner | Notes |
| --- | --- | --- | --- |
| 1 | **Master clock**: tempo and beat/bar counter that is not a deck; follows the master deck or runs free; tap and nudge | engine | Decks and clips sync to it |
| 2 | **Pad grid** (clip matrix): 8 rows by 8 columns of clips, quantized launch (off, beat, bar, 2, 4 bars), launch modes loop, retrigger, one-shot, gate; one queued clip per row; column launch; quantized stop | engine | Clips are stretched to the clock ahead of the callback |
| 3 | **Clip capture**: grab the last N bars of any stem combination from a playing deck into a pad, already on the clock | engine + library | The differentiator no rival has |
| 4 | **Edit-on-deck**: a non-destructive edit list per track (cut, repeat, reorder, extend by bar-snapped regions) that the deck plays live; saved with the track; renderable to a file | engine + library + ui | Highest engine risk; lands after the clock |
| 5 | Quantized seek and beat jump, slip mode, reverse/censor, saved loops, beat grid edits, auto-gain from loudness, silent start with no device | engine | Removes today's `unsupported_command` answers where feasible |
| 6 | **Effects**: more units (delay, reverb, flanger, phaser, bit crush, gate, filter sweep, echo-out release), beat-synced parameters, a master bus slot, a parameter catalog the UI can render | engine | Per-stem routing already exists |
| 7 | **Analysis crate**: key, beat grid with trust, sections (intro/verse/build/drop/break/outro), energy, loudness (LUFS), three-band waveform data available before stems; cached per track; batch queue | analysis (new) | DSP first; neural models of ADR 0006 used when installed |
| 8 | **Library**: SQLite collection with stable content identity, crates and folders, smart crates (rules), tags, rating, colour, comment, history, saved cues and loops with names and colours, grid overrides, edits, clips, sets | library (new) | Sits above source plugins |
| 9 | **rekordbox XML import and export**, and "Export for club" (files, XML, rendered edits to a folder or USB stick with a report) | library | Direct CDJ database writing is out of scope, see below |
| 10 | **Suggestions**: rank next tracks by key, tempo, energy and vocal fit; expose the scoring | automix | Feeds the library browser and the CLI |
| 11 | **Controller mapping 1.1**: pad colours and blink, pad modes, pad grid and clock controls, commands (load, browse), a documented grid controller | hardware | No guessed numbers: only published charts |
| 12 | **Command registry, CLI and MCP server**: every action has an id; `mint` CLI for library, analysis, stems, crates, suggestions, export and offline render; MCP tools over the same registry | control (new) | Scriptable and AI-native |
| 13 | **UI**: Studio and Booth workspaces, library panel, pad grid, track editor, effects, four decks, set timeline, history, first-run setup that installs models, export dialog, waveform rendering that scales | ui | DESIGN.md first |
| 14 | First-run provisioning in the app (models, runtime, benchmark, licence consent) | stems + ui | Stems exposes it; UI shows it |
| 15 | Source metadata: genre, year, label, comment, artwork, content hash; indexed local files with a watcher | plugin-host + sources | Additive |

### Order of work

1. **Contracts** (documents and schemas only, in parallel, then one review): engine protocol 1.2, library, analysis, controller mapping 1.1, control, automix suggestions, plugin API additions, stems provisioning commands, DESIGN.md.
2. **Foundations** (code, one writer per domain, in parallel): engine clock and pad grid and small commands; library store and rekordbox codec; analysis crate; hardware; plugin-host and sources; automix; stems.
3. **Engine edit list and capture**, **CLI and MCP**, and the **app shell glue** (Tauri commands for everything above).
4. **UI** in slices: modes and shell, library, pad grid, editor, effects and four decks, set timeline, setup and export.
5. **Integration**: combined validation, adversarial review per domain, visual check in a browser against the mock bridges, CI green on three platforms, installers.

The lead is the single writer for `agents/domains.json`, `Cargo.toml`, lockfiles and the glossary.

### New domains

- `library`: `crates/library/**`, `docs/library.md`, `schemas/library-*.schema.json`, `schemas/rekordbox-*.schema.json`.
- `analysis`: `crates/analysis/**`, `docs/analysis.md`, `schemas/analysis-*.schema.json`. This moves `crates/analysis` out of the engine domain (amending ADR 0006) so the engine owner is not the bottleneck; `crates/mix` stays with engine and analysis depends on it.
- `control`: `crates/control/**`, `apps/cli/**`, `docs/control.md`, `schemas/control-*.schema.json`.

### Words

"Lane" and "scene" already mean automix things. The pad grid uses **row**, **column**, **pad**, **clip** and **column launch**. The glossary gains: Studio, Booth, master clock, pad grid, clip, launch mode, quantize, edit list, region, crate, smart crate, history, saved cue, slip.

## Out of scope, and why

- **Writing CDJ databases directly** (`export.pdb`, ANLZ, OneLibrary). The formats are undocumented, firmware-sensitive and untestable without players, and OneLibrary is encrypted. rekordbox XML plus files is the supported route; the user finishes the stick in rekordbox.
- **Hosting VST3/CLAP instruments, piano roll and step sequencer.** That is a second product. The pad grid plays audio clips; effect plugins stay a later ADR behind the existing out-of-process plugin host.
- **Vinyl-accurate scratching.** Needs a low-latency read path and hardware to tune against. Jog nudge (pitch bend) is in scope.
- **Ableton Link.** Later ADR; the master clock is designed so Link can drive it.

## Risks

- ADR 0005's condition is still open: Mint's owners have not confirmed the licence for the ported code, and the repository is now public at the user's choice. That needs resolving by the user.
- Model licences (ADR 0004, 0006) are still unverified; first-run asks for consent.
- The edit list changes the deck's position model. It lands behind tests that prove a deck without edits renders identical bytes.
- Nothing here has been heard on real hardware by an agent. The user tests builds.

## Status

| Wave | State |
| --- | --- |
| 1 Contracts | done: 9 contracts, 35 review findings fixed |
| 2 Foundations | done: engine clock, pad grid, clip capture, effects, analysis, library, rekordbox XML, suggestions, mapping 1.1, control registry |
| 3 Edit list, CLI, shell glue | done: edit-on-deck, `mint` CLI and MCP server, the app's control backend, jobs and offline render |
| 4 UI | done, with two QA rounds: Studio and Booth workspaces and every panel in 13; open layout decisions (Booth effects and tempo fader sizes, a compact Booth density for four decks at 1280 × 720, where the pad grid and Set go) wait on DESIGN.md |
| 5 Integration | in progress: workspace, shell, UI, contract and plugin suites pass on Linux. Open: songs without stems in automix (docs/automix.md rule 4), rendered edits of tracks without stems in the club export, a clip `follow_tempo` engine command, Linux runtime packs, and the hearing tests on real hardware |
