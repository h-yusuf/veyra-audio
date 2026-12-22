//! Application state and audio policy, main thread only.
//!
//! Owns the config and the engine. Reacts to output device changes,
//! sample-rate changes, disconnects, sleep/wake and permission problems.
//! UI code reads and mutates state through `with` / `get`, never holding the
//! borrow across a modal dialog.

use crate::audio::coreaudio::{self as ca, addr};
use crate::audio::devices::{self, Device};
use crate::audio::engine::Engine;
use crate::config::Config;
use crate::dsp::Sound;
use crate::presets::{self, Preset};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2_core_audio::{AudioObjectAddPropertyListenerBlock, AudioObjectID, AudioObjectPropertyAddress, AudioObjectRemovePropertyListenerBlock};
use objc2_foundation::NSTimer;
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

type Listener = RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>;

pub struct App {
    pub cfg: Config,
    path: Option<PathBuf>,
    pub engine: Engine,
    /// Current system output device.
    pub device: Option<Device>,
    /// Why processing is not running although it is switched on.
    pub problem: Option<String>,
    pub permission_problem: bool,
    /// True while the Mac sleeps (engine stopped, will resume).
    asleep: bool,
    device_listeners: Vec<(AudioObjectID, AudioObjectPropertyAddress, Listener)>,
    silent_since: Option<Instant>,
    save_timer: Option<Retained<NSTimer>>,
    change_timer: Option<Retained<NSTimer>>,
    health_timer: Option<Retained<NSTimer>>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static SYS_LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
}

pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(a.borrow_mut().as_mut().expect("app not initialised")))
}

pub fn get<R>(f: impl FnOnce(&App) -> R) -> R {
    APP.with(|a| f(a.borrow().as_ref().expect("app not initialised")))
}

pub fn ready() -> bool {
    APP.with(|a| a.try_borrow().map(|a| a.is_some()).unwrap_or(false))
}

pub fn init(path: Option<PathBuf>) {
    let cfg = path.as_deref().map(Config::load).unwrap_or_default();
    let device = devices::default_output().and_then(devices::info);
    let fs = device.as_ref().map(|d| d.rate).filter(|r| *r > 0.0).unwrap_or(48000.0);
    let engine = Engine::new(&cfg.sound.target(cfg.headroom, fs));
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            cfg,
            path,
            engine,
            device,
            problem: None,
            permission_problem: false,
            asleep: false,
            device_listeners: Vec::new(),
            silent_since: None,
            save_timer: None,
            change_timer: None,
            health_timer: None,
        })
    });
    listen_system();
}

fn listen(obj: AudioObjectID, selector: u32, scope: u32) -> Option<(AudioObjectID, AudioObjectPropertyAddress, Listener)> {
    let a = addr(selector, scope, ca::MAIN);
    let block: Listener = RcBlock::new(|_n: u32, _a: NonNull<AudioObjectPropertyAddress>| schedule_check());
    let st = unsafe { AudioObjectAddPropertyListenerBlock(obj, NonNull::from(&a), Some(DispatchQueue::main()), &*block as *const _ as *mut _) };
    (st == 0).then_some((obj, a, block))
}

fn listen_system() {
    let mut keep = vec![];
    for sel in [ca::HW_DEFAULT_OUTPUT, ca::HW_DEVICES] {
        if let Some((_, _, b)) = listen(ca::SYSTEM, sel, ca::GLOBAL) {
            keep.push(b);
        }
    }
    SYS_LISTENERS.with(|l| *l.borrow_mut() = keep);
}

/// Coalesce bursts of HAL notifications (a Bluetooth switch sends several).
pub fn schedule_check() {
    let block = RcBlock::new(|_t: NonNull<NSTimer>| {
        with(|a| a.change_timer = None);
        check_route();
        crate::ui::refresh();
    });
    let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.35, false, &block) };
    if let Some(old) = with(|a| a.change_timer.replace(t)) {
        old.invalidate();
    }
}

impl App {
    pub fn sample_rate(&self) -> f64 {
        self.engine
            .running
            .as_ref()
            .map(|r| r.rate)
            .or(self.device.as_ref().map(|d| d.rate))
            .filter(|r| *r > 0.0)
            .unwrap_or(48000.0)
    }

    pub fn effective_preamp(&self) -> f64 {
        self.cfg.sound.effective_preamp(self.cfg.headroom, self.sample_rate())
    }

    /// Push the current sound to the audio thread and remember it.
    pub fn publish(&mut self) {
        let t = self.cfg.sound.target(self.cfg.headroom, self.sample_rate());
        self.engine.shared.bus.publish(&t);
        if self.cfg.per_device {
            if let Some(d) = &self.device {
                self.cfg.profiles.insert(d.uid.clone(), self.cfg.sound.clone());
            }
        }
        self.schedule_save();
    }

    pub fn schedule_save(&mut self) {
        if self.path.is_none() {
            return;
        }
        let block = RcBlock::new(|_t: NonNull<NSTimer>| save_now());
        let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &block) };
        if let Some(old) = self.save_timer.replace(t) {
            old.invalidate();
        }
    }

    pub fn presets(&self) -> Vec<Preset> {
        let mut v = presets::builtin();
        v.extend(self.cfg.custom.iter().cloned());
        v
    }

    pub fn current_preset(&self) -> Option<String> {
        self.presets().into_iter().find(|p| self.cfg.sound.same_tone(&p.sound)).map(|p| p.name)
    }

    pub fn apply_preset(&mut self, name: &str) {
        if let Some(p) = self.presets().into_iter().find(|p| p.name == name) {
            self.cfg.sound.apply_tone(&p.sound);
            self.publish();
        }
    }

    pub fn status(&self) -> Status {
        if !self.cfg.enabled {
            Status::Off
        } else if let Some(p) = &self.problem {
            Status::Problem(p.clone())
        } else if self.asleep {
            Status::Paused
        } else if self.engine.is_running() {
            Status::Running
        } else {
            Status::Problem("Not running".into())
        }
    }

    fn unwatch_device(&mut self) {
        for (obj, a, b) in self.device_listeners.drain(..) {
            unsafe { AudioObjectRemovePropertyListenerBlock(obj, NonNull::from(&a), Some(DispatchQueue::main()), &*b as *const _ as *mut _) };
        }
    }

    fn watch_device(&mut self, id: AudioObjectID) {
        self.unwatch_device();
        for sel in [ca::DEV_ALIVE, ca::DEV_RATE, ca::DEV_STREAM_CONFIG] {
            let scope = if sel == ca::DEV_STREAM_CONFIG { ca::OUTPUT } else { ca::GLOBAL };
            if let Some(l) = listen(id, sel, scope) {
                self.device_listeners.push(l);
            }
        }
    }

    fn stop_engine(&mut self) {
        self.engine.stop();
        self.unwatch_device();
        if let Some(t) = self.health_timer.take() {
            t.invalidate();
        }
    }

    /// (Re)start on the current default output, restoring its profile.
    fn start_engine(&mut self) {
        self.stop_engine();
        self.problem = None;
        let Some(dev) = devices::default_output().and_then(devices::info) else {
            self.device = None;
            self.problem = Some("No output device".into());
            return;
        };
        let switched = self.device.as_ref().map(|d| d.uid != dev.uid).unwrap_or(true);
        if self.cfg.per_device && switched {
            if let Some(s) = self.cfg.profiles.get(&dev.uid) {
                self.cfg.sound = s.clone();
            }
        }
        self.device = Some(dev.clone());
        // Publish before start so the chain begins with this device's sound.
        let t = self.cfg.sound.target(self.cfg.headroom, dev.rate.max(1.0));
        self.engine.shared.bus.publish(&t);
        self.engine.shared.meters.heard.store(false, Relaxed);
        self.engine.shared.meters.hot_blocks.store(0, Relaxed);
        match self.engine.start(&dev) {
            Ok(()) => {
                self.watch_device(dev.id);
                self.silent_since = None;
                // Coefficients must match the real rate the route runs at.
                self.publish();
                self.start_health();
            }
            Err(e) => {
                eprintln!("veyra-audio: {e}");
                self.problem = Some(e);
                // Still follow this device so plugging/unplugging retries.
                self.watch_device(dev.id);
            }
        }
    }

    fn start_health(&mut self) {
        let block = RcBlock::new(|_t: NonNull<NSTimer>| health());
        let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, true, &block) };
        t.setTolerance(0.5);
        self.health_timer = Some(t);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Off,
    Running,
    Paused,
    Problem(String),
}

pub fn save_now() {
    let (cfg, path) = with(|a| {
        a.save_timer = None;
        (a.cfg.clone(), a.path.clone())
    });
    if let Some(p) = path {
        if let Err(e) = cfg.save(&p) {
            eprintln!("veyra-audio: could not save settings: {e}");
        }
    }
}

pub fn set_enabled(on: bool) {
    with(|a| {
        a.cfg.enabled = on;
        a.permission_problem = false;
        if on {
            a.start_engine();
        } else {
            a.stop_engine();
            a.problem = None;
        }
        a.schedule_save();
    });
    crate::ui::refresh();
}

/// Called after HAL changes: restart if the output, its rate or its
/// presence changed; retry if we were waiting for a usable device.
pub fn check_route() {
    with(|a| {
        let new = devices::default_output().and_then(devices::info);
        if !a.cfg.enabled || a.asleep {
            if a.cfg.per_device && new.as_ref().map(|d| d.uid.as_str()) != a.device.as_ref().map(|d| d.uid.as_str()) {
                if let Some(s) = new.as_ref().and_then(|d| a.cfg.profiles.get(&d.uid)) {
                    a.cfg.sound = s.clone();
                    let t = a.cfg.sound.target(a.cfg.headroom, a.sample_rate());
                    a.engine.shared.bus.publish(&t);
                }
            }
            a.device = new;
            return;
        }
        let restart = match (&a.engine.running, &new) {
            (Some(r), Some(n)) => r.device.uid != n.uid || !devices::is_alive(r.device.id) || (n.rate - r.rate).abs() > 0.5 || n.out_channels != r.device.out_channels,
            (Some(_), None) => true,
            (None, _) => !a.permission_problem,
        };
        if restart {
            a.start_engine();
        } else if let Some(n) = new {
            a.device = Some(n);
        }
    });
}

pub fn will_sleep() {
    with(|a| {
        if a.engine.is_running() {
            a.stop_engine();
        }
        a.asleep = true;
    });
}

pub fn did_wake() {
    // Give Bluetooth and USB devices a moment to come back first.
    let block = RcBlock::new(|_t: NonNull<NSTimer>| {
        with(|a| {
            a.asleep = false;
            if a.cfg.enabled {
                a.start_engine();
            }
        });
        crate::ui::refresh();
    });
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.5, false, &block) };
}

/// Once a second while processing:
/// - feedback: input far above full scale for 2 s -> stop.
/// - permission: until real audio has been heard once, other apps playing but
///   the tap delivering pure digital silence for 8 s means macOS is withholding
///   system audio -> stop (normal audio returns) and explain.
fn health() {
    let mut changed = false;
    with(|a| {
        let Some(run) = &a.engine.running else { return };
        let m = &a.engine.shared.meters;
        if m.hot_blocks.swap(0, Relaxed) > (run.rate as u32 / run.latency.buffer_frames.max(1)) {
            a.stop_engine();
            a.problem = Some("Stopped: audio feedback detected. Another audio tool may be re-playing the output.".into());
            changed = true;
            return;
        }
        if a.cfg.audio_verified {
            return;
        }
        if m.heard.load(Relaxed) {
            a.cfg.audio_verified = true;
            a.schedule_save();
            changed = true;
            return;
        }
        let dev = run.device.id;
        let own = a.engine.own_process();
        if devices::others_playing(own, dev) {
            let since = *a.silent_since.get_or_insert_with(Instant::now);
            if since.elapsed().as_secs_f64() > 8.0 {
                a.stop_engine();
                a.permission_problem = true;
                a.problem = Some("macOS is not sharing system audio. Allow Veyra Audio in Privacy & Security › Screen & System Audio Recording, then turn it on again.".into());
                changed = true;
            }
        } else {
            a.silent_since = None;
        }
    });
    if changed {
        crate::ui::refresh();
    }
}

pub fn shutdown() {
    if ready() {
        with(|a| a.stop_engine());
        save_now();
    }
}

pub fn default_path() -> PathBuf {
    crate::config::default_path()
}

pub fn set_sound(f: impl FnOnce(&mut Sound)) {
    with(|a| {
        f(&mut a.cfg.sound);
        a.publish();
    });
}
