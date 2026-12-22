//! Headphone crossfeed and a subtle virtual room.
//!
//! Crossfeed: each ear also gets the other channel, low-passed (~700 Hz, head
//! shadow) and delayed ~0.3 ms (interaural time), as with speakers in a room.
//! Output is renormalised so a centred (mono) signal keeps its level.
//!
//! Room: a handful of early reflections from a fixed tap pattern (no feedback,
//! so it can never ring or blow up), low-passed and mixed in quietly. This is
//! a stereo effect only; it is not Dolby Atmos or Apple Spatial Audio.

const MAX_FS: f64 = 192_000.0;
const XF_DELAY_S: f64 = 0.0003;
const XF_CUTOFF: f64 = 700.0;
const ROOM_MAX_S: f64 = 0.05;

pub struct Crossfeed {
    buf: [Vec<f64>; 2],
    pos: usize,
    delay: usize,
    lp: [f64; 2],
    lp_a: f64,
}

impl Crossfeed {
    pub fn new() -> Self {
        let cap = (MAX_FS * XF_DELAY_S) as usize + 4;
        let mut c = Crossfeed { buf: [vec![0.0; cap], vec![0.0; cap]], pos: 0, delay: 1, lp: [0.0; 2], lp_a: 0.0 };
        c.set_rate(48_000.0);
        c
    }

    pub fn set_rate(&mut self, fs: f64) {
        let cap = self.buf[0].len();
        self.delay = ((fs * XF_DELAY_S).round() as usize).clamp(1, cap - 1);
        self.lp_a = 1.0 - (-2.0 * std::f64::consts::PI * XF_CUTOFF / fs).exp();
        self.reset();
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|b| b.fill(0.0));
        self.lp = [0.0; 2];
    }

    /// `from`/`to`: amount 0..1, ramped across the block.
    pub fn process(&mut self, l: &mut [f64], r: &mut [f64], from: f64, to: f64) {
        let cap = self.buf[0].len();
        let n = l.len().max(1) as f64;
        for (i, (a, b)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
            let amt = from + (to - from) * (i as f64 + 1.0) / n;
            let k = 0.45 * amt; // at most about -7 dB of the opposite ear
            self.lp[0] += self.lp_a * (*a - self.lp[0]);
            self.lp[1] += self.lp_a * (*b - self.lp[1]);
            self.buf[0][self.pos] = self.lp[0];
            self.buf[1][self.pos] = self.lp[1];
            let rd = (self.pos + cap - self.delay) % cap;
            let (dl, dr) = (self.buf[0][rd], self.buf[1][rd]);
            let norm = 1.0 / (1.0 + k);
            *a = (*a + k * dr) * norm;
            *b = (*b + k * dl) * norm;
            self.pos = (self.pos + 1) % cap;
        }
    }
}

/// (delay seconds, gain, crosses to the other channel)
const TAPS: [(f64, f64, bool); 6] =
    [(0.0071, 0.42, false), (0.0113, 0.36, true), (0.0173, 0.30, false), (0.0239, 0.25, true), (0.0311, 0.19, false), (0.0419, 0.14, true)];

pub struct Room {
    buf: [Vec<f64>; 2],
    pos: usize,
    taps: [usize; 6],
    lp: [f64; 2],
    lp_a: f64,
}

impl Room {
    pub fn new() -> Self {
        let cap = (MAX_FS * ROOM_MAX_S) as usize + 4;
        let mut r = Room { buf: [vec![0.0; cap], vec![0.0; cap]], pos: 0, taps: [1; 6], lp: [0.0; 2], lp_a: 0.0 };
        r.set_rate(48_000.0);
        r
    }

    pub fn set_rate(&mut self, fs: f64) {
        let cap = self.buf[0].len();
        for (t, (d, _, _)) in self.taps.iter_mut().zip(TAPS) {
            *t = ((d * fs) as usize).clamp(1, cap - 1);
        }
        self.lp_a = 1.0 - (-2.0 * std::f64::consts::PI * 5000.0 / fs).exp();
        self.reset();
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|b| b.fill(0.0));
        self.lp = [0.0; 2];
    }

    /// `from`/`to`: wet mix 0..1 (scaled to a subtle maximum), ramped.
    pub fn process(&mut self, l: &mut [f64], r: &mut [f64], from: f64, to: f64) {
        let cap = self.buf[0].len();
        let n = l.len().max(1) as f64;
        for (i, (a, b)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
            let mix = 0.35 * (from + (to - from) * (i as f64 + 1.0) / n);
            self.buf[0][self.pos] = *a;
            self.buf[1][self.pos] = *b;
            let (mut wl, mut wr) = (0.0, 0.0);
            for (t, (_, g, cross)) in self.taps.iter().zip(TAPS) {
                let p = (self.pos + cap - t) % cap;
                let (x, y) = (self.buf[0][p], self.buf[1][p]);
                if cross {
                    wl += g * y;
                    wr += g * x;
                } else {
                    wl += g * x;
                    wr += g * y;
                }
            }
            // Normalise by the tap gain sum (1.66) so wet never exceeds dry.
            self.lp[0] += self.lp_a * (wl / 1.66 - self.lp[0]);
            self.lp[1] += self.lp_a * (wr / 1.66 - self.lp[1]);
            let norm = 1.0 / (1.0 + mix);
            *a = (*a + mix * self.lp[0]) * norm;
            *b = (*b + mix * self.lp[1]) * norm;
            self.pos = (self.pos + 1) % cap;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossfeed_keeps_mono_level_and_bleeds_hard_pan() {
        let mut x = Crossfeed::new();
        x.set_rate(48000.0);
        // DC mono: after settling, level unchanged.
        let mut l = vec![0.5; 4800];
        let mut r = vec![0.5; 4800];
        x.process(&mut l, &mut r, 1.0, 1.0);
        assert!((l[4799] - 0.5).abs() < 1e-6 && (r[4799] - 0.5).abs() < 1e-6);
        // Hard-left DC: right channel receives some signal.
        x.reset();
        let mut l = vec![0.5; 4800];
        let mut r = vec![0.0; 4800];
        x.process(&mut l, &mut r, 1.0, 1.0);
        assert!(r[4799] > 0.1 && l[4799] < 0.5);
    }

    #[test]
    fn room_is_bounded() {
        let mut room = Room::new();
        room.set_rate(44100.0);
        let mut l: Vec<f64> = (0..44100).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        let mut r = l.clone();
        room.process(&mut l, &mut r, 1.0, 1.0);
        assert!(l.iter().chain(r.iter()).all(|v| v.is_finite() && v.abs() <= 1.0 + 1e-9));
    }
}
