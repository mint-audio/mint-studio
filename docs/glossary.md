# Glossary

One vocabulary for code, docs and agent briefs. Terms come from Mint's mix feature where one exists.

| Term | Meaning |
| --- | --- |
| **Source plugin** | An out-of-process plugin that supplies tracks: it browses, searches, describes tracks and resolves audio. Mint and Local files are the built-in ones. See [plugin API](plugin-api.md). |
| **Track** | One song with metadata and a resolvable audio location, identified by `(plugin id, track id)`. |
| **Deck** | A player slot that holds a loaded track, with its own transport, tempo, key shift, loops, cues and stems. Two or four. |
| **Stem** | One separated part of a track. Mint's four: `voice`, `drums`, `bass`, `rest` (shown as Vocals, Drums, Bass, Music). Split once per track and cached. See [stems](stems.md). |
| **Beat grid** | The track's beats and bars as times in seconds (Mint: `beats[]`), plus tempo and downbeat. Everything that must stay on the beat reads it. |
| **Clock** | The single time base. Parts, beats and the step grid share one clock; the engine's sample counter is the truth and the UI follows it. |
| **Sync** | Making a deck's tempo and phase follow the master clock or another deck. |
| **Scene** | (Automix) A named section of a mix timeline, starting at a time (`scenes[]`: `at`, `title`, `song`). Used by automix and the arrangement view. |
| **Lane** | (Automix) One stem of one song across the whole mix timeline, with its loudness shape (`lanes[]`: `song`, `part`, `look`). |
| **Arrangement** | Which songs and stems play when, produced by automix or edited by hand. See [automix](automix.md). |
| **Mix** | A finished or live sequence of songs. A *live set* plays on decks; an *automix* is an arrangement the engine plays. |
| **Studio / Booth** | The two workspaces over one engine. Studio is for preparing (library, analysis, editing, planning, export); Booth is for performing (big decks, mixer, effects, pad grid). Switching never interrupts audio. See [ADR 0007](adr/0007-studio-and-booth-hybrid.md). |
| **Master clock** | The engine's tempo and beat/bar counter that decks and clips sync to. It follows the master deck or runs free. |
| **Pad grid** | Eight rows by eight columns of pads, each holding a clip. One clip plays per row. Not the automix timeline: rows are not lanes. |
| **Clip** | A short piece of audio with a tempo and a length in beats, loaded on a pad and stretched to the master clock. Imported, or captured from a playing deck. |
| **Launch mode / quantize** | How a pad plays (loop, retrigger, one-shot, gate) and the grid line it waits for (off, beat, bar, 2 bars, 4 bars). |
| **Column launch** | Launching every loaded pad of one column together. |
| **Edit list / region** | A track's non-destructive arrangement: an ordered list of bar-snapped regions of the source that a deck plays instead of the track start to end. |
| **Slip** | The deck keeps counting underneath a loop, cue or reverse and returns to where it would have been. |
| **Library** | The collection database above the sources: tracks with stable identity, analysis, tags, cues and everything a DJ saves. See [library](library.md). |
| **Crate / smart crate** | A hand-ordered list of tracks / a list defined by rules that fills itself. |
| **History** | What was played, when and on which deck, grouped by session. |
| **Saved cue** | A hot cue, memory cue or loop stored with a track, with a name and colour. |
| **Analysis** | Beat grid, key, sections, energy, loudness and waveform data of a track, cached by content. See [analysis](analysis.md). |
| **Command registry** | The list of every action with a stable id, shared by menus, shortcuts, the CLI and the MCP server. See [control](control.md). |
| **Pad / hot cue** | A trigger on a controller or screen that fires a cue, loop, effect or stem action. |
| **Mapping** | A declarative file that connects a controller's MIDI/HID messages to Studio commands and back to its lights and displays. See [controller mapping](controller-mapping.md). |
| **Learn mode** | Capturing a control's message by touching it, to build or edit a mapping. |
| **Master / cue** | The audience output and the headphone pre-listen output. |
| **Engine** | The real-time Rust audio core. UI and plugins reach it only through its [command and event protocol](engine-protocol.md). |
| **Command / event** | A message into the engine / out of it. Never shared state. |
| **Plugin host** | The runtime that installs, permissions, starts, supervises and stops plugins. |
| **Extension point** | A kind of plugin the host accepts: source, mapping, effect, panel, theme, analyzer, stem model, export target. |
| **Manifest** | The JSON file that identifies a plugin and declares its version, extension points, permissions and auth. |
| **Capability** | A feature a plugin says it supports (`search`, `browse`, `resolve`); the UI adapts to what is declared. |
| **Permission** | A right the user grants a plugin (network hosts, folder access, keychain slot). |
| **Profile** | A named bundle of settings, layout, keymap and mapping choices. |
| **Layout** | A savable arrangement of docked UI panels. |
| **Theme tokens** | Named design values (colors, spacing, type) every UI part reads. See [DESIGN.md](../DESIGN.md). |
| **Domain** | An owned slice of the repository with a card in [agents/domains](../agents/domains/README.md). |
| **Contract** | A document plus schema that one domain owns and others consume. Changes land contract-first. |
