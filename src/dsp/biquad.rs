//! RBJ "Audio EQ Cookbook" biquads, transposed direct form II, f64 state.
//!
//! f64 keeps low-frequency filters (20-60 Hz at 48-192 kHz) numerically
//! stable; on Apple Silicon f64 multiply-add costs the same as f32.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Kind {
    #[default]
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    Notch,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Peak, Kind::LowShelf, Kind::HighShelf, Kind::LowPass, Kind::HighPass, Kind::Notch];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Peak => "Peak",
            Kind::LowShelf => "Low Shelf",
            Kind::HighShelf => "High Shelf",
            Kind::LowPass => "Low Pass",
            Kind::HighPass => "High Pass",
            Kind::Notch => "Notch",
        }
    }

    pub fn index(self) -> usize {
        Kind::ALL.iter().position(|k| *k == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Kind {
        Kind::ALL.get(i).copied().unwrap_or(Kind::Peak)
    }

    /// Whether the gain parameter changes this filter's response.
    pub fn uses_gain(self) -> bool {
        matches!(self, Kind::Peak | Kind::LowShelf | Kind::HighShelf)
    }
}

pub const MIN_FREQ: f64 = 10.0;
pub const MIN_Q: f64 = 0.1;
pub const MAX_Q: f64 = 24.0;
pub const MAX_GAIN: f64 = 24.0;

/// Clamp parameters into a range where the filter is guaranteed stable and
/// well-conditioned for sample rate `fs`. Non-finite input becomes neutral.
pub fn validate(freq: f64, gain_db: f64, q: f64, fs: f64) -> (f64, f64, f64) {
    let nyq_safe = fs * 0.45;
    let f = if freq.is_finite() { freq.clamp(MIN_FREQ, nyq_safe.max(MIN_FREQ)) } else { 1000.0 };
    let g = if gain_db.is_finite() { gain_db.clamp(-MAX_GAIN, MAX_GAIN) } else { 0.0 };
    let q = if q.is_finite() { q.clamp(MIN_Q, MAX_Q) } else { 0.707 };
    (f, g, q)
}

/// Normalised coefficients (a0 = 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Coeffs {
    pub const IDENTITY: Coeffs = Coeffs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    pub fn new(kind: Kind, freq: f64, gain_db: f64, q: f64, fs: f64) -> Coeffs {
        let (f, g, q) = validate(freq, gain_db, q, fs);
        let w0 = 2.0 * PI * f / fs;
        let (sn, cs) = w0.sin_cos();
        let alpha = sn / (2.0 * q);
        let a = 10f64.powf(g / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            Kind::Peak => (1.0 + alpha * a, -2.0 * cs, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cs, 1.0 - alpha / a),
            Kind::LowShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cs + k),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cs),
                    a * ((a + 1.0) - (a - 1.0) * cs - k),
                    (a + 1.0) + (a - 1.0) * cs + k,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cs),
                    (a + 1.0) + (a - 1.0) * cs - k,
                )
            }
            Kind::HighShelf => {
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cs + k),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cs),
                    a * ((a + 1.0) + (a - 1.0) * cs - k),
                    (a + 1.0) - (a - 1.0) * cs + k,
                    2.0 * ((a - 1.0) - (a + 1.0) * cs),
                    (a + 1.0) - (a - 1.0) * cs - k,
                )
            }
            Kind::LowPass => ((1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
            Kind::HighPass => ((1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
            Kind::Notch => (1.0, -2.0 * cs, 1.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
        };
        Coeffs { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    /// Magnitude response in dB at `freq` Hz, evaluated from the coefficients.
    pub fn magnitude_db(&self, freq: f64, fs: f64) -> f64 {
        let w = 2.0 * PI * freq / fs;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        // H(e^jw) = (b0 + b1 e^-jw + b2 e^-2jw) / (1 + a1 e^-jw + a2 e^-2jw)
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        let num = nr * nr + ni * ni;
        let den = (dr * dr + di * di).max(1e-300);
        10.0 * (num / den).max(1e-30).log10()
    }

    #[cfg(test)]
    /// Poles strictly inside the unit circle (|a2| < 1 and |a1| < 1 + a2).
    pub fn is_stable(&self) -> bool {
        self.a2.abs() < 1.0 && self.a1.abs() < 1.0 + self.a2
    }
}

/// Stereo filter state (TDF-II).
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    z1: [f64; 2],
    z2: [f64; 2],
}

impl State {
    #[inline(always)]
    pub fn tick(&mut self, c: &Coeffs, ch: usize, x: f64) -> f64 {
        let y = c.b0 * x + self.z1[ch];
        self.z1[ch] = c.b1 * x - c.a1 * y + self.z2[ch];
        self.z2[ch] = c.b2 * x - c.a2 * y;
        y
    }

    /// Run a block in place on both channels.
    #[inline]
    pub fn run(&mut self, c: &Coeffs, l: &mut [f64], r: &mut [f64]) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            *a = self.tick(c, 0, *a);
            *b = self.tick(c, 1, *b);
        }
        // Flush denormals that can build up in silence.
        for ch in 0..2 {
            if self.z1[ch].abs() < 1e-25 {
                self.z1[ch] = 0.0;
            }
            if self.z2[ch].abs() < 1e-25 {
                self.z2[ch] = 0.0;
            }
        }
    }

    pub fn reset(&mut self) {
        *self = State::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_gain_at_center() {
        for fs in [44100.0, 48000.0, 96000.0] {
            let c = Coeffs::new(Kind::Peak, 1000.0, 6.0, 1.0, fs);
            assert!((c.magnitude_db(1000.0, fs) - 6.0).abs() < 0.01);
            assert!(c.magnitude_db(20.0, fs).abs() < 0.1);
            assert!(c.is_stable());
        }
    }

    #[test]
    fn shelves_reach_gain() {
        let fs = 48000.0;
        let ls = Coeffs::new(Kind::LowShelf, 100.0, 8.0, 0.707, fs);
        assert!((ls.magnitude_db(15.0, fs) - 8.0).abs() < 0.2);
        assert!(ls.magnitude_db(5000.0, fs).abs() < 0.1);
        let hs = Coeffs::new(Kind::HighShelf, 6000.0, -5.0, 0.707, fs);
        assert!((hs.magnitude_db(20000.0, fs) + 5.0).abs() < 0.3);
        assert!(hs.magnitude_db(100.0, fs).abs() < 0.1);
    }

    #[test]
    fn pass_and_notch() {
        let fs = 48000.0;
        let lp = Coeffs::new(Kind::LowPass, 1000.0, 0.0, 0.707, fs);
        assert!((lp.magnitude_db(1000.0, fs) + 3.01).abs() < 0.05);
        assert!(lp.magnitude_db(10000.0, fs) < -35.0);
        let hp = Coeffs::new(Kind::HighPass, 1000.0, 0.0, 0.707, fs);
        assert!(hp.magnitude_db(100.0, fs) < -35.0);
        let n = Coeffs::new(Kind::Notch, 1000.0, 0.0, 5.0, fs);
        assert!(n.magnitude_db(1000.0, fs) < -60.0);
    }

    #[test]
    fn validation_keeps_every_filter_stable() {
        let fs = 44100.0;
        for kind in Kind::ALL {
            for f in [-5.0, 0.0, 1.0, 25.0, 1000.0, 22050.0, 90000.0, f64::NAN] {
                for q in [0.0, 0.01, 0.7, 50.0, f64::INFINITY] {
                    for g in [-100.0, -12.0, 0.0, 12.0, 100.0] {
                        let c = Coeffs::new(kind, f, g, q, fs);
                        assert!(c.is_stable(), "{kind:?} f={f} q={q} g={g} -> {c:?}");
                        assert!(c.b0.is_finite() && c.b1.is_finite() && c.b2.is_finite());
                    }
                }
            }
        }
    }

    #[test]
    fn time_domain_matches_response() {
        // Steady-state sine through a peak filter matches magnitude_db.
        let fs = 48000.0;
        let c = Coeffs::new(Kind::Peak, 250.0, 9.0, 1.4, fs);
        let mut st = State::default();
        let n = 48000;
        let mut l: Vec<f64> = (0..n).map(|i| (2.0 * PI * 250.0 * i as f64 / fs).sin()).collect();
        let mut r = l.clone();
        st.run(&c, &mut l, &mut r);
        let peak = l[n / 2..].iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!((20.0 * peak.log10() - 9.0).abs() < 0.05);
    }
}
