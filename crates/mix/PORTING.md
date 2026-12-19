# Porting record: Mint `services/mix-rs` into `mint-studio-mix`

Per [ADR 0005](../../docs/adr/0005-mint-code-reuse.md). Sources: `~/mint/services/mix-rs` and, for the analysis, `~/mint/services/analysis-rs` (branch `develop`, read only). Each ported file starts with a header comment naming its origin.

| Studio file | Mint origin | Change |
| --- | --- | --- |
| `src/grid.rs` | `src/grid.rs` | `Onsets` places a hit `ONSET_LAG` (¾ of the window) into its window, not at its middle: Mint's grids sat 4.5 to 6 ms before the hits; new `Grid::beats` keeps a first beat less than half a hop before 0 s, at 0 s |
| `src/filter.rs` | `src/filter.rs` | none (header only) |
| `src/stretch.rs` | `src/stretch.rs` | the FFI is wrapped in the public `Stretcher` for streaming use by the engine; `play` uses it; `Stretcher::set_transpose` is new |
| `src/track.rs` | `src/track.rs` | only the stem order and the beat <-> sample mapping (`at`, `beat`) kept as `BeatMap`; works with short beat lists |
| `src/audio.rs` | `src/audio.rs` | only `Stereo` and `RATE`; FFmpeg decode/encode and Opus packing stay in Mint |
| `src/lib.rs` | `src/lib.rs` | module list only; Mint's job runner dropped |
| `build.rs` | `build.rs` | none (header only) |
| `src/analysis.rs` | mix-rs `src/song.rs` (`Song::of`, `first_of_bar`, `lower`); analysis-rs `src/v3/mod.rs` (key chroma sum) | public `analyse(sound, voice)` returns the engine beat grid (beats, bpm, downbeat index, bar), `trust`, key, energy and sections in track beats; `first_of_bar` sums the bass onset over each hit, not its peak (where a hit falls between frames faked a 3/4 bar), takes the chroma only of blocks whose window ends before the next beat, votes only over the tracked beats (not a silent intro or tail) and scales each beat of the bar by its own spread from bar to bar; new: `settle` (refits half a beat later, at 2/3 and 4/3 of the period and, above 180 bpm, at twice it, and keeps the grid whose lines meet clearly stronger onsets and bass onsets together, within 70–180 bpm: offbeat hi-hats and eighth-note riffs no longer pull the grid off the kick), track energy, section kinds and `has_voice` |
| `src/analysis/frontend.rs` | analysis-rs `src/v3/frontend.rs` | takes mono f32 samples instead of a byte stream; Chromaprint input and model excerpts dropped; new `chroma_span` (the seconds a block's chroma hears) |
| `src/analysis/rhythm.rs` | analysis-rs `src/v3/rhythm.rs` | tempo score adds `0.25 * ac[lag / 2]` (fewer beats 3/2 apart on electronic music); beats slower than 88 bpm whose halfway points carry at least a third of their onset strength are tracked again at double time (174 bpm was found at 87); a beat's bass accent sums its onset frames instead of taking the peak |
| `src/analysis/sections.rs` | analysis-rs `src/v3/sections.rs` | none (header only) |
| `src/analysis/key.rs` | analysis-rs `src/dsp.rs` `estimate_key` | returns tonic pitch class and mode, not names / Camelot / Open Key strings |
| `vendor/` | `vendor/` | copied whole with `LICENSE-signalsmith-stretch.txt` and `LICENSE-signalsmith-linear.txt`; `shim.cpp` gains `mint_stretch_transpose` |

## Not ported

- `order.rs`, `arrange.rs`, `mash.rs`: automix domain.
- `song.rs` beyond its analysis (`Song` itself), `words.rs`: automix. The rest of the analysis part of `track.rs` (`Track::of`, bars, notes, tuning) goes with it.
- analysis-rs beyond the files above: its lease/job/database code, Chromaprint, the ONNX models (`v3/ml.rs`), the v2 descriptors and Mint's `attributes` (whose energy needs the v2 arousal classifier); Studio's energy is a simpler rule, documented on `Analysis::energy`.
- `mint-analysis-lease` as a crate: only the analysis files above are copied; the engine still receives a deck's beat grid in `deck.load`.
