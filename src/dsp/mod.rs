//! The DSP engine.
//!
//!   preamp -> bass (3) -> tone (2) -> graphic EQ (10) -> parametric (16)
//!          -> stereo width -> crossfeed -> room -> limiter
//!
//! `Sound` is the user-facing description (serialised in presets). It is
//! flattened into a fixed `Target` array of f32 and published to the audio
//! thread through `ParamBus` (a seqlock over atomics: the audio thread never
//! waits or allocates). The audio thread smooths every parameter toward the
//! target, so preset changes and slider drags never click or jump in level.

pub mod bass;
pub mod biquad;
pub mod crossfeed;
pub mod equalizer;
pub mod limiter;
pub mod spectrum;
pub mod stereo;

use biquad::{Coeffs, Kind, State};
use equalizer::{BAND_Q, BANDS, Filter, MAX_FILTERS, MID_FREQ, MID_Q, TREBLE_FREQ, compensate};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*, fence};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub preamp_db: f64,
    pub eq_on: bool,
    pub bands: [f64; 10],
    pub mid_db: f64,
    pub treble_db: f64,
    pub bass_on: bool,
    pub sub_db: f64,
    pub punch_db: f64,
    pub warmth_db: f64,
    pub peq_on: bool,
    pub filters: Vec<Filter>,
    pub width_on: bool,
    pub width: f64,
    pub crossfeed_on: bool,
    pub crossfeed: f64,
    pub room_on: bool,
    pub room: f64,
    pub limiter_on: bool,
    pub ceiling_db: f64,
    /// Left/right balance, -1 (left only) .. 0 (centre) .. 1 (right only).
    pub balance: f64,
}

impl Default for Sound {
    fn default() -> Self {
        Sound {
            preamp_db: 0.0,
            eq_on: true,
            bands: [0.0; 10],
            mid_db: 0.0,
            treble_db: 0.0,
            bass_on: true,
            sub_db: 0.0,
            punch_db: 0.0,
            warmth_db: 0.0,
            peq_on: true,
            filters: Vec::new(),
            width_on: false,
            width: 1.0,
            crossfeed_on: false,
            crossfeed: 0.5,
            room_on: false,
            room: 0.3,
            limiter_on: true,
            ceiling_db: -1.0,
            balance: 0.0,
        }
    }
}

/// How much the preamp is lowered for boosts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Headroom {
    /// User preamp only; the limiter handles everything.
    Off,
    /// Lower by the boost beyond 6 dB; the lookahead limiter catches the rare
    /// peaks above that. Loud like a typical EQ, never clipping.
    #[default]
    Balanced,
    /// Lower by the whole boost: no limiting even on full-scale bass.
    Full,
}

impl Headroom {
    pub const ALL: [Headroom; 3] = [Headroom::Balanced, Headroom::Full, Headroom::Off];
    pub const ALLOWANCE_DB: f64 = 6.0;

    pub fn label(self) -> &'static str {
        match self {
            Headroom::Off => "Off (limiter only)",
            Headroom::Balanced => "Balanced (recommended)",
            Headroom::Full => "Full (quietest, no limiting)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub active: bool,
    pub kind: Kind,
    pub freq: f64,
    pub gain: f64,
    pub q: f64,
}

pub const STAGES: usize = 3 + 2 + 10 + MAX_FILTERS;

/// Flattened target layout.
pub const T_PREAMP: usize = 0;
pub const T_WIDTH: usize = 1;
pub const T_XFEED: usize = 2;
pub const T_ROOM: usize = 3;
pub const T_LIMIT_ON: usize = 4;
pub const T_CEILING: usize = 5;
pub const T_BALANCE: usize = 6;
const T_STAGE0: usize = 7;
pub const TARGET_LEN: usize = T_STAGE0 + STAGES * 5;
pub type Target = [f32; TARGET_LEN];

impl Sound {
    /// Presets carry only the tonal part (preamp, EQ, bass, tone, parametric);
    /// stereo, crossfeed, room and limiter stay as the listener set them.
    pub fn apply_tone(&mut self, p: &Sound) {
        self.preamp_db = p.preamp_db;
        self.eq_on = true;
        self.bands = p.bands;
        self.mid_db = p.mid_db;
        self.treble_db = p.treble_db;
        self.bass_on = true;
        self.sub_db = p.sub_db;
        self.punch_db = p.punch_db;
        self.warmth_db = p.warmth_db;
        self.peq_on = true;
        self.filters = p.filters.clone();
    }

    pub fn same_tone(&self, p: &Sound) -> bool {
        let close = |a: f64, b: f64| (a - b).abs() < 0.05;
        close(self.preamp_db, p.preamp_db)
            && self.bands.iter().zip(&p.bands).all(|(a, b)| close(*a, *b))
            && close(self.mid_db, p.mid_db)
            && close(self.treble_db, p.treble_db)
            && close(self.sub_db, p.sub_db)
            && close(self.punch_db, p.punch_db)
            && close(self.warmth_db, p.warmth_db)
            && self.filters == p.filters
    }

    /// Every filter stage. Graphic bands carry the solved gains (see
    /// `equalizer::compensate`) so the combined curve matches the sliders.
    pub fn stages(&self, fs: f64) -> [Stage; STAGES] {
        let off = Stage { active: false, kind: Kind::Peak, freq: 1000.0, gain: 0.0, q: 1.0 };
        let mut s = [off; STAGES];
        let mk = |on: bool, (kind, freq, q): (Kind, f64, f64), gain: f64| Stage { active: on && gain.abs() > 1e-3, kind, freq, gain, q };
        s[0] = mk(self.bass_on, bass::SUB, self.sub_db);
        s[1] = mk(self.bass_on, bass::PUNCH, self.punch_db);
        s[2] = mk(self.bass_on, bass::WARMTH, self.warmth_db);
        // "Bass & tone" switch covers bass and the midrange/treble tone controls.
        s[3] = mk(self.bass_on, (Kind::Peak, MID_FREQ, MID_Q), self.mid_db);
        s[4] = mk(self.bass_on, (Kind::HighShelf, TREBLE_FREQ, 0.707), self.treble_db);
        let bands = compensate(&self.bands, fs);
        for (i, g) in bands.iter().enumerate() {
            s[5 + i] = mk(self.eq_on, (Kind::Peak, BANDS[i], BAND_Q), *g);
        }
        for (i, f) in self.filters.iter().take(MAX_FILTERS).enumerate() {
            let on = self.peq_on && f.enabled && (!f.kind.uses_gain() || f.gain.abs() > 1e-3);
            s[15 + i] = Stage { active: on, kind: f.kind, freq: f.freq, gain: f.gain, q: f.q };
        }
        s
    }

    /// Combined magnitude of every active filter at `freq`, from the same
    /// coefficients the audio thread runs (preamp not included).
    #[cfg(test)]
    pub fn response_db(&self, freq: f64, fs: f64) -> f64 {
        self.response_curve(&[freq], fs)[0]
    }

    /// Combined response at each frequency (filters built once).
    pub fn response_curve(&self, freqs: &[f64], fs: f64) -> Vec<f64> {
        let coeffs: Vec<Coeffs> = self.stages(fs).iter().filter(|s| s.active).map(|s| Coeffs::new(s.kind, s.freq, s.gain, s.q, fs)).collect();
        freqs.iter().map(|&f| if f < fs * 0.49 { coeffs.iter().map(|c| c.magnitude_db(f, fs)).sum() } else { 0.0 }).collect()
    }

    /// Highest point of the combined response, 20 Hz - 20 kHz.
    pub fn peak_db(&self, fs: f64) -> f64 {
        let hi = 20000f64.min(fs * 0.49);
        let freqs: Vec<f64> = (0..=400).map(|i| 20.0 * (hi / 20.0).powf(i as f64 / 400.0)).collect();
        self.response_curve(&freqs, fs).into_iter().fold(0.0, f64::max)
    }

    /// Preamp actually applied: the user's value, lowered further by the
    /// headroom mode when the combined boost is large.
    pub fn effective_preamp(&self, h: Headroom, fs: f64) -> f64 {
        let p = self.preamp_db.clamp(-24.0, 12.0);
        match h {
            Headroom::Off => p,
            Headroom::Balanced => p.min(-(self.peak_db(fs) - Headroom::ALLOWANCE_DB).max(0.0)),
            Headroom::Full => p.min(-self.peak_db(fs)),
        }
    }

    pub fn target(&self, headroom: Headroom, fs: f64) -> Target {
        let mut t = [0f32; TARGET_LEN];
        t[T_PREAMP] = self.effective_preamp(headroom, fs) as f32;
        t[T_WIDTH] = if self.width_on { self.width.clamp(0.0, 2.0) as f32 } else { 1.0 };
        t[T_XFEED] = if self.crossfeed_on { self.crossfeed.clamp(0.0, 1.0) as f32 } else { 0.0 };
        t[T_ROOM] = if self.room_on { self.room.clamp(0.0, 1.0) as f32 } else { 0.0 };
        t[T_LIMIT_ON] = self.limiter_on as u8 as f32;
        t[T_CEILING] = self.ceiling_db.clamp(-12.0, 0.0) as f32;
        t[T_BALANCE] = self.balance.clamp(-1.0, 1.0) as f32;
        for (i, s) in self.stages(fs).iter().enumerate() {
            let o = T_STAGE0 + i * 5;
            t[o] = s.active as u8 as f32;
            t[o + 1] = s.kind.index() as f32;
            t[o + 2] = s.freq as f32;
            t[o + 3] = s.gain as f32;
            t[o + 4] = s.q as f32;
        }
        t
    }
}

/// Single-writer (main thread) / single-reader (audio thread) seqlock.
pub struct ParamBus {
    seq: AtomicU64,
    data: [AtomicU32; TARGET_LEN],
}

impl ParamBus {
    pub fn new(t: &Target) -> Self {
        let b = ParamBus { seq: AtomicU64::new(0), data: std::array::from_fn(|_| AtomicU32::new(0)) };
        b.publish(t);
        b
    }

    pub fn publish(&self, t: &Target) {
        let s = self.seq.load(Relaxed);
        self.seq.store(s.wrapping_add(1), Relaxed);
        fence(Release);
        for (d, v) in self.data.iter().zip(t) {
            d.store(v.to_bits(), Relaxed);
        }
        self.seq.store(s.wrapping_add(2), Release);
    }

    pub fn version(&self) -> u64 {
        self.seq.load(Acquire)
    }

    /// Wait-free read; false if a write was in progress (keep the old values
    /// and try again next block).
    pub fn read(&self, out: &mut Target) -> bool {
        let v1 = self.seq.load(Acquire);
        if v1 & 1 == 1 {
            return false;
        }
        for (o, d) in out.iter_mut().zip(&self.data) {
            *o = f32::from_bits(d.load(Relaxed));
        }
        fence(Acquire);
        self.seq.load(Relaxed) == v1
    }
}

fn f32a(v: f32) -> AtomicU32 {
    AtomicU32::new(v.to_bits())
}

/// Audio thread -> UI. Peaks are "max since the UI last looked".
pub struct Meters {
    pub in_peak: [AtomicU32; 2],
    pub out_peak: [AtomicU32; 2],
    pub reduction_db: AtomicU32,
    /// Dynamic bass: how far the low band was turned down (dB).
    pub bass_reduction_db: AtomicU32,
    pub clips: AtomicU32,
    /// Set by the UI while a visualisation is on screen.
    pub viz: AtomicBool,
    pub ring: spectrum::Ring,
    pub callbacks: AtomicU64,
    pub frames: AtomicU64,
    /// Total nanoseconds spent in the IO callback (for DSP load).
    pub busy_ns: AtomicU64,
    pub max_busy_ns: AtomicU64,
    /// Any non-zero sample ever arrived from the tap.
    pub heard: AtomicBool,
    /// Blocks whose input was far above full scale (feedback watchdog).
    pub hot_blocks: AtomicU32,
}

impl Meters {
    pub fn new() -> Self {
        Meters {
            in_peak: [f32a(0.0), f32a(0.0)],
            out_peak: [f32a(0.0), f32a(0.0)],
            reduction_db: f32a(0.0),
            bass_reduction_db: f32a(0.0),
            clips: AtomicU32::new(0),
            viz: AtomicBool::new(false),
            ring: spectrum::Ring::new(),
            callbacks: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            busy_ns: AtomicU64::new(0),
            max_busy_ns: AtomicU64::new(0),
            heard: AtomicBool::new(false),
            hot_blocks: AtomicU32::new(0),
        }
    }

    fn raise(a: &AtomicU32, v: f64) {
        if v as f32 > f32::from_bits(a.load(Relaxed)) {
            a.store((v as f32).to_bits(), Relaxed);
        }
    }

    /// UI: read and reset a peak.
    pub fn take(a: &AtomicU32) -> f32 {
        f32::from_bits(a.swap(0, Relaxed))
    }
}

struct Live {
    on: bool,
    kind: Kind,
    freq: f64,
    gain: f64,
    q: f64,
    coeffs: Coeffs,
    state: State,
    dirty: bool,
}

/// The processing chain. Owned by the audio thread; built (and its buffers
/// allocated) on the main thread before the IO proc starts.
pub struct Chain {
    fs: f64,
    target: Target,
    seen: u64,
    live: Vec<Live>,
    preamp: f64,
    width: f64,
    xfeed: f64,
    room: f64,
    balance: f64,
    crossfeed: crossfeed::Crossfeed,
    roomfx: crossfeed::Room,
    guard: limiter::BassGuard,
    limiter: limiter::Limiter,
}

const SMOOTH_S: f64 = 0.06;

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

impl Chain {
    pub fn new(fs: f64, bus: &ParamBus) -> Self {
        let mut target = [0f32; TARGET_LEN];
        while !bus.read(&mut target) {}
        let mut c = Chain {
            fs,
            target,
            seen: bus.version(),
            live: (0..STAGES)
                .map(|_| Live { on: false, kind: Kind::Peak, freq: 1000.0, gain: 0.0, q: 1.0, coeffs: Coeffs::IDENTITY, state: State::default(), dirty: false })
                .collect(),
            preamp: 0.0,
            width: 1.0,
            xfeed: 0.0,
            room: 0.0,
            balance: 0.0,
            crossfeed: crossfeed::Crossfeed::new(),
            roomfx: crossfeed::Room::new(),
            guard: limiter::BassGuard::new(),
            limiter: limiter::Limiter::new(),
        };
        c.crossfeed.set_rate(fs);
        c.roomfx.set_rate(fs);
        c.guard.set_rate(fs);
        c.limiter.set_rate(fs);
        // Start exactly at the target (the engine itself fades in).
        c.preamp = c.target[T_PREAMP] as f64;
        c.width = c.target[T_WIDTH] as f64;
        c.xfeed = c.target[T_XFEED] as f64;
        c.room = c.target[T_ROOM] as f64;
        c.balance = c.target[T_BALANCE] as f64;
        for i in 0..STAGES {
            let o = T_STAGE0 + i * 5;
            let l = &mut c.live[i];
            l.on = c.target[o] > 0.5;
            l.kind = Kind::from_index(c.target[o + 1] as usize);
            l.freq = c.target[o + 2] as f64;
            l.gain = if l.on { c.target[o + 3] as f64 } else { 0.0 };
            l.q = c.target[o + 4] as f64;
            l.coeffs = Coeffs::new(l.kind, l.freq, l.gain, l.q, fs);
        }
        c
    }

    pub fn latency_frames(&self) -> usize {
        self.guard.latency() + self.limiter.latency()
    }

    /// Move every live parameter one block toward the target.
    fn smooth(&mut self, n: usize) {
        let a = 1.0 - (-(n as f64) / (SMOOTH_S * self.fs)).exp();
        let step = |cur: &mut f64, tgt: f64, eps: f64| -> bool {
            let d = tgt - *cur;
            if d.abs() < eps {
                let changed = *cur != tgt;
                *cur = tgt;
                changed
            } else {
                *cur += d * a;
                true
            }
        };
        for i in 0..STAGES {
            let o = T_STAGE0 + i * 5;
            let t = &self.target;
            let want_on = t[o] > 0.5;
            let kind = Kind::from_index(t[o + 1] as usize);
            let l = &mut self.live[i];
            if kind != l.kind {
                // ponytail: filter type switches instantly (state kept); a crossfade
                // would hide the tiny transient if anyone ever hears it.
                l.kind = kind;
                l.dirty = true;
            }
            if kind.uses_gain() {
                // Fade gain to 0 dB before switching a stage off, and from 0 on.
                let tg = if want_on { t[o + 3] as f64 } else { 0.0 };
                if want_on && !l.on {
                    l.on = true;
                    if l.gain == 0.0 {
                        l.freq = t[o + 2] as f64;
                        l.q = t[o + 4] as f64;
                    }
                }
                l.dirty |= step(&mut l.gain, tg, 0.002);
                if !want_on && l.gain == 0.0 && l.on {
                    l.on = false;
                    l.state.reset();
                }
            } else {
                if want_on != l.on {
                    l.on = want_on;
                    l.state.reset();
                    l.dirty = true;
                }
            }
            let tf = (t[o + 2] as f64).max(1.0);
            let mut lf = l.freq.max(1.0).ln();
            if step(&mut lf, tf.ln(), 1e-4) {
                l.freq = lf.exp();
                l.dirty = true;
            }
            l.dirty |= step(&mut l.q, t[o + 4] as f64, 1e-4);
            if l.dirty {
                l.coeffs = Coeffs::new(l.kind, l.freq, l.gain, l.q, self.fs);
                l.dirty = false;
            }
        }
    }

    /// Process one block in place. Real-time safe: no allocation, locks or IO.
    pub fn process(&mut self, l: &mut [f64], r: &mut [f64], bus: &ParamBus, m: &Meters) {
        let n = l.len();
        if n == 0 {
            return;
        }
        let v = bus.version();
        if v != self.seen && bus.read(&mut self.target) {
            self.seen = v;
        }

        let mut ip: [f64; 2] = [0.0; 2];
        for (a, b) in l.iter().zip(r.iter()) {
            ip[0] = ip[0].max(a.abs());
            ip[1] = ip[1].max(b.abs());
        }
        if ip[0] > 0.0 || ip[1] > 0.0 {
            m.heard.store(true, Relaxed);
        }
        if ip[0].max(ip[1]) > 2.0 {
            m.hot_blocks.fetch_add(1, Relaxed);
        }
        Meters::raise(&m.in_peak[0], ip[0]);
        Meters::raise(&m.in_peak[1], ip[1]);

        let a = 1.0 - (-(n as f64) / (SMOOTH_S * self.fs)).exp();
        let glide = |cur: f64, tgt: f64| if (tgt - cur).abs() < 1e-4 { tgt } else { cur + (tgt - cur) * a };

        // Preamp, ramped per sample (no zipper noise).
        let p0 = db_to_lin(self.preamp);
        self.preamp = glide(self.preamp, self.target[T_PREAMP] as f64);
        let p1 = db_to_lin(self.preamp);
        let nf = n as f64;
        for (i, (x, y)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
            let g = p0 + (p1 - p0) * (i as f64 + 1.0) / nf;
            *x *= g;
            *y *= g;
        }

        self.smooth(n);
        for s in self.live.iter_mut() {
            if s.on {
                s.state.run(&s.coeffs, l, r);
            }
        }

        let w0 = self.width;
        self.width = glide(self.width, self.target[T_WIDTH] as f64);
        if w0 != 1.0 || self.width != 1.0 {
            stereo::width(l, r, w0, self.width);
        }

        let x0 = self.xfeed;
        self.xfeed = glide(self.xfeed, self.target[T_XFEED] as f64);
        if x0 > 0.0 || self.xfeed > 0.0 {
            self.crossfeed.process(l, r, x0, self.xfeed);
            if self.xfeed == 0.0 {
                self.crossfeed.reset();
            }
        }

        let r0 = self.room;
        self.room = glide(self.room, self.target[T_ROOM] as f64);
        if r0 > 0.0 || self.room > 0.0 {
            self.roomfx.process(l, r, r0, self.room);
            if self.room == 0.0 {
                self.roomfx.reset();
            }
        }

        // Balance: attenuate the opposite side only (centre stays unity).
        let b0 = self.balance;
        self.balance = glide(self.balance, self.target[T_BALANCE] as f64);
        if b0 != 0.0 || self.balance != 0.0 {
            for (i, (x, y)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
                let b = b0 + (self.balance - b0) * (i as f64 + 1.0) / nf;
                *x *= (1.0 - b).min(1.0);
                *y *= (1.0 + b).min(1.0);
            }
        }

        let ceiling = db_to_lin(self.target[T_CEILING] as f64);
        // Bass gives way first; the limiter only catches what remains.
        let protect = self.target[T_LIMIT_ON] > 0.5;
        let bass_gr = self.guard.process(l, r, protect, ceiling);
        Meters::raise(&m.bass_reduction_db, bass_gr);
        let st = self.limiter.process(l, r, protect, ceiling);
        Meters::raise(&m.reduction_db, st.reduction_db);
        if st.clipped > 0 {
            m.clips.fetch_add(st.clipped, Relaxed);
        }

        let mut op: [f64; 2] = [0.0; 2];
        for (a, b) in l.iter().zip(r.iter()) {
            op[0] = op[0].max(a.abs());
            op[1] = op[1].max(b.abs());
        }
        Meters::raise(&m.out_peak[0], op[0]);
        Meters::raise(&m.out_peak[1], op[1]);
        if m.viz.load(Relaxed) {
            m.ring.push(l, r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(f: f64, fs: f64, n: usize, amp: f64) -> Vec<f64> {
        (0..n).map(|i| amp * (2.0 * std::f64::consts::PI * f * i as f64 / fs).sin()).collect()
    }

    fn run(sound: &Sound, src: &[f64], fs: f64, block: usize) -> Vec<f64> {
        let bus = ParamBus::new(&sound.target(Headroom::Full, fs));
        let m = Meters::new();
        let mut c = Chain::new(fs, &bus);
        let mut out = Vec::new();
        for chunk in src.chunks(block) {
            let mut l = chunk.to_vec();
            let mut r = chunk.to_vec();
            c.process(&mut l, &mut r, &bus, &m);
            out.extend(l);
        }
        out
    }

    fn level_db(x: &[f64]) -> f64 {
        20.0 * x.iter().fold(0.0f64, |m, v| m.max(v.abs())).log10()
    }

    #[test]
    fn flat_is_transparent_in_level() {
        // Flat sound: unity magnitude everywhere (the bass guard's crossover
        // only rotates phase around 150 Hz).
        let fs = 48000.0;
        for f in [40.0, 150.0, 440.0, 5000.0] {
            let src = sine(f, fs, 48000, 0.5);
            let out = run(&Sound::default(), &src, fs, 512);
            let amp = (out[24000..].iter().map(|v| v * v).sum::<f64>() / 24000.0).sqrt() * 2f64.sqrt();
            assert!((amp - 0.5).abs() < 0.005, "{f} Hz {amp}");
        }
    }

    #[test]
    fn eq_band_changes_level_as_designed() {
        let fs = 48000.0;
        let mut s = Sound::default();
        s.bands[5] = 6.0; // 1 kHz
        s.limiter_on = false;
        let src = sine(1000.0, fs, 48000, 0.1);
        // No auto-headroom here: measure the raw filter.
        let bus = ParamBus::new(&s.target(Headroom::Off, fs));
        let m = Meters::new();
        let mut c = Chain::new(fs, &bus);
        let (mut l, mut r) = (src.clone(), src.clone());
        for (a, b) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            c.process(a, b, &bus, &m);
        }
        let gain = level_db(&l[24000..]) - level_db(&src);
        assert!((gain - s.response_db(1000.0, fs)).abs() < 0.05, "gain {gain}");
        assert!((gain - 6.0).abs() < 0.3);
    }

    #[test]
    fn auto_headroom_prevents_boost_above_full_scale() {
        let fs = 48000.0;
        let mut s = Sound::default();
        s.bands = [12.0; 10];
        s.preamp_db = 0.0;
        let pk = s.peak_db(fs);
        // Compensated bands: the curve follows the sliders (+12), small ripple only.
        assert!(pk > 11.5 && pk < 13.0, "peak {pk}");
        assert!((s.effective_preamp(Headroom::Full, fs) + pk).abs() < 1e-9);
        assert!((s.effective_preamp(Headroom::Balanced, fs) + pk - Headroom::ALLOWANCE_DB).abs() < 1e-9);
        assert_eq!(s.effective_preamp(Headroom::Off, fs), 0.0);
        // A user preamp that is already low enough is kept.
        s.preamp_db = -20.0;
        assert_eq!(s.effective_preamp(Headroom::Full, fs), -20.0);
    }

    #[test]
    fn preset_switch_ramps_instead_of_jumping() {
        let fs = 48000.0;
        let a = Sound::default();
        let mut b = Sound::default();
        b.preamp_db = -12.0;
        let bus = ParamBus::new(&a.target(Headroom::Full, fs));
        let m = Meters::new();
        let mut c = Chain::new(fs, &bus);
        let mut biggest_step: f64 = 0.0;
        // Fill the delay lines and let the crossover settle first.
        for _ in 0..40 {
            c.process(&mut vec![0.5; 256], &mut vec![0.5; 256], &bus, &m);
        }
        let mut prev = 0.5f64;
        bus.publish(&b.target(Headroom::Full, fs));
        for _ in 0..200 {
            let mut l = vec![0.5; 256];
            let mut r = vec![0.5; 256];
            c.process(&mut l, &mut r, &bus, &m);
            for v in &l {
                biggest_step = biggest_step.max((v - prev).abs());
                prev = *v;
            }
        }
        // -12 dB reached, never in one big step.
        assert!((prev - 0.5 * db_to_lin(-12.0)).abs() < 1e-3, "final {prev}");
        assert!(biggest_step < 0.01, "step {biggest_step}");
    }

    #[test]
    fn warm_bass_preset_gets_needed_headroom() {
        let p = crate::presets::builtin().into_iter().find(|p| p.name == "Warm Bass").unwrap();
        let s = p.sound;
        assert_eq!(s.preamp_db, -6.0);
        let fs = 48000.0;
        let eff = s.effective_preamp(Headroom::Full, fs);
        assert!(eff <= -6.0);
        assert!(eff + s.peak_db(fs) <= 1e-9);
    }

    #[test]
    fn hot_input_never_exceeds_ceiling() {
        let fs = 44100.0;
        let mut s = Sound::default();
        s.sub_db = 12.0;
        s.preamp_db = 6.0;
        let src = sine(50.0, fs, 44100, 1.0);
        let out = run(&s, &src, fs, 333);
        assert!(out.iter().all(|v| v.abs() <= db_to_lin(-1.0) + 1e-9));
    }

    #[test]
    fn bass_booster_curve_follows_sliders() {
        // eqMac-style "Bass Booster" slider positions: the drawn curve is the real one.
        let mut s = Sound::default();
        s.bands = [11.0, 8.5, 7.0, 5.0, 2.5, 0.0, 0.0, 0.0, 0.0, 0.0];
        for (i, f) in BANDS.iter().enumerate() {
            assert!((s.response_db(*f, 48000.0) - s.bands[i]).abs() < 0.3);
        }
        let pk = s.peak_db(48000.0);
        assert!(pk < 12.0, "peak {pk}");
        // Balanced headroom: about -5 dB, not -19.
        let eff = s.effective_preamp(Headroom::Balanced, 48000.0);
        assert!(eff > -6.0 && eff < -4.5, "preamp {eff}");
    }

    /// Investigation: a loud modern-master-like signal (kick at 55 Hz peaking
    /// -1 dBFS plus mid content) through Bass Booster with headroom Off.
    #[test]
    #[ignore]
    fn investigate_limiter_load() {
        let fs = 48000.0;
        let p = crate::presets::builtin().into_iter().find(|p| p.name == "Bass Booster").unwrap();
        let mut s = Sound::default();
        s.apply_tone(&p.sound);
        let n = (fs * 4.0) as usize;
        let src: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 / fs;
                let beat = t % 0.5; // 120 bpm kick
                let kick = (-beat * 18.0).exp() * (2.0 * std::f64::consts::PI * 55.0 * t).sin();
                let mids = 0.25 * (2.0 * std::f64::consts::PI * 440.0 * t).sin() + 0.15 * (2.0 * std::f64::consts::PI * 2500.0 * t).sin();
                0.6 * kick + mids
            })
            .collect();
        let pk = src.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        for (name, h) in [("Off", Headroom::Off), ("Balanced", Headroom::Balanced), ("Full", Headroom::Full)] {
            let bus = ParamBus::new(&s.target(h, fs));
            let m = Meters::new();
            let mut c = Chain::new(fs, &bus);
            let (mut worst, mut sum, mut blocks) = (0.0f64, 0.0, 0);
            let mut out_pk = 0.0f64;
            let mut bass_worst = 0.0f64;
            for ch in src.chunks(256) {
                let (mut l, mut r) = (ch.to_vec(), ch.to_vec());
                c.process(&mut l, &mut r, &bus, &m);
                let gr = Meters::take(&m.reduction_db) as f64;
                bass_worst = bass_worst.max(Meters::take(&m.bass_reduction_db) as f64);
                worst = worst.max(gr);
                sum += gr;
                blocks += 1;
                out_pk = out_pk.max(l.iter().fold(0.0f64, |a, v| a.max(v.abs())));
            }
            eprintln!(
                "{name:9} preamp {:+5.1} dB | input peak {:+.1} dBFS | full-mix limiter avg {:.1} dB, max {:.1} dB | bass band max {:.1} dB | clips {}",
                s.effective_preamp(h, fs),
                20.0 * pk.log10(),
                sum / blocks as f64,
                worst,
                bass_worst,
                m.clips.load(std::sync::atomic::Ordering::Relaxed)
            );
            let _ = out_pk;
        }
    }

    #[test]
    fn balance_attenuates_opposite_side_only() {
        let fs = 48000.0;
        let mut s = Sound::default();
        s.balance = 0.5;
        s.limiter_on = false;
        let bus = ParamBus::new(&s.target(Headroom::Full, fs));
        let m = Meters::new();
        let mut c = Chain::new(fs, &bus);
        let (mut l, mut r) = (vec![0.5; 4096], vec![0.5; 4096]);
        c.process(&mut l, &mut r, &bus, &m);
        assert!((l[4000] - 0.25).abs() < 1e-9 && (r[4000] - 0.5).abs() < 1e-9);
    }

    #[test]
    fn param_bus_roundtrip() {
        let s = Sound::default();
        let t = s.target(Headroom::Full, 48000.0);
        let bus = ParamBus::new(&t);
        let mut out = [0f32; TARGET_LEN];
        assert!(bus.read(&mut out));
        assert_eq!(out, t);
    }
}
