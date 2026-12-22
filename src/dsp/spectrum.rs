//! Spectrum analysis for the live display.
//!
//! The audio thread only pushes mono samples into a lock-free ring (relaxed
//! atomics, never blocks) and only while a visualisation is on screen. The UI
//! thread runs the FFT at display rate.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

pub const FFT_N: usize = 2048;
const RING: usize = 16384;
pub const BINS: usize = 72;
pub const F_LO: f64 = 20.0;
pub const F_HI: f64 = 20000.0;

pub struct Ring {
    data: Box<[AtomicU32]>,
    write: AtomicUsize,
}

impl Ring {
    pub fn new() -> Self {
        Ring { data: (0..RING).map(|_| AtomicU32::new(0)).collect(), write: AtomicUsize::new(0) }
    }

    /// Audio thread. Wait-free.
    #[inline]
    pub fn push(&self, l: &[f64], r: &[f64]) {
        let mut w = self.write.load(Relaxed);
        for (a, b) in l.iter().zip(r) {
            self.data[w % RING].store(((0.5 * (a + b)) as f32).to_bits(), Relaxed);
            w = w.wrapping_add(1);
        }
        self.write.store(w, Relaxed);
    }

    /// UI thread: the most recent FFT_N samples (a torn sample or two at the
    /// boundary is harmless for a display).
    pub fn latest(&self, out: &mut [f64]) {
        let n = out.len().min(RING);
        let w = self.write.load(Relaxed);
        for (i, o) in out.iter_mut().take(n).enumerate() {
            let idx = w.wrapping_sub(n).wrapping_add(i) % RING;
            *o = f32::from_bits(self.data[idx].load(Relaxed)) as f64;
        }
    }
}

/// In-place iterative radix-2 FFT. `re`/`im` length must be a power of two.
pub fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f64;
        let (ws, wc) = ang.sin_cos();
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wc - ci * ws;
                ci = cr * ws + ci * wc;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

/// Log-spaced band centre frequencies used by the display.
pub fn bin_freq(i: usize) -> f64 {
    F_LO * (F_HI / F_LO).powf((i as f64 + 0.5) / BINS as f64)
}

pub struct Analyzer {
    window: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
    buf: Box<[f64; FFT_N]>,
    /// Smoothed level per display band, dBFS.
    pub bands: [f64; BINS],
}

impl Analyzer {
    pub fn new() -> Self {
        let window = (0..FFT_N).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / FFT_N as f64).cos()).collect();
        Analyzer { window, re: vec![0.0; FFT_N], im: vec![0.0; FFT_N], buf: Box::new([0.0; FFT_N]), bands: [-120.0; BINS] }
    }

    pub fn update(&mut self, ring: &Ring, fs: f64) {
        ring.latest(&mut self.buf[..]);
        for i in 0..FFT_N {
            self.re[i] = self.buf[i] * self.window[i];
            self.im[i] = 0.0;
        }
        fft(&mut self.re, &mut self.im);
        // Hann coherent gain 0.5: a full-scale sine reads ~0 dBFS.
        let norm = 2.0 / (FFT_N as f64 * 0.5);
        let hz_per_bin = fs / FFT_N as f64;
        for b in 0..BINS {
            let lo = F_LO * (F_HI / F_LO).powf(b as f64 / BINS as f64);
            let hi = F_LO * (F_HI / F_LO).powf((b + 1) as f64 / BINS as f64);
            let (k0, k1) = (((lo / hz_per_bin) as usize).max(1), ((hi / hz_per_bin).ceil() as usize).min(FFT_N / 2 - 1));
            let mut m: f64 = 0.0;
            for k in k0..=k1.max(k0) {
                m = m.max((self.re[k] * self.re[k] + self.im[k] * self.im[k]).sqrt() * norm);
            }
            let db = 20.0 * m.max(1e-7).log10();
            // Fast rise, gentle fall.
            let cur = self.bands[b];
            self.bands[b] = if db > cur { db } else { cur + (db - cur) * 0.25 };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_lands_in_right_band() {
        let ring = Ring::new();
        let fs = 48000.0;
        let f = 1000.0;
        let l: Vec<f64> = (0..FFT_N * 2).map(|i| (2.0 * PI * f * i as f64 / fs).sin()).collect();
        ring.push(&l, &l);
        let mut a = Analyzer::new();
        a.update(&ring, fs);
        let (best, _) = a.bands.iter().enumerate().fold((0, -999.0), |acc, (i, v)| if *v > acc.1 { (i, *v) } else { acc });
        let bf = bin_freq(best);
        assert!(bf > 800.0 && bf < 1250.0, "peak band {bf}");
        assert!(a.bands[best] > -3.0 && a.bands[best] < 1.0, "level {}", a.bands[best]);
    }
}
