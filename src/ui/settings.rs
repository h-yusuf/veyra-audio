//! Settings tab, permission onboarding, launch at login, preset dialogs and
//! AutoEQ import/export.

use super::*;
use crate::app;
use crate::diagnostics::Probe;
use crate::dsp::Sound;
use crate::presets::{Preset, autoeq, manager::is_builtin};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSModalResponseOK, NSOpenPanel, NSSavePanel, NSWorkspace};
use objc2_foundation::NSURL;
use std::cell::RefCell;

struct Tab {
    headroom: Retained<NSPopUpButton>,
    permission: Retained<NSTextField>,
    diag: Retained<NSTextField>,
    probe: Option<Probe>,
    frames: u32,
}

thread_local! {
    static TAB: RefCell<Option<Tab>> = const { RefCell::new(None) };
}

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

fn main_app_service() -> Option<Retained<AnyObject>> {
    let cls = AnyClass::get(c"SMAppService")?;
    unsafe { msg_send![cls, mainAppService] }
}

pub fn login_enabled() -> bool {
    // SMAppServiceStatusEnabled = 1
    main_app_service().is_some_and(|s| {
        let st: isize = unsafe { msg_send![&*s, status] };
        st == 1
    })
}

pub fn set_login(on: bool) {
    let Some(s) = main_app_service() else { return };
    let mut err: *mut AnyObject = std::ptr::null_mut();
    let ok: bool = unsafe {
        if on { msg_send![&*s, registerAndReturnError: &mut err] } else { msg_send![&*s, unregisterAndReturnError: &mut err] }
    };
    if !ok {
        let status: isize = unsafe { msg_send![&*s, status] };
        if let Some(mtm) = MainThreadMarker::new() {
            let text = if status == 2 {
                "macOS needs your approval: open System Settings › General › Login Items and switch on Veyra Audio.".to_string()
            } else {
                "macOS did not accept the login item. Move Veyra Audio to the Applications folder and try again.".to_string()
            };
            alert(mtm, "Launch at login", &text);
        }
    }
}

pub fn open_privacy() {
    let url = NSURL::URLWithString(&NSString::from_str("x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture"));
    if let Some(u) = url {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}

fn heading(mtm: MainThreadMarker, v: &NSView, t: &str, y: f64) {
    let l = label(mtm, v, t, rect(12.0, y, 400.0, 16.0), 12.0, false);
    l.setFont(Some(&font(12.0, true)));
}

pub fn build_tab(mtm: MainThreadMarker, v: &Flipped, checks: &mut Vec<(isize, Retained<NSButton>)>) {
    let w = 620.0;
    heading(mtm, v, "General", 12.0);
    checks.push((T_LOGIN, checkbox(mtm, v, "Launch at login", rect(10.0, 34.0, 400.0, 20.0), T_LOGIN)));
    label(mtm, v, "Headroom for boosts", rect(12.0, 60.0, 140.0, 16.0), 13.0, false);
    let headroom = popup(mtm, v, rect(152.0, 57.0, 220.0, 22.0), T_HEADROOM);
    let names: Vec<String> = crate::dsp::Headroom::ALL.iter().map(|h| h.label().to_string()).collect();
    set_items(&headroom, &names, None);
    headroom.setToolTip(Some(&NSString::from_str(
        "Balanced lowers the preamp by the boost beyond 6 dB and lets the limiter catch rare peaks. Full lowers it by the whole boost. Off leaves the preamp alone.",
    )));
    checks.push((T_PER_DEVICE, checkbox(mtm, v, "Remember the sound for each output device and restore it on switch", rect(10.0, 82.0, 560.0, 20.0), T_PER_DEVICE)));

    heading(mtm, v, "System audio permission", 120.0);
    let permission = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
    permission.setFont(Some(&font(11.0, false)));
    permission.setTextColor(Some(&NSColor::secondaryLabelColor()));
    permission.setFrame(rect(12.0, 142.0, w - 24.0, 44.0));
    v.addSubview(&permission);
    let b = button(mtm, v, "Open Privacy Settings", rect(8.0, 190.0, 180.0, 24.0), T_PRIVACY);
    b.setControlSize(NSControlSize::Small);

    heading(mtm, v, "Diagnostics (measured live)", 232.0);
    let diag = NSTextField::wrappingLabelWithString(&NSString::from_str("Open this tab to measure."), mtm);
    diag.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { objc2_app_kit::NSFontWeightRegular })));
    diag.setTextColor(Some(&NSColor::secondaryLabelColor()));
    diag.setFrame(rect(12.0, 254.0, w - 24.0, 110.0));
    v.addSubview(&diag);

    heading(mtm, v, "Privacy", 376.0);
    let p = NSTextField::wrappingLabelWithString(
        &NSString::from_str(
            "All processing happens in memory on this Mac. Veyra Audio never records, stores or transmits audio, and has no accounts, ads, subscriptions or telemetry.",
        ),
        mtm,
    );
    p.setFont(Some(&font(11.0, false)));
    p.setTextColor(Some(&NSColor::secondaryLabelColor()));
    p.setFrame(rect(12.0, 398.0, w - 24.0, 32.0));
    v.addSubview(&p);
    let ver = format!("Veyra Audio {} · free and open source", env!("CARGO_PKG_VERSION"));
    label(mtm, v, &ver, rect(12.0, 446.0, 400.0, 16.0), 11.0, true);
    small_quit(mtm, v);
    TAB.with(|t| *t.borrow_mut() = Some(Tab { headroom, permission, diag, probe: None, frames: 0 }));
}

fn small_quit(mtm: MainThreadMarker, v: &NSView) {
    let q = button(mtm, v, "Quit Veyra Audio", rect(620.0 - 150.0, 440.0, 140.0, 24.0), T_QUIT);
    q.setControlSize(NSControlSize::Small);
}

pub fn refresh_tab() {
    TAB.with(|t| {
        let t = t.borrow();
        let Some(t) = t.as_ref() else { return };
        let h = app::get(|a| a.cfg.headroom);
        t.headroom.selectItemAtIndex(crate::dsp::Headroom::ALL.iter().position(|x| *x == h).unwrap_or(0) as isize);
        let txt = app::get(|a| {
            if a.permission_problem {
                "Not available: macOS is not sharing system audio with Veyra Audio. Turn it on in Privacy & Security › Screen & System Audio Recording (Veyra Audio, \"System Audio Recording Only\"), then switch processing on again."
            } else if a.cfg.audio_verified {
                "Working: Veyra Audio has received system audio. You can review or revoke access in Privacy & Security › Screen & System Audio Recording."
            } else {
                "Not confirmed yet. macOS asks the first time processing starts. If you declined, allow Veyra Audio in Privacy & Security › Screen & System Audio Recording. Your normal audio keeps working either way."
            }
        });
        set_text(&t.permission, txt);
    });
}

/// 30 fps from the display timer; measures once a second.
pub fn tick() {
    TAB.with(|t| {
        let mut t = t.borrow_mut();
        let Some(t) = t.as_mut() else { return };
        t.frames += 1;
        if t.frames % 30 != 0 {
            return;
        }
        app::get(|a| {
            // The first second only starts the measurement window.
            let Some(probe) = t.probe.as_mut() else {
                t.probe = Some(Probe::new(&a.engine.shared));
                return set_text(&t.diag, "Measuring…");
            };
            let r = probe.sample(&a.engine.shared);
            let mut s = String::new();
            match &a.engine.running {
                Some(run) => {
                    let l = &run.latency;
                    s += &format!("Engine     running on {} at {:.0} Hz\n", run.device.name, run.rate);
                    s += &format!(
                        "Latency    IO buffer {} frames ({:.1} ms) · protection {:.1} ms · tap→output {:.1} ms (HAL timestamps)\n",
                        l.buffer_frames,
                        l.buffer_frames as f64 / l.rate * 1000.0,
                        l.dsp_frames as f64 / l.rate * 1000.0,
                        r.io_delay_ms
                    );
                    s += &format!("DSP        {:.2}% of real time · slowest callback {:.0} µs\n", r.dsp_pct, r.max_callback_us);
                }
                None => s += "Engine     stopped (no audio processing, no audio thread)\n",
            }
            s += &format!("Process    CPU {:.1}% (incl. this display) · memory {:.1} MB", r.cpu_pct, r.footprint_mb);
            set_text(&t.diag, &s);
        });
    });
}

/// First launch: explain the permission before macOS asks.
pub fn onboarding(mtm: MainThreadMarker) {
    let a = NSAlert::new(mtm);
    a.setMessageText(&NSString::from_str("Process your Mac's audio with Veyra Audio?"));
    a.setInformativeText(&NSString::from_str(
        "To equalize everything you hear, Veyra Audio routes system audio through its equalizer. macOS will ask for permission to access system audio (\"Screen & System Audio Recording\").\n\nAudio is processed in memory only. It is never recorded, stored or sent anywhere. If you decline, your sound simply stays as it is.",
    ));
    a.addButtonWithTitle(&NSString::from_str("Continue"));
    a.addButtonWithTitle(&NSString::from_str("Not Now"));
    NSApplication::sharedApplication(mtm).activate();
    let r = a.runModal();
    app::with(|a| {
        a.cfg.onboarded = true;
        a.schedule_save();
    });
    if r == NSAlertFirstButtonReturn {
        app::set_enabled(true);
    }
    refresh();
}

fn ask_name(mtm: MainThreadMarker, title: &str, initial: &str) -> Option<String> {
    let a = NSAlert::new(mtm);
    a.setMessageText(&NSString::from_str(title));
    a.addButtonWithTitle(&NSString::from_str("Save"));
    a.addButtonWithTitle(&NSString::from_str("Cancel"));
    let f = NSTextField::new(mtm);
    f.setFrame(rect(0.0, 0.0, 240.0, 22.0));
    f.setStringValue(&NSString::from_str(initial));
    a.setAccessoryView(Some(&f));
    a.window().setInitialFirstResponder(Some(&f));
    NSApplication::sharedApplication(mtm).activate();
    (a.runModal() == NSAlertFirstButtonReturn).then(|| f.stringValue().to_string().trim().to_string()).filter(|s| !s.is_empty())
}

pub fn save_preset_dialog(mtm: MainThreadMarker) {
    let Some(name) = ask_name(mtm, "Save preset", "My Preset") else { return };
    if is_builtin(&name) {
        alert(mtm, "Name in use", "Built-in presets can't be replaced. Choose another name.");
        return;
    }
    app::with(|a| {
        let p = Preset { name: name.clone(), sound: a.cfg.sound.clone() };
        match a.cfg.custom.iter_mut().find(|c| c.name == name) {
            Some(c) => *c = p,
            None => a.cfg.custom.push(p),
        }
        a.schedule_save();
    });
    refresh();
}

pub fn delete_preset_dialog(mtm: MainThreadMarker) {
    let Some(name) = app::get(|a| a.current_preset()).filter(|n| !is_builtin(n)) else {
        alert(mtm, "Delete preset", "Select one of your own presets first. Built-in presets can't be deleted.");
        return;
    };
    let a = NSAlert::new(mtm);
    a.setMessageText(&NSString::from_str(&format!("Delete \"{name}\"?")));
    a.addButtonWithTitle(&NSString::from_str("Delete"));
    a.addButtonWithTitle(&NSString::from_str("Cancel"));
    if a.runModal() == NSAlertFirstButtonReturn {
        app::with(|a| {
            a.cfg.custom.retain(|c| c.name != name);
            a.schedule_save();
        });
        refresh();
    }
}

pub fn import_dialog(mtm: MainThreadMarker) {
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setMessage(Some(&NSString::from_str("Choose an AutoEQ ParametricEQ.txt or Equalizer APO config")));
    NSApplication::sharedApplication(mtm).activate();
    if panel.runModal() != NSModalResponseOK {
        return;
    }
    let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) else { return };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return alert(mtm, "Import failed", &e.to_string()),
    };
    let parsed = autoeq::parse(&text);
    if parsed.filters.is_empty() {
        return alert(mtm, "Nothing to import", "No parametric filters (\"Filter: ON PK Fc … Gain … Q …\") were found in this file.");
    }
    let stem = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Imported".into());
    let mut sound = Sound::default();
    sound.filters = parsed.filters.clone();
    sound.preamp_db = parsed.preamp.unwrap_or(0.0);
    let name = app::with(|a| {
        let mut name = stem.clone();
        let mut n = 2;
        while a.presets().iter().any(|p| p.name == name) {
            name = format!("{stem} {n}");
            n += 1;
        }
        a.cfg.custom.push(Preset { name: name.clone(), sound: sound.clone() });
        a.cfg.sound.apply_tone(&sound);
        a.publish();
        name
    });
    let mut msg = format!("Imported {} filters as preset \"{name}\".", parsed.filters.len());
    if parsed.skipped > 0 {
        msg += &format!(" {} unsupported line(s) were skipped (Veyra Audio supports up to 16 PK/LS/HS/LP/HP/NO filters).", parsed.skipped);
    }
    super::equalizer::rebuild_rows(mtm);
    alert(mtm, "AutoEQ import", &msg);
}

pub fn export_dialog(mtm: MainThreadMarker) {
    let panel = NSSavePanel::savePanel(mtm);
    let name = app::get(|a| a.current_preset()).unwrap_or_else(|| "Veyra Audio".into());
    panel.setNameFieldStringValue(&NSString::from_str(&format!("{name} ParametricEQ.txt")));
    NSApplication::sharedApplication(mtm).activate();
    if panel.runModal() != NSModalResponseOK {
        return;
    }
    let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| p.to_string()) else { return };
    let text = app::get(|a| autoeq::export(&a.cfg.sound, a.effective_preamp()));
    if let Err(e) = std::fs::write(&path, text) {
        alert(mtm, "Export failed", &e.to_string());
    }
}

/// `--screenshots DIR`: render the popover and each window tab to PNG, then quit.
/// With VEYRA_SHOTS_LIVE=1 it first processes real system audio for 2 s with
/// the display running, so the shots show live spectrum and meters.
pub fn screenshots(mtm: MainThreadMarker, dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    if std::env::var("VEYRA_SHOTS_LIVE").is_ok_and(|v| v == "1") {
        app::with(|a| a.apply_preset("Warm Bass"));
        app::set_enabled(true);
        super::equalizer::open(mtm, super::equalizer::Tab::Equalizer);
        let dir = dir.to_path_buf();
        let block = block2::RcBlock::new(move |_t: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            // The popover graph only ticks while shown; tick it once by hand.
            app::get(|a| super::graph::update_live(&a.engine.shared, a.sample_rate(), a.engine.is_running()));
            super::popover::tick(0);
            capture(mtm, &dir);
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(2.0, false, &block) };
        return;
    }
    capture(mtm, dir);
}

fn capture(mtm: MainThreadMarker, dir: &std::path::Path) {
    super::refresh();
    let save = |view: &NSView, name: &str| {
        let b = view.bounds();
        if let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(b) {
            view.cacheDisplayInRect_toBitmapImageRep(b, &rep);
            let props = objc2_foundation::NSDictionary::new();
            if let Some(data) = unsafe { rep.representationUsingType_properties(objc2_app_kit::NSBitmapImageFileType::PNG, &props) } {
                let _ = std::fs::write(dir.join(name), data.to_vec());
            }
        }
    };
    if let Some(root) = super::popover::root() {
        // Offscreen there is no popover material: put an opaque backdrop behind it.
        let f = root.frame();
        let holder = Flipped::new(mtm, f.size.width, f.size.height);
        let bg = objc2_app_kit::NSBox::new(mtm);
        bg.setBoxType(objc2_app_kit::NSBoxType::Custom);
        bg.setBorderWidth(0.0);
        bg.setFillColor(&NSColor::windowBackgroundColor());
        bg.setFrame(f);
        holder.addSubview(&bg);
        holder.addSubview(&root);
        save(&holder, "popover.png");
        for (i, n) in [(1, "popover-spatial.png"), (2, "popover-limiter.png"), (0, "")] {
            super::popover::set_tab(i);
            if !n.is_empty() {
                let f = root.frame();
                holder.setFrameSize(f.size);
                bg.setFrame(f);
                save(&holder, n);
            }
        }
    }
    super::equalizer::open(mtm, super::equalizer::Tab::Equalizer);
    for (i, n) in ["eq", "parametric", "effects", "settings"].iter().enumerate() {
        super::equalizer::show_tab(i as isize);
        if let Some(v) = super::equalizer::content_view() {
            save(&v, &format!("window-{n}.png"));
        }
    }
    app::shutdown();
    std::process::exit(0);
}
