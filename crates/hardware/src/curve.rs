//! The value pipeline's curve stage. All functions map 0..=1 onto 0..=1.

use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Curve {
    #[default]
    Linear,
    /// Logarithmic shape: rises fast, flattens towards the end (`log10(1 + 9t)`). Used for meters.
    Log,
    /// Exponential shape, the inverse of `Log`: slow start (`(10^t - 1) / 9`). Used for audio-taper faders.
    Exp,
    /// Linear on each side of a snapped middle: the middle of travel reads as the centre value.
    Detent,
}

impl Curve {
    /// `detent` is the snap half-width and `centre` the curve's value at the middle of travel (both only used by `Detent`).
    pub fn apply(self, t: f64, detent: f64, centre: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Log => (1.0 + 9.0 * t).log10(),
            Self::Exp => (10f64.powf(t) - 1.0) / 9.0,
            Self::Detent => piecewise(t, detent, centre),
        }
    }
}

/// Linear from 0 up to `centre` at the snap region and from `centre` to 1 above it; the snap region itself is `centre`.
fn piecewise(t: f64, half_width: f64, centre: f64) -> f64 {
    let d = t - 0.5;
    if d.abs() <= half_width {
        centre
    } else if d < 0.0 {
        centre * t / (0.5 - half_width)
    } else {
        centre + (1.0 - centre) * (t - 0.5 - half_width) / (0.5 - half_width)
    }
}

/// Collapses `centre ± half_width` onto the centre and rescales the rest of the travel to stay continuous.
pub fn around_centre(t: f64, half_width: f64) -> f64 {
    let d = t - 0.5;
    if d.abs() <= half_width {
        return 0.5;
    }
    0.5 + d.signum() * (d.abs() - half_width) / (0.5 - half_width) * 0.5
}

/// Collapses `0..=width` onto 0 and rescales the rest of the travel.
pub fn from_start(t: f64, width: f64) -> f64 {
    if t <= width {
        0.0
    } else {
        (t - width) / (1.0 - width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_keep_endpoints_and_log_exp_are_inverse() {
        for curve in [Curve::Linear, Curve::Log, Curve::Exp, Curve::Detent] {
            assert!(curve.apply(0.0, 0.04, 0.5).abs() < 1e-12);
            assert!((curve.apply(1.0, 0.04, 0.5) - 1.0).abs() < 1e-12);
        }
        for t in [0.1, 0.35, 0.8] {
            assert!((Curve::Exp.apply(Curve::Log.apply(t, 0.0, 0.5), 0.0, 0.5) - t).abs() < 1e-12);
        }
    }

    #[test]
    fn detent_snaps_the_middle_and_stays_continuous() {
        assert_eq!(Curve::Detent.apply(0.52, 0.04, 0.5), 0.5);
        assert!((Curve::Detent.apply(0.54, 0.04, 0.5) - 0.5).abs() < 1e-12);
        assert!(Curve::Detent.apply(0.6, 0.04, 0.5) > 0.5);
        let third = 2.0 / 3.0;
        assert_eq!(Curve::Detent.apply(0.5, 0.04, third), third);
        assert!((Curve::Detent.apply(0.54, 0.04, third) - third).abs() < 1e-12 && (Curve::Detent.apply(0.46, 0.04, third) - third).abs() < 1e-12);
        assert!((Curve::Detent.apply(1.0, 0.04, third) - 1.0).abs() < 1e-12);
    }
}
