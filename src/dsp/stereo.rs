//! Mid/side stereo width. width = 1 is unchanged, 0 is mono, up to 2 is wider.
//! Only the side signal is scaled, so the centre image (vocals, bass) and the
//! left/right balance stay put. No delays or all-pass tricks: no phase smearing.

#[inline]
pub fn width(l: &mut [f64], r: &mut [f64], from: f64, to: f64) {
    let n = l.len().max(1) as f64;
    for (i, (a, b)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
        let w = from + (to - from) * (i as f64 + 1.0) / n;
        let m = 0.5 * (*a + *b);
        let s = 0.5 * (*a - *b) * w;
        *a = m + s;
        *b = m - s;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn neutral_mono_and_wide() {
        let mut l = vec![0.8, 0.2];
        let mut r = vec![0.2, 0.8];
        super::width(&mut l, &mut r, 1.0, 1.0);
        assert!((l[0] - 0.8).abs() < 1e-12 && (r[0] - 0.2).abs() < 1e-12);
        super::width(&mut l, &mut r, 0.0, 0.0);
        assert!((l[0] - r[0]).abs() < 1e-12 && (l[0] - 0.5).abs() < 1e-12);
        // Mono content is unaffected by any width.
        let mut l = vec![0.5; 4];
        let mut r = vec![0.5; 4];
        super::width(&mut l, &mut r, 2.0, 2.0);
        assert!(l.iter().chain(r.iter()).all(|v| (v - 0.5).abs() < 1e-12));
    }
}
