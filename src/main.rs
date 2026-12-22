//! Veyra Audio: a native macOS menu bar equalizer for all system audio.
//!
//!   veyra-audio                     run as a menu bar app
//!   veyra-audio --probe [secs] [preset]  headless: process real system audio, print meters
//!   veyra-audio --config PATH       use another settings file (testing)
//!   veyra-audio --open-window       open the equalizer window at launch (benchmark)
//!   veyra-audio --bench-dsp [secs]  headless: time the full DSP chain on synthetic audio
//!   veyra-audio --set-output UID     make UID the system default output
//!   veyra-audio --measure-eq UID    play test tones to the default output, tap device UID, print gain per frequency
//!   veyra-audio --screenshots DIR   render the UI to PNGs and quit (uses a throwaway config)
//!   veyra-audio --write-iconset DIR export the app icon

mod app;
mod audio;
mod config;
mod diagnostics;
mod dsp;
mod presets;
mod ui;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |flag: &str| args.iter().position(|a| a == flag).map(|i| args.get(i + 1).cloned());
    if let Some(v) = arg("--probe") {
        let preset = args.iter().position(|a| a == "--probe").and_then(|i| args.get(i + 2)).cloned();
        return bench::probe(v.and_then(|s| s.parse().ok()).unwrap_or(5.0), preset);
    }
    if let Some(Some(uid)) = arg("--set-output") {
        let d = audio::devices::outputs().into_iter().find(|d| d.uid == uid);
        return println!("{:?}", d.map(|d| audio::devices::set_default_output(d.id)));
    }
    if let Some(Some(uid)) = arg("--measure-eq") {
        return bench::measure(&uid);
    }
    if let Some(v) = arg("--bench-dsp") {
        return bench::dsp(v.and_then(|s| s.parse().ok()).unwrap_or(10.0));
    }
    if let Some(Some(dir)) = arg("--write-iconset") {
        return ui::icon::write_iconset(&PathBuf::from(dir));
    }
    let demo = arg("--screenshots").flatten().map(PathBuf::from);

    let mtm = MainThreadMarker::new().expect("must start on the main thread");
    let live_audio = demo.is_none() || std::env::var("VEYRA_SHOTS_LIVE").is_ok_and(|v| v == "1");
    if live_audio && another_instance() {
        // Two instances would each tap the other's output and play the
        // system audio twice. Hand over to the running one.
        eprintln!("veyra-audio: already running");
        return;
    }
    let app = NSApplication::sharedApplication(mtm);
    // Menu bar utility: no Dock icon (LSUIElement in the bundle does the same).
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let config = arg("--config").flatten().map(PathBuf::from).unwrap_or_else(app::default_path);
    app::init(if demo.is_some() { None } else { Some(config) });
    let delegate = ui::menubar::AppDelegate::new(mtm, demo);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}

mod bench;

fn another_instance() -> bool {
    use objc2_app_kit::NSRunningApplication;
    let me = std::process::id() as i32;
    let id = objc2_foundation::NSString::from_str("app.veyra.audio");
    let others = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    let mut found = false;
    for a in others.iter().filter(|a| a.processIdentifier() != me) {
        a.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
        found = true;
    }
    found
}
