// Origin: ~/mint/services/mix-rs/src/lib.rs (see PORTING.md); Mint's job runner is not kept, `analysis` is added.
//! The sound of a mix: song analysis (tempo, beat grid, key, energy, sections), beat grids, time-stretch and the knobs of
//! a DJ's mixer, extracted from Mint's mix-rs and analysis-rs.
//!
//! `order`, `arrange`, `mash`, `words` and the rest of `song` belong to the automix domain and are not here.
pub mod analysis;
pub mod audio;
pub mod filter;
pub mod grid;
pub mod stretch;
pub mod track;
