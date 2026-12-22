//! Bass enhancement: three genuine filters, not a master volume boost.
//!
//!   Sub-bass  20-60 Hz   low shelf, corner 60 Hz
//!   Punch     60-120 Hz  peak at 85 Hz, ~1 octave
//!   Warmth   120-250 Hz  peak at 175 Hz, ~1 octave
//!
//! The quick "Bass Boost" slider drives all three with a conservative curve
//! weighted toward sub-bass; headroom is handled by the automatic preamp.

use super::biquad::Kind;

pub const SUB: (Kind, f64, f64) = (Kind::LowShelf, 60.0, 0.707);
pub const PUNCH: (Kind, f64, f64) = (Kind::Peak, 85.0, 1.2);
pub const WARMTH: (Kind, f64, f64) = (Kind::Peak, 175.0, 1.2);
pub const RANGE: f64 = 12.0;

/// Quick slider amount (dB) -> (sub, punch, warmth) gains.
pub fn from_boost(db: f64) -> (f64, f64, f64) {
    let db = db.clamp(-RANGE, RANGE);
    (db, db * 0.6, db * 0.25)
}
