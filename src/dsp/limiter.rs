//! Stereo-linked lookahead peak limiter with a hard safety ceiling.
//!
//! Both channels share one gain, so the stereo image never shifts. A 1.5 ms
//! lookahead lets the gain ramp down before a peak arrives; release is ~80 ms.
//! Anything the envelope misses is clamped at the ceiling and counted as a clip.

const MAX_LOOKAHEAD: usize = 512; // 1.5 ms at 192 kHz = 288 samples

pub struct Limiter {
    buf: [[f64; MAX_LOOKAHEAD]; 2],
    pos: usize,
    look: usize,
    hold: f64,
    hold_left: usize,
    env: f64,
    att: f64,
    rel: f64,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    /// Largest gain reduction in this block (dB, positive).
    pub reduction_db: f64,
    /// Samples clamped by the safety ceiling.
    pub clipped: u32,
}

impl Limiter {
    pub fn new() -> Self {
        let mut l = Limiter { buf: [[0.0; MAX_LOOKAHEAD]; 2], pos: 0, look: 1, hold: 1.0, hold_left: 0, env: 1.0, att: 0.0, rel: 0.0 };
        l.set_rate(48_000.0);
        l
    }

    pub fn set_rate(&mut self, fs: f64) {
        self.look = ((fs * 0.0015) as usize).clamp(1, MAX_LOOKAHEAD - 1);
        // Reach ~99% of the target within the lookahead window.
        self.att = 1.0 - (-4.6 / self.look as f64).exp();
        self.rel = 1.0 - (-1.0 / (0.08 * fs)).exp();
        self.reset();
    }

    pub fn reset(&mut self) {
        self.buf = [[0.0; MAX_LOOKAHEAD]; 2];
        self.hold = 1.0;
        self.hold_left = 0;
        self.env = 1.0;
    }

    pub fn latency(&self) -> usize {
        self.look
    }

    /// `on`: run the gain envelope (else only the delay + safety clamp, so
    /// switching it doesn't jump the timing). `ceiling`: linear.
    pub fn process(&mut self, l: &mut [f64], r: &mut [f64], on: bool, ceiling: f64) -> Stats {
        let mut st = Stats::default();
        let mut min_env: f64 = 1.0;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let peak = a.abs().max(b.abs());
            let target = if on && peak > ceiling { ceiling / peak } else { 1.0 };
            if target <= self.hold {
                self.hold = target;
                self.hold_left = self.look;
            } else if self.hold_left > 0 {
                self.hold_left -= 1;
            } else {
                self.hold = target;
            }
            let k = if self.hold < self.env { self.att } else { self.rel };
            self.env += k * (self.hold - self.env);
            min_env = min_env.min(self.env);

            let rd = (self.pos + MAX_LOOKAHEAD - self.look) % MAX_LOOKAHEAD;
            let (dl, dr) = (self.buf[0][rd], self.buf[1][rd]);
            self.buf[0][self.pos] = *a;
            self.buf[1][self.pos] = *b;
            self.pos = (self.pos + 1) % MAX_LOOKAHEAD;

            let (mut ol, mut or) = (dl * self.env, dr * self.env);
            if ol.abs() > ceiling {
                ol = ol.clamp(-ceiling, ceiling);
                st.clipped += 1;
            }
            if or.abs() > ceiling {
                or = or.clamp(-ceiling, ceiling);
                st.clipped += 1;
            }
            *a = ol;
            *b = or;
        }
        st.reduction_db = -20.0 * min_env.max(1e-6).log10();
        st
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(st.clipped < 50, "clipped {}", st.clipped);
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
