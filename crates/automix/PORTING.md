# Porting record: Mint `services/mix-rs` into `mint-studio-automix`

Per [ADR 0005](../../docs/adr/0005-mint-code-reuse.md). Source: `~/mint/services/mix-rs` (branch `develop`, read only). Each ported file starts with a header comment naming its origin. Mint decided from audio (stems, notes, loudness); Studio's input is the analysis in the request (`bpm`, `key`, `energy`, `sections`), so the decisions are ported and the audio measurements are replaced.

| Studio file | Mint origin | Change |
| --- | --- | --- |
| `src/tune.rs` | `arrange.rs` (`speed`, `counts`, `common`), `order.rs` (`gap`) | tempo DP kept, with pins for locked songs; key agreement is a distance on the circle of fifths instead of note histograms; new `common_key` DP over shifts of ±2 |
| `src/order.rs` | `order.rs` (`Gap`, `force`, `gap`, `cost`, `curve`, `best`, `walk`) | `force` from energy and tempo; sung share from sections; Held-Karp walk up to 16 songs, then nearest neighbour with 2-opt (Mint returned the input order); seeded jitter |
| `src/pick.rs` | `arrange.rs` (`pick`, `Picks`) | windows scored from sections (voice, energy, chorus/drop, intro/outro) instead of stem loudness and notes |
| `src/arrange.rs` | `arrange.rs` (`Into`, `Change`, the scoring of swap, tease, drop and fade, `Stay`, `Bold`), `mash.rs` (shape of each change) | each change is expressed as per-stem rise/fall of one part per stem (the playhead of a deck cannot be moved by a part); landing search over bar-aligned windows |
| `src/facts.rs` | `song.rs` (bars, voice coverage), `grid.rs` (grid sanity) | sections instead of audio analysis; `grid_reliable` checks the beat interval against the tempo |
| `src/suggest.rs`, `src/preview.rs` | `order.rs` (`gap`), `arrange.rs` (the scoring of the next change, through `arrange::scores` without luck) | Studio's own ranking (score parts, Camelot relation, readable reason) and transition preview; they reuse the ported gap and change scoring so a suggestion and its preview agree |
| `src/rng.rs`, `src/clock.rs`, `src/plan.rs`, `src/validate.rs`, `src/compile.rs`, `src/types.rs` | none | Studio's own (SplitMix64, tempo-map clock, timeline and locks, validation, engine commands, serde types) |

## Not ported

- `words.rs` and lyric alignment: Studio has no lyrics in the analysis.
- From `arrange.rs`/`mash.rs`: the singer returning over a later song, thin filter, echo, swell, roll, shake, kick and the riff-intro jump. They need seeks inside a part or effects with no engine command.
- Mint's audio rendering, FFmpeg and job running: Studio plays through the engine.
