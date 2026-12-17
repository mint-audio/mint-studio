// Origin: ~/mint/services/analysis-rs/src/dsp.rs `estimate_key` (see PORTING.md). Changed: returns the tonic as a pitch
// class and the mode instead of names, Camelot and Open Key strings; the profiles, correlation and confidence are Mint's.
//! The key of a song from its summed chroma (Krumhansl–Kessler profiles).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Major,
    Minor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    /// Pitch class of the tonic: 0 is C, 9 is A.
    pub tonic: u8,
    pub mode: Mode,
    /// 0 to 0.85.
    pub confidence: f64,
}

fn rounded(n: f64) -> f64 {
    (n * 1_000_000.0 + 0.5).floor() / 1_000_000.0
}

/// `None` when too few pitch classes sound or no key stands out.
pub fn estimate_key(chroma: &[f64; 12]) -> Option<Key> {
    let sum: f64 = chroma.iter().sum();
    let normalized = chroma.map(|v| if sum != 0.0 { v / sum } else { 0.0 });
    if normalized.iter().filter(|&&v| v > 0.07).count() < 4 {
        return None;
    }
    let profiles = [[6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88], [6.33, 2.68, 3.52, 5.38, 2.6, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17]];
    let mut candidates = Vec::with_capacity(24);
    for (scale, profile) in profiles.iter().enumerate() {
        let mean = profile.iter().sum::<f64>() / 12.0;
        for root in 0..12 {
            let (mut dot, mut a, mut b) = (0.0, 0.0, 0.0);
            for i in 0..12 {
                let x = normalized[i] - 1.0 / 12.0;
                let y = profile[(i + 12 - root) % 12] - mean;
                dot += x * y;
                a += x * x;
                b += y * y;
            }
            let denominator = (a * b).sqrt();
            candidates.push((dot / if denominator == 0.0 { 1.0 } else { denominator }, scale, root));
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = candidates[0];
    let confidence = ((best.0 - candidates[1].0) * 2.0).clamp(0.0, 1.0) * best.0.max(0.0);
    if confidence < 0.08 {
        return None;
    }
    Some(Key { tonic: best.2 as u8, mode: if best.1 == 0 { Mode::Major } else { Mode::Minor }, confidence: rounded((confidence * 1.15).min(0.85)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_names_its_key_and_flat_chroma_none() {
        // A natural minor, tonic and fifth weighted.
        let mut chroma = [0.0; 12];
        for (pc, weight) in [(9, 3.0), (11, 1.0), (0, 1.5), (2, 1.0), (4, 2.0), (5, 1.0), (7, 1.0)] {
            chroma[pc] = weight;
        }
        let key = estimate_key(&chroma).expect("a key");
        assert_eq!((key.tonic, key.mode), (9, Mode::Minor));
        assert!(estimate_key(&[1.0; 12]).is_none());
        assert!(estimate_key(&[0.0; 12]).is_none());
    }
}
