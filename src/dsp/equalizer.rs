//! 10-band graphic EQ, quick tone controls and the parametric filter list.

use super::biquad::Kind;
use serde::{Deserialize, Serialize};

/// Graphic EQ centre frequencies (octave spaced).
pub const BANDS: [f64; 10] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// One-octave bandwidth.
pub const BAND_Q: f64 = 1.41;
pub const BAND_RANGE: f64 = 12.0;
pub const MAX_FILTERS: usize = 16;

/// Quick "Midrange" and "Treble" controls.
pub const MID_FREQ: f64 = 1000.0;
pub const MID_Q: f64 = 0.7;
pub const TREBLE_FREQ: f64 = 6000.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub enabled: bool,
    pub kind: Kind,
    pub freq: f64,
    pub gain: f64,
    pub q: f64,
}

impl Default for Filter {
    fn default() -> Self {
        Filter { enabled: true, kind: Kind::Peak, freq: 1000.0, gain: 0.0, q: 1.0 }
    }
}

pub fn band_label(i: usize) -> String {
    let f = BANDS[i];
    if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") }
}
