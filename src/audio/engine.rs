//! Engine lifecycle and the real-time IO proc.
//!
//! Main thread: start/stop, owns the route and the IO proc registration.
//! IO thread: `io_proc` only. It touches nothing but the preallocated `Io`
//! block and atomics in `Shared`: no allocation, locks, syscalls or logging.

use super::coreaudio::*;
use super::devices::{self, Device};
use super::routing::{self, Route};
use crate::dsp::{Chain, Meters, ParamBus, Target};
use objc2_core_audio::{AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop, AudioObjectID};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

const CHUNK: usize = 4096;
const FADE_S: f64 = 0.04;
/// IO buffer we ask for: 256 frames = 5.3 ms at 48 kHz.
const BUFFER_FRAMES: u32 = 256;

pub struct Shared {
    pub bus: ParamBus,
    pub meters: Meters,
    stopping: AtomicBool,
    /// Last measured (output time - input time) of an IO cycle, ns.
    pub io_delay_ns: AtomicU64,
}

impl Shared {
    pub fn new(t: &Target) -> Arc<Shared> {
        Arc::new(Shared { bus: ParamBus::new(t), meters: Meters::new(), stopping: AtomicBool::new(false), io_delay_ns: AtomicU64::new(0) })
    }
}

struct Io {
    chain: Chain,
    shared: Arc<Shared>,
    l: Vec<f64>,
    r: Vec<f64>,
    fade: f64,
    fade_step: f64,
    tap_channels: u32,
    tb_num: u64,
    tb_den: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Latency {
    pub buffer_frames: u32,
    pub dsp_frames: usize,
    pub rate: f64,
}

pub struct Running {
    pub device: Device,
    pub rate: f64,
    pub latency: Latency,
    route: Route,
    proc_id: AudioDeviceIOProcID,
    io: *mut Io,
}

#[repr(C)]
struct TimebaseInfo {
    numer: u32,
    denom: u32,
}
unsafe extern "C" {
    fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
}

const HOST_TIME_VALID: u32 = 1 << 1;

/// Find the sample position of input channel `ch` (counting across buffers).
#[inline]
unsafe fn locate(list: &AudioBufferList, ch: u32) -> Option<(*const f32, usize, usize)> {
    let bufs = unsafe { std::slice::from_raw_parts(std::ptr::addr_of!(list.mBuffers) as *const AudioBuffer, list.mNumberBuffers as usize) };
    let mut base = 0;
    for b in bufs {
        let n = b.mNumberChannels;
        if ch < base + n && !b.mData.is_null() && n > 0 {
            let frames = b.mDataByteSize as usize / (4 * n as usize);
            return Some(((b.mData as *const f32).wrapping_add((ch - base) as usize), n as usize, frames));
        }
        base += n;
    }
    None
}

fn total_channels(list: &AudioBufferList) -> u32 {
    let bufs = unsafe { std::slice::from_raw_parts(std::ptr::addr_of!(list.mBuffers) as *const AudioBuffer, list.mNumberBuffers as usize) };
    bufs.iter().map(|b| b.mNumberChannels).sum()
}

unsafe extern "C-unwind" fn io_proc(
    _dev: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    in_time: NonNull<AudioTimeStamp>,
    mut output: NonNull<AudioBufferList>,
    out_time: NonNull<AudioTimeStamp>,
    client: *mut c_void,
) -> i32 {
    let t0 = Instant::now();
    let io = unsafe { &mut *(client as *mut Io) };
    let (input, output) = unsafe { (input.as_ref(), output.as_mut()) };

    // Output buffers: zero everything first, then fill the first two channels.
    let obufs = unsafe { std::slice::from_raw_parts_mut(std::ptr::addr_of_mut!(output.mBuffers) as *mut AudioBuffer, output.mNumberBuffers as usize) };
    for b in obufs.iter() {
        if !b.mData.is_null() {
            unsafe { std::ptr::write_bytes(b.mData as *mut u8, 0, b.mDataByteSize as usize) };
        }
    }
    // The tap's channels come last (device inputs, if any, come first).
    // Its first two channels are left/right; a mono tap feeds both.
    let tin = total_channels(input);
    if tin == 0 {
        return 0;
    }
    let first = tin.saturating_sub(io.tap_channels);
    let (li, ri) = if tin - first >= 2 { (first, first + 1) } else { (first, first) };
    let (Some((lp, ls, lf)), Some((rp, rs, rf))) = (unsafe { locate(input, li) }, unsafe { locate(input, ri) }) else { return 0 };
    let ototal = total_channels(output);
    let Some((olp, ols, olf)) = (unsafe { locate(output, 0) }) else { return 0 };
    let oright = if ototal >= 2 { unsafe { locate(output, 1) } } else { None };

    let frames = lf.min(rf).min(olf);
    let stopping = io.shared.stopping.load(Relaxed);
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(CHUNK);
        let (l, r) = (&mut io.l[..n], &mut io.r[..n]);
        for i in 0..n {
            unsafe {
                l[i] = *lp.add((done + i) * ls) as f64;
                r[i] = *rp.add((done + i) * rs) as f64;
            }
        }
        io.chain.process(l, r, &io.shared.bus, &io.shared.meters);
        // Fade in after start, out before stop: no pops either way.
        for i in 0..n {
            if stopping {
                io.fade = (io.fade - io.fade_step).max(0.0);
            } else if io.fade < 1.0 {
                io.fade = (io.fade + io.fade_step).min(1.0);
            }
            l[i] *= io.fade;
            r[i] *= io.fade;
        }
        unsafe {
            match oright {
                Some((orp, ors, _)) => {
                    for i in 0..n {
                        *olp.cast_mut().add((done + i) * ols) = l[i] as f32;
                        *orp.cast_mut().add((done + i) * ors) = r[i] as f32;
                    }
                }
                None => {
                    for i in 0..n {
                        *olp.cast_mut().add((done + i) * ols) = (0.5 * (l[i] + r[i])) as f32;
                    }
                }
            }
        }
        // Channels beyond L/R (surround, multichannel interfaces) pass through
        // unprocessed instead of going silent.
        let gain = io.fade as f32;
        for c in 2..ototal.min(tin - first) {
            if let (Some((ip, is, _)), Some((op, os, _))) = unsafe { (locate(input, first + c), locate(output, c)) } {
                for i in 0..n {
                    unsafe { *op.cast_mut().add((done + i) * os) = *ip.add((done + i) * is) * gain };
                }
            }
        }
        done += n;
    }

    let m = &io.shared.meters;
    let (it, ot) = unsafe { (in_time.as_ref(), out_time.as_ref()) };
    if it.mFlags.0 & HOST_TIME_VALID != 0 && ot.mFlags.0 & HOST_TIME_VALID != 0 && ot.mHostTime > it.mHostTime {
        let ns = (ot.mHostTime - it.mHostTime) * io.tb_num / io.tb_den;
        io.shared.io_delay_ns.store(ns, Relaxed);
    }
    let busy = t0.elapsed().as_nanos() as u64;
    m.callbacks.fetch_add(1, Relaxed);
    m.frames.fetch_add(frames as u64, Relaxed);
    m.busy_ns.fetch_add(busy, Relaxed);
    if busy > m.max_busy_ns.load(Relaxed) {
        m.max_busy_ns.store(busy, Relaxed);
    }
    0
}

/// Turn off every aggregate input stream except the tap's, so an output
/// device that also has a microphone (headsets, AirPods) never opens it.
fn tap_only_inputs(agg: AudioObjectID, proc_id: AudioDeviceIOProcID) {
    let Ok(streams) = get_vec::<u32>(agg, addr(DEV_STREAMS, INPUT, MAIN)) else { return };
    if streams.len() < 2 {
        return;
    }
    let Some(pid) = proc_id else { return };
    // struct { void* mIOProc; UInt32 mNumberStreams; UInt32 mStreamIsOn[n]; }
    let n = streams.len();
    let mut raw = vec![0u8; 8 + 4 + 4 * n];
    raw[..8].copy_from_slice(&(pid as usize as u64).to_ne_bytes());
    raw[8..12].copy_from_slice(&(n as u32).to_ne_bytes());
    for i in 0..n {
        let on = (i == n - 1) as u32;
        raw[12 + 4 * i..16 + 4 * i].copy_from_slice(&on.to_ne_bytes());
    }
    let a = addr(DEV_IOPROC_USAGE, INPUT, MAIN);
    unsafe {
        objc2_core_audio::AudioObjectSetPropertyData(agg, NonNull::from(&a), 0, std::ptr::null(), raw.len() as u32, NonNull::new_unchecked(raw.as_mut_ptr().cast()));
    }
}

pub struct Engine {
    pub shared: Arc<Shared>,
    pub running: Option<Running>,
    own: AudioObjectID,
}

impl Engine {
    pub fn new(t: &Target) -> Engine {
        Engine { shared: Shared::new(t), running: None, own: devices::own_process() }
    }

    pub fn own_process(&mut self) -> AudioObjectID {
        if self.own == UNKNOWN {
            self.own = devices::own_process();
        }
        self.own
    }

    /// Route system audio through the DSP to `device`.
    pub fn start(&mut self, device: &Device) -> Result<(), String> {
        self.stop();
        let own = self.own_process();
        if own == UNKNOWN {
            // Without our own process object the tap would capture our output (feedback).
            return Err("Core Audio did not report this app's process; not starting to avoid feedback".into());
        }
        let route = routing::create(device, own)?;
        let agg = route.aggregate;
        let fail = |route: &Route, msg: String| {
            routing::destroy(route);
            Err(msg)
        };

        let _ = set(agg, addr(DEV_BUFFER_FRAMES, GLOBAL, MAIN), &BUFFER_FRAMES);
        let rate = get::<f64>(agg, addr(DEV_RATE, GLOBAL, MAIN)).unwrap_or(device.rate);
        if !(8000.0..=768_000.0).contains(&rate) {
            return fail(&route, format!("Unsupported sample rate {rate}"));
        }
        let buffer_frames = get::<u32>(agg, addr(DEV_BUFFER_FRAMES, GLOBAL, MAIN)).unwrap_or(BUFFER_FRAMES);

        self.shared.stopping.store(false, Relaxed);
        let chain = Chain::new(rate, &self.shared.bus);
        let dsp_frames = chain.latency_frames();
        let mut tb = TimebaseInfo { numer: 1, denom: 1 };
        unsafe { mach_timebase_info(&mut tb) };
        let io = Box::into_raw(Box::new(Io {
            chain,
            shared: self.shared.clone(),
            l: vec![0.0; CHUNK],
            r: vec![0.0; CHUNK],
            fade: 0.0,
            fade_step: 1.0 / (FADE_S * rate),
            tap_channels: route.tap_channels,
            tb_num: tb.numer.max(1) as u64,
            tb_den: tb.denom.max(1) as u64,
        }));
        let mut proc_id: AudioDeviceIOProcID = None;
        let st = unsafe { AudioDeviceCreateIOProcID(agg, Some(io_proc), io.cast(), NonNull::from(&mut proc_id)) };
        if st != 0 || proc_id.is_none() {
            drop(unsafe { Box::from_raw(io) });
            return fail(&route, format!("Could not attach to the audio route ({})", status_text(st)));
        }
        tap_only_inputs(agg, proc_id);
        let st = unsafe { AudioDeviceStart(agg, proc_id) };
        if st != 0 {
            unsafe { AudioDeviceDestroyIOProcID(agg, proc_id) };
            drop(unsafe { Box::from_raw(io) });
            return fail(&route, format!("Could not start audio ({})", status_text(st)));
        }
        self.running = Some(Running {
            device: device.clone(),
            rate,
            latency: Latency { buffer_frames, dsp_frames, rate },
            route,
            proc_id,
            io,
        });
        Ok(())
    }

    /// Fade out, stop the IO proc, destroy the route. Normal audio resumes.
    pub fn stop(&mut self) {
        let Some(r) = self.running.take() else { return };
        self.shared.stopping.store(true, Relaxed);
        if devices::is_alive(r.device.id) {
            std::thread::sleep(Duration::from_secs_f64(FADE_S + 0.015));
        }
        unsafe {
            AudioDeviceStop(r.route.aggregate, r.proc_id);
            AudioDeviceDestroyIOProcID(r.route.aggregate, r.proc_id);
        }
        routing::destroy(&r.route);
        // The IO proc is gone: safe to free its state.
        drop(unsafe { Box::from_raw(r.io) });
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}
