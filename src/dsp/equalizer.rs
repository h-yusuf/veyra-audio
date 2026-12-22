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

/// Solve `a x = b` (10x10, partial pivoting).
fn solve(mut a: [[f64; 10]; 10], mut b: [f64; 10]) -> [f64; 10] {
    for c in 0..10 {
        let p = (c..10).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs())).unwrap_or(c);
        a.swap(c, p);
        b.swap(c, p);
        let d = a[c][c];
        if d.abs() < 1e-12 {
            continue;
        }
        for r in 0..10 {
            if r != c {
                let k = a[r][c] / d;
                for cc in c..10 {
                    a[r][cc] -= k * a[c][cc];
                }
                b[r] -= k * b[c];
            }
        }
    }
    std::array::from_fn(|i| if a[i][i].abs() < 1e-12 { 0.0 } else { b[i] / a[i][i] })
}

/// Response (dB) of the ten band filters with `gains` at each centre frequency.
fn band_response(gains: &[f64; 10], fs: f64) -> [f64; 10] {
    use super::biquad::Coeffs;
    let c: Vec<Coeffs> = (0..10).map(|i| Coeffs::new(Kind::Peak, BANDS[i], gains[i], BAND_Q, fs)).collect();
    std::array::from_fn(|j| c.iter().map(|c| c.magnitude_db(BANDS[j], fs)).sum())
}

/// Filter gains that make the *combined* response hit each slider value at
/// its centre frequency. Neighbouring peak filters overlap, so without this
/// +11/+8.5/+7 on 32/64/125 Hz sums to a ~+19 dB hump instead of the drawn
/// slope (the "interacting graphic EQ" problem; solved with an interaction
/// matrix and two refinement passes).
pub fn compensate(target: &[f64; 10], fs: f64) -> [f64; 10] {
    if target.iter().all(|g| g.abs() < 1e-3) {
        return [0.0; 10];
    }
    use super::biquad::Coeffs;
    const PROBE: f64 = 12.0;
    // m[j][i]: dB at band j per dB of filter i.
    let mut m = [[0.0; 10]; 10];
    for i in 0..10 {
        let c = Coeffs::new(Kind::Peak, BANDS[i], PROBE, BAND_Q, fs);
        for (j, row) in m.iter_mut().enumerate() {
            row[i] = c.magnitude_db(BANDS[j], fs) / PROBE;
        }
    }
    let mut g = solve(m, *target);
    for _ in 0..3 {
        let r = band_response(&g.map(|v| v.clamp(-24.0, 24.0)), fs);
        let e: [f64; 10] = std::array::from_fn(|j| target[j] - r[j]);
        let d = solve(m, e);
        for i in 0..10 {
            g[i] += d[i];
        }
    }
    g.map(|v| v.clamp(-24.0, 24.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compensated_bands_hit_slider_values() {
        for fs in [44100.0, 48000.0, 96000.0] {
            for target in [
                [11.0, 8.5, 7.0, 5.0, 2.5, 0.0, 0.0, 0.0, 0.0, 0.0],
                [4.0, 5.0, 3.0, 0.0, -1.0, 0.0, 0.0, -1.0, 0.0, 1.0],
                [-6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0],
                [12.0; 10],
            ] {
                let g = compensate(&target, fs);
                let r = band_response(&g, fs);
                for j in 0..10 {
                    assert!((r[j] - target[j]).abs() < 0.3, "fs {fs} band {j}: {} vs {}", r[j], target[j]);
                }
            }
        }
    }
}
