// Origin: ~/mint/services/mix-rs/src/audio.rs (see PORTING.md). Only the sound type and analysis rate are kept: Mint's
// FFmpeg decode/encode and Opus packing belong to Mint's server, Studio decodes the stem cache in the engine.
//! Sound as the mix code sees it.

/// The rate the beat finding and the offline stretch work at.
pub const RATE: usize = 44_100;

/// Two channels, left then right.
pub type Stereo = [Vec<f32>; 2];
