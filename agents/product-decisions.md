# Product decisions

Mint Studio is a performance tool first: a DJ must trust it on stage. Scope for the MVP:

1. App shell in Mint's look, plugin host, settings and library browser.
2. Mint and Local-files source plugins.
3. GPU-accelerated stem splitting, cached per track.
4. Two decks (extendable to four): beat grid, sync, key and tempo, per-stem faders and kills, loops, cues, effects, master and cue outputs.
5. One real controller mapped end to end, plus MIDI learn.
6. Automix reusing Mint's ordering and arrangement, with manual editing.
7. Record and export.

Out of the MVP: CLAP/VST3 hosting, streaming-service sources beyond Mint, video, mobile. Extension points are designed now ([plugin API](../docs/plugin-api.md)) so these arrive as plugins later.

Choices that change scope, domains or architecture are recorded as ADRs in [docs/adr](../docs/adr/README.md). The design contract is [DESIGN.md](../DESIGN.md).
