//! Real resource measurements of this process (no estimates).

use crate::audio::engine::Shared;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

/// CPU seconds used by this process so far (user + system).
pub fn cpu_seconds() -> f64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let t = |tv: libc::timeval| tv.tv_sec as f64 + tv.tv_usec as f64 / 1e6;
    t(ru.ru_utime) + t(ru.ru_stime)
}

/// Physical memory footprint (what Activity Monitor shows as "Memory"), bytes.
pub fn footprint() -> u64 {
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::proc_pid_rusage(std::process::id() as i32, libc::RUSAGE_INFO_V2, &mut info as *mut _ as *mut libc::rusage_info_t) };
    if r == 0 { info.ri_phys_footprint } else { 0 }
}

/// Rates over the interval between two `sample` calls.
pub struct Probe {
    at: Instant,
    cpu: f64,
    busy_ns: u64,
}

#[derive(Default, Clone, Debug)]
pub struct Reading {
    /// Process CPU, percent of one core.
    pub cpu_pct: f64,
    /// Time inside the audio callback, percent of real time.
    pub dsp_pct: f64,
    pub footprint_mb: f64,
    pub max_callback_us: f64,
    pub io_delay_ms: f64,
}

impl Probe {
    pub fn new(shared: &Shared) -> Probe {
        Probe { at: Instant::now(), cpu: cpu_seconds(), busy_ns: shared.meters.busy_ns.load(Relaxed) }
    }

    pub fn sample(&mut self, shared: &Shared) -> Reading {
        let now = Instant::now();
        let dt = now.duration_since(self.at).as_secs_f64().max(1e-6);
        let cpu = cpu_seconds();
        let busy = shared.meters.busy_ns.load(Relaxed);
        let r = Reading {
            cpu_pct: 100.0 * (cpu - self.cpu) / dt,
            dsp_pct: 100.0 * (busy.saturating_sub(self.busy_ns)) as f64 / 1e9 / dt,
            footprint_mb: footprint() as f64 / 1_048_576.0,
            max_callback_us: shared.meters.max_busy_ns.load(Relaxed) as f64 / 1e3,
            io_delay_ms: shared.io_delay_ns.load(Relaxed) as f64 / 1e6,
        };
        self.at = now;
        self.cpu = cpu;
        self.busy_ns = busy;
        r
    }
}
