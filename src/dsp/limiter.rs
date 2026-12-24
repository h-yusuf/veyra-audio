//! Output protection, stereo-linked (one gain for both channels, so the image
//! never shifts), both with 1.5 ms lookahead:
//!
//! 1. `BassGuard` (dynamic bass): splits at 150 Hz with a 4th-order
//!    Linkwitz-Riley crossover (bands in phase, sum flat in magnitude: an
//!    all-pass, as in any speaker crossover) and, when the output would pass
//!    the ceiling, turns down only the low band, by just enough. Big bass boosts
//!    then give way on loud kicks instead of ducking vocals and everything else.
//! 2. `Limiter`: catches whatever is left (rare after the guard).
//!
//! Gain path per sample (`Envelope`): target -> min-hold (30 ms, longer than a
//! 40 Hz wave so the gain never breathes inside a bass cycle) -> instant attack /
//! smooth release -> moving average over the lookahead window. The average only
//! sees held values, so the gain is fully down when a peak leaves the delay line.

use super::biquad::{Coeffs, Kind, State};

const MAX_LOOKAHEAD: usize = 512; // 1.5 ms at 192 kHz = 288 samples

/// Shared lookahead gain envelope; owns the ring position for the caller's delay lines.
struct Envelope {
    gbuf: [f64; MAX_LOOKAHEAD],
    gsum: f64,
    pos: usize,
    look: usize,
    hold_len: usize,
    hold: f64,
    hold_left: usize,
    env: f64,
    rel: f64,
}

impl Envelope {
    fn new() -> Self {
        Envelope { gbuf: [1.0; MAX_LOOKAHEAD], gsum: 1.0, pos: 0, look: 1, hold_len: 1, hold: 1.0, hold_left: 0, env: 1.0, rel: 0.0 }
    }

    fn set_rate(&mut self, fs: f64, release_s: f64) {
        self.look = ((fs * 0.0015) as usize).clamp(1, MAX_LOOKAHEAD - 1);
        self.hold_len = ((fs * 0.03) as usize).max(self.look);
        self.rel = 1.0 - (-1.0 / (release_s * fs)).exp();
        self.reset();
    }

    fn reset(&mut self) {
        self.gbuf = [1.0; MAX_LOOKAHEAD];
        self.gsum = self.look as f64;
        self.hold = 1.0;
        self.hold_left = 0;
        self.env = 1.0;
    }

    /// Feed this sample's target gain. Returns the gain for the sample leaving
    /// the delay line, the index to read it from, and the index to write the
    /// new sample to.
    #[inline]
    fn step(&mut self, target: f64) -> (f64, usize, usize) {
        if target <= self.hold {
            self.hold = target;
            self.hold_left = self.hold_len;
        } else if self.hold_left > 0 {
            self.hold_left -= 1;
        } else {
            self.hold = target;
        }
        self.env = if self.hold < self.env { self.hold } else { self.env + self.rel * (self.hold - self.env) };
        let look = self.look;
        let old = (self.pos + MAX_LOOKAHEAD - look) % MAX_LOOKAHEAD;
        self.gsum += self.env - self.gbuf[old];
        self.gbuf[self.pos] = self.env;
        if self.pos == 0 {
            // Re-sum once per lap so float drift can't accumulate.
            self.gsum = (0..look).map(|k| self.gbuf[(MAX_LOOKAHEAD - k) % MAX_LOOKAHEAD]).sum();
        }
        let cur = self.pos;
        self.pos = (self.pos + 1) % MAX_LOOKAHEAD;
        ((self.gsum / look as f64).min(1.0), old, cur)
    }
}

pub struct Limiter {
    buf: [[f64; MAX_LOOKAHEAD]; 2],
    env: Envelope,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    /// Largest gain reduction in this block (dB, positive).
    pub reduction_db: f64,
    /// Samples over the ceiling (limiter on: clamped; off: over full scale).
    pub clipped: u32,
}

impl Limiter {
    pub fn new() -> Self {
        let mut l = Limiter { buf: [[0.0; MAX_LOOKAHEAD]; 2], env: Envelope::new() };
        l.set_rate(48_000.0);
        l
    }

    pub fn set_rate(&mut self, fs: f64) {
        self.env.set_rate(fs, 0.08);
        self.reset();
    }

    pub fn reset(&mut self) {
        self.buf = [[0.0; MAX_LOOKAHEAD]; 2];
        self.env.reset();
    }

    pub fn latency(&self) -> usize {
        self.env.look
    }

    /// `on`: limit to `ceiling` (linear). Off: only the delay (so switching
    /// doesn't jump the timing) and no clamp at all: overs pass through to
    /// the device, as with equalizers that have no limiter.
    pub fn process(&mut self, l: &mut [f64], r: &mut [f64], on: bool, ceiling: f64) -> Stats {
        let mut st = Stats::default();
        let mut min_g: f64 = 1.0;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let peak = a.abs().max(b.abs());
            let target = if on && peak > ceiling { ceiling / peak } else { 1.0 };
            let (g, old, cur) = self.env.step(target);
            min_g = min_g.min(g);
            let (dl, dr) = (self.buf[0][old], self.buf[1][old]);
            self.buf[0][cur] = *a;
            self.buf[1][cur] = *b;
            let (mut ol, mut or) = (dl * g, dr * g);
            if on {
                // Count only real overs (> 0.001 dB), not rounding-level touches.
                let over = ceiling * 1.000_115;
                st.clipped += (ol.abs() > over) as u32 + (or.abs() > over) as u32;
                ol = ol.clamp(-ceiling, ceiling);
                or = or.clamp(-ceiling, ceiling);
            } else {
                st.clipped += (ol.abs() > 1.0) as u32 + (or.abs() > 1.0) as u32;
            }
            *a = ol;
            *b = or;
        }
        st.reduction_db = -20.0 * min_g.max(1e-6).log10();
        st
    }
}

pub const BASS_SPLIT_HZ: f64 = 150.0;

pub struct BassGuard {
    c: Coeffs,
    hc: Coeffs,
    lp1: State,
    lp2: State,
    hp1: State,
    hp2: State,
    low: [[f64; MAX_LOOKAHEAD]; 2],
    high: [[f64; MAX_LOOKAHEAD]; 2],
    env: Envelope,
}

impl BassGuard {
    pub fn new() -> Self {
        let mut g = BassGuard {
            c: Coeffs::IDENTITY,
            hc: Coeffs::IDENTITY,
            lp1: State::default(),
            lp2: State::default(),
            hp1: State::default(),
            hp2: State::default(),
            low: [[0.0; MAX_LOOKAHEAD]; 2],
            high: [[0.0; MAX_LOOKAHEAD]; 2],
            env: Envelope::new(),
        };
        g.set_rate(48_000.0);
        g
    }

    pub fn set_rate(&mut self, fs: f64) {
        // Two Butterworth sections = 4th-order Linkwitz-Riley low pass.
        self.c = Coeffs::new(Kind::LowPass, BASS_SPLIT_HZ, 0.0, std::f64::consts::FRAC_1_SQRT_2, fs);
        self.hc = Coeffs::new(Kind::HighPass, BASS_SPLIT_HZ, 0.0, std::f64::consts::FRAC_1_SQRT_2, fs);
        self.env.set_rate(fs, 0.15);
        self.reset();
    }

    pub fn reset(&mut self) {
        self.lp1.reset();
        self.lp2.reset();
        self.hp1.reset();
        self.hp2.reset();
        self.low = [[0.0; MAX_LOOKAHEAD]; 2];
        self.high = [[0.0; MAX_LOOKAHEAD]; 2];
        self.env.reset();
    }

    pub fn latency(&self) -> usize {
        self.env.look
    }

    /// Low-band gain that keeps `low * g + high` within `ceiling`.
    #[inline]
    fn need(low: f64, high: f64, ceiling: f64) -> f64 {
        let y = low + high;
        if y.abs() <= ceiling || low.abs() < 1e-12 {
            return 1.0;
        }
        // Never remove more than 20 dB of bass; the limiter takes the rest.
        ((ceiling * y.signum() - high) / low).clamp(0.1, 1.0)
    }

    /// Returns the deepest low-band reduction in this block (dB).
    pub fn process(&mut self, l: &mut [f64], r: &mut [f64], on: bool, ceiling: f64) -> f64 {
        let mut min_g: f64 = 1.0;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let ll = self.lp2.tick(&self.c, 0, self.lp1.tick(&self.c, 0, *a));
            let lr = self.lp2.tick(&self.c, 1, self.lp1.tick(&self.c, 1, *b));
            let hl = self.hp2.tick(&self.hc, 0, self.hp1.tick(&self.hc, 0, *a));
            let hr = self.hp2.tick(&self.hc, 1, self.hp1.tick(&self.hc, 1, *b));
            let target = if on { Self::need(ll, hl, ceiling).min(Self::need(lr, hr, ceiling)) } else { 1.0 };
            let (g, old, cur) = self.env.step(target);
            min_g = min_g.min(g);
            let out_l = g * self.low[0][old] + self.high[0][old];
            let out_r = g * self.low[1][old] + self.high[1][old];
            self.low[0][cur] = ll;
            self.low[1][cur] = lr;
            self.high[0][cur] = hl;
            self.high[1][cur] = hr;
            *a = out_l;
            *b = out_r;
        }
        -20.0 * min_g.max(1e-6).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bass_guard_is_flat_when_idle_and_cuts_only_bass() {
        let fs = 48000.0;
        // Idle: every frequency passes at unity magnitude.
        for f in [30.0, 100.0, 150.0, 250.0, 1000.0, 8000.0] {
            let mut g = BassGuard::new();
            g.set_rate(fs);
            let src: Vec<f64> = (0..48000).map(|i| 0.5 * (2.0 * std::f64::consts::PI * f * i as f64 / fs).sin()).collect();
            let (mut l, mut r) = (src.clone(), src.clone());
            g.process(&mut l, &mut r, true, 0.9);
            // RMS, not sample peak: phase rotation moves sample peaks at high f.
            let amp = (l[24000..].iter().map(|v| v * v).sum::<f64>() / 24000.0).sqrt() * 2f64.sqrt();
            assert!((amp - 0.5).abs() < 0.005, "{f} Hz amplitude {amp}");
        }
        // Hot bass under quiet mids: bass is turned down, mids keep their level.
        let mut g = BassGuard::new();
        g.set_rate(fs);
        let bass = |i: usize| 1.6 * (2.0 * std::f64::consts::PI * 50.0 * i as f64 / fs).sin();
        let mid = |i: usize| 0.2 * (2.0 * std::f64::consts::PI * 2000.0 * i as f64 / fs).sin();
        let src: Vec<f64> = (0..48000).map(|i| bass(i) + mid(i)).collect();
        let (mut l, mut r) = (src.clone(), src.clone());
        let gr = g.process(&mut l, &mut r, true, 0.9);
        let out_pk = l[24000..].iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!(gr > 3.0 && out_pk < 0.95, "gr {gr} out {out_pk}");
        // 2 kHz content after the guard: measure by single-bin DFT.
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in l[24000..].iter().enumerate() {
            let ph = 2.0 * std::f64::consts::PI * 2000.0 * (i + 24000) as f64 / fs;
            re += v * ph.cos();
            im += v * ph.sin();
        }
        let mid_amp = 2.0 * (re * re + im * im).sqrt() / 24000.0;
        assert!((mid_amp - 0.2).abs() < 0.01, "mids {mid_amp}");
    }

    #[test]
    fn limiter_off_passes_overs_untouched() {
        let mut lim = Limiter::new();
        let mut l = vec![1.5; 2000];
        let mut r = vec![-1.5; 2000];
        let st = lim.process(&mut l, &mut r, false, 0.9);
        assert_eq!(l[1999], 1.5);
        assert_eq!(r[1999], -1.5);
        assert!(st.clipped > 0); // reported, not clamped
    }

    #[test]
    fn transparent_below_ceiling() {
        let mut lim = Limiter::new();
        let n = 4800;
        let src: Vec<f64> = (0..n).map(|i| 0.5 * (i as f64 * 0.05).sin()).collect();
        let (mut l, mut r) = (src.clone(), src.clone());
        let st = lim.process(&mut l, &mut r, true, 0.99);
        let d = lim.latency();
        assert_eq!(st.clipped, 0);
        assert!(st.reduction_db < 1e-9);
        for i in d..n {
            assert!((l[i] - src[i - d]).abs() < 1e-12);
        }
    }

    #[test]
    fn hot_signal_is_held_under_ceiling_mostly_by_gain() {
        let mut lim = Limiter::new();
        let n = 48000;
        // +6 dB over full scale sine, then a sudden full-scale-x4 spike.
        let mut l: Vec<f64> = (0..n).map(|i| 2.0 * (i as f64 * 0.03).sin()).collect();
        l[30000] = 4.0;
        let mut r = l.clone();
        let st = lim.process(&mut l, &mut r, true, 0.98);
        assert!(l.iter().chain(r.iter()).all(|v| v.abs() <= 0.98 + 1e-12));
        assert!(st.reduction_db > 5.0);
        // Lookahead catches nearly everything; clamping is rare.
        assert_eq!(st.clipped, 0);
    }

    #[test]
    fn stereo_linked() {
        let mut lim = Limiter::new();
        let mut l = vec![1.5; 2000];
        let mut r = vec![0.3; 2000];
        lim.process(&mut l, &mut r, true, 1.0);
        let ratio = l[1999] / r[1999];
        assert!((ratio - 5.0).abs() < 1e-6, "ratio {ratio}");
    }
}
