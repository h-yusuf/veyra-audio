//! The menu bar popover: everything a listener changes often, in one panel.
//!
//!   header      name, settings, power
//!   dials       Volume, Bass, Width, Balance
//!   equalizer   switch, preset (− +), faders inside the live spectrum, preamp + Auto
//!   sections    Bass & tone, Stereo & space, Limiter (collapsible, own switches)
//!   footer      output device, status, advanced window, quit

use super::controls::{Dial, EqField};
use super::*;
use crate::app::{self, Status};
use crate::audio::devices;
use crate::dsp::equalizer::band_label;
use objc2_app_kit::{NSImageView, NSSwitch, NSView};
use std::cell::RefCell;

pub const W: f64 = 360.0;
const PAD: f64 = 14.0;
const HEADER_H: f64 = 34.0;
const ROW_H: f64 = 26.0;

struct Row {
    views: Vec<Retained<NSView>>,
    check: Option<(isize, Retained<NSButton>)>,
    tag: isize,
    slider: Retained<NSSlider>,
    value: Retained<NSTextField>,
}

struct Section {
    chevron: Retained<NSButton>,
    title: Retained<NSTextField>,
    summary: Retained<NSTextField>,
    switch: Option<(isize, Retained<NSSwitch>)>,
    rows: Vec<Row>,
}

struct Pop {
    root: Retained<Flipped>,
    power: Retained<NSSwitch>,
    dials: Vec<(isize, Retained<Dial>)>,
    eq_switch: Retained<NSSwitch>,
    preset: Retained<NSPopUpButton>,
    field: Retained<EqField>,
    band_values: Vec<Retained<NSTextField>>,
    preamp: (Retained<NSSlider>, Retained<NSTextField>),
    auto: Retained<NSButton>,
    sections_top: f64,
    sections: Vec<Section>,
    footer_line: Retained<objc2_app_kit::NSBox>,
    footer: Vec<(Retained<NSView>, NSRect)>,
    device: Retained<NSPopUpButton>,
    device_ids: Vec<u32>,
    status_dot: Retained<NSTextField>,
    status: Retained<NSTextField>,
    fix: Retained<NSButton>,
}

thread_local! {
    static POP: RefCell<Option<Pop>> = const { RefCell::new(None) };
}

fn view<T: objc2::Message>(v: &Retained<T>) -> Retained<NSView>
where
    T: AsRef<NSView>,
{
    let r: &NSView = (**v).as_ref();
    objc2::Message::retain(r)
}

fn switch(mtm: MainThreadMarker, parent: &NSView, frame: NSRect, tag: isize, tip: &str) -> Retained<NSSwitch> {
    let s = NSSwitch::new(mtm);
    s.setFrame(frame);
    s.setControlSize(NSControlSize::Small);
    unsafe {
        s.setTarget(Some(&handler(mtm)));
        s.setAction(Some(action()));
    }
    s.setTag(tag);
    s.setToolTip(Some(&NSString::from_str(tip)));
    parent.addSubview(&s);
    s
}

fn small_symbol(mtm: MainThreadMarker, parent: &NSView, symbol: &str, tip: &str, frame: NSRect, tag: isize) -> Retained<NSButton> {
    let b = symbol_button(mtm, parent, symbol, tip, frame, tag);
    b.setContentTintColor(Some(&NSColor::labelColor()));
    b
}

pub fn build(mtm: MainThreadMarker) -> Retained<Flipped> {
    let root = Flipped::new(mtm, W, 600.0);
    let v: &NSView = &root;
    let inner = W - 2.0 * PAD;

    // Header.
    let icon = symbol_button(mtm, v, "slider.vertical.3", "Veyra Audio", rect(PAD - 2.0, 12.0, 20.0, 20.0), 0);
    icon.setEnabled(false);
    let title = label(mtm, v, "Veyra Audio", rect(PAD + 22.0, 13.0, 150.0, 18.0), 13.0, false);
    title.setFont(Some(&font(13.0, true)));
    symbol_button(mtm, v, "gearshape", "Settings", rect(W - PAD - 74.0, 12.0, 22.0, 20.0), T_SETTINGS);
    let power = NSSwitch::new(mtm);
    power.setFrame(rect(W - PAD - 42.0, 10.0, 42.0, 24.0));
    unsafe {
        power.setTarget(Some(&handler(mtm)));
        power.setAction(Some(action()));
    }
    power.setTag(T_POWER);
    power.setToolTip(Some(&NSString::from_str("Process system audio")));
    v.addSubview(&power);
    divider(mtm, v, PAD, 44.0, inner);

    // Dials.
    let specs: [(isize, &str, f64, f64, f64, bool); 4] = [
        (T_VOLUME, "Volume", 0.0, 100.0, 50.0, false),
        (T_BASS, "Bass", -12.0, 12.0, 0.0, true),
        (T_WIDTH, "Width", 0.0, 200.0, 100.0, true),
        (T_BALANCE, "Balance", -100.0, 100.0, 0.0, true),
    ];
    let dw = inner / 4.0;
    let dials = specs
        .iter()
        .enumerate()
        .map(|(i, (tag, name, min, max, reset, bi))| {
            let d = Dial::new(mtm, rect(PAD + i as f64 * dw, 52.0, dw, 84.0), *tag, name, *min, *max, *reset, *bi);
            v.addSubview(&d);
            (*tag, d)
        })
        .collect();
    divider(mtm, v, PAD, 142.0, inner);

    // Equalizer.
    let eq_switch = switch(mtm, v, rect(PAD, 152.0, 40.0, 22.0), T_EQ_ON, "Graphic equalizer on/off");
    let t = label(mtm, v, "Equalizer", rect(PAD + 46.0, 154.0, 80.0, 18.0), 13.0, false);
    t.setFont(Some(&font(13.0, true)));
    let preset = popup(mtm, v, rect(PAD + 128.0, 151.0, inner - 128.0 - 52.0, 22.0), T_PRESET);
    small_symbol(mtm, v, "minus", "Delete this preset", rect(W - PAD - 48.0, 151.0, 22.0, 22.0), T_DELETE_PRESET);
    small_symbol(mtm, v, "plus", "Save as preset", rect(W - PAD - 22.0, 151.0, 22.0, 22.0), T_SAVE_PRESET);
    let field = EqField::new(mtm, rect(PAD, 182.0, inner, 128.0));
    v.addSubview(&field);
    let col = (inner - 20.0) / 10.0;
    let mut band_values = vec![];
    for i in 0..10 {
        let x = PAD + col * i as f64;
        let l = label(mtm, v, &band_label(i), rect(x - 4.0, 312.0, col + 8.0, 13.0), 10.0, true);
        l.setAlignment(NSTextAlignment::Center);
        let val = label(mtm, v, "", rect(x - 4.0, 325.0, col + 8.0, 13.0), 10.0, false);
        val.setFont(Some(&rounded(10.0, true)));
        val.setAlignment(NSTextAlignment::Center);
        band_values.push(val);
    }
    label(mtm, v, "Preamp", rect(PAD, 348.0, 60.0, 16.0), 12.0, false);
    let ps = slider(mtm, v, rect(PAD + 58.0, 346.0, inner - 58.0 - 116.0, 20.0), -18.0, 6.0, T_PREAMP);
    let pv = value_label(mtm, v, rect(W - PAD - 116.0, 349.0, 64.0, 15.0));
    pv.setFont(Some(&rounded(11.0, true)));
    let auto = checkbox(mtm, v, "Auto", rect(W - PAD - 48.0, 346.0, 52.0, 20.0), T_AUTO_HEADROOM);
    auto.setToolTip(Some(&NSString::from_str("Lower the preamp automatically so boosts can never clip")));
    divider(mtm, v, PAD, 376.0, inner);

    // Collapsible sections.
    let mk_section = |i: usize, name: &str, sw: Option<(isize, &str)>| -> Section {
        let chevron = symbol_button(mtm, v, "chevron.right", "Show or hide", rect(PAD - 4.0, 0.0, 20.0, 20.0), T_SECTION + i as isize);
        let title = label(mtm, v, name, rect(PAD + 18.0, 0.0, 130.0, 18.0), 13.0, false);
        let summary = label(mtm, v, "", rect(PAD + 140.0, 0.0, inner - 140.0 - 48.0, 16.0), 11.0, true);
        summary.setAlignment(NSTextAlignment::Right);
        summary.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        let switch = sw.map(|(tag, tip)| (tag, switch(mtm, v, rect(W - PAD - 40.0, 0.0, 40.0, 22.0), tag, tip)));
        Section { chevron, title, summary, switch, rows: vec![] }
    };
    let slider_row = |name: &str, tag: isize, min: f64, max: f64, check: Option<isize>| -> Row {
        let x = if check.is_some() { PAD + 40.0 } else { PAD + 18.0 };
        let check = check.map(|t| (t, checkbox(mtm, v, "", rect(PAD + 16.0, 0.0, 22.0, 18.0), t)));
        let l = label(mtm, v, name, rect(x, 0.0, 100.0, 16.0), 12.0, true);
        let s = slider(mtm, v, rect(PAD + 112.0, 0.0, inner - 112.0 - 64.0, 20.0), min, max, tag);
        let val = value_label(mtm, v, rect(W - PAD - 62.0, 0.0, 62.0, 15.0));
        val.setFont(Some(&rounded(11.0, true)));
        let mut views = vec![view(&l), view(&s), view(&val)];
        if let Some((_, c)) = &check {
            views.push(view(c));
        }
        Row { views, check, tag, slider: s, value: val }
    };
    let mut bass = mk_section(0, "Bass & tone", Some((T_BASS_ON, "Bass & tone on/off")));
    bass.rows = vec![
        slider_row("Sub-bass", T_SUB, -12.0, 12.0, None),
        slider_row("Punch", T_PUNCH, -12.0, 12.0, None),
        slider_row("Warmth", T_WARMTH, -12.0, 12.0, None),
        slider_row("Midrange", T_MID, -12.0, 12.0, None),
        slider_row("Treble", T_TREBLE, -12.0, 12.0, None),
    ];
    let mut stereo = mk_section(1, "Stereo & space", None);
    stereo.rows = vec![
        slider_row("Width", T_WIDTH, 0.0, 200.0, Some(T_WIDTH_ON)),
        slider_row("Crossfeed", T_XFEED, 0.0, 100.0, Some(T_XFEED_ON)),
        slider_row("Room", T_ROOM, 0.0, 100.0, Some(T_ROOM_ON)),
    ];
    let mut limiter = mk_section(2, "Limiter", Some((T_LIMIT_ON, "Output limiter on/off")));
    limiter.rows = vec![slider_row("Ceiling", T_CEILING, -6.0, 0.0, None)];

    // Footer (rects are relative to the footer top; layout() places them).
    let footer_line = objc2_app_kit::NSBox::new(mtm);
    footer_line.setBoxType(objc2_app_kit::NSBoxType::Separator);
    v.addSubview(&footer_line);
    let mut footer: Vec<(Retained<NSView>, NSRect)> = vec![];
    let dev_icon = NSImageView::new(mtm);
    if let Some(img) = objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str("headphones"), Some(&NSString::from_str("Output"))) {
        dev_icon.setImage(Some(&img));
    }
    dev_icon.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    v.addSubview(&dev_icon);
    footer.push((view(&dev_icon), rect(PAD, 4.0, 20.0, 18.0)));
    let device = popup(mtm, v, rect(0.0, 0.0, 10.0, 10.0), T_DEVICE);
    device.setToolTip(Some(&NSString::from_str("Output device")));
    footer.push((view(&device), rect(PAD + 24.0, 2.0, inner - 24.0 - 56.0, 22.0)));
    let adv = small_symbol(mtm, v, "slider.horizontal.3", "Parametric EQ, effects and settings", rect(0.0, 0.0, 10.0, 10.0), T_ADVANCED);
    footer.push((view(&adv), rect(W - PAD - 50.0, 3.0, 22.0, 20.0)));
    let quit = small_symbol(mtm, v, "power", "Quit Veyra Audio", rect(0.0, 0.0, 10.0, 10.0), T_QUIT);
    footer.push((view(&quit), rect(W - PAD - 22.0, 3.0, 22.0, 20.0)));
    let status_dot = label(mtm, v, "●", rect(0.0, 0.0, 10.0, 10.0), 9.0, false);
    footer.push((view(&status_dot), rect(PAD + 4.0, 32.0, 12.0, 14.0)));
    let status = label(mtm, v, "", rect(0.0, 0.0, 10.0, 10.0), 11.0, true);
    status.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
    footer.push((view(&status), rect(PAD + 18.0, 31.0, inner - 18.0 - 64.0, 15.0)));
    let fix = button(mtm, v, "Fix…", rect(0.0, 0.0, 10.0, 10.0), T_FIX);
    fix.setControlSize(NSControlSize::Small);
    fix.setFont(Some(&font(11.0, false)));
    footer.push((view(&fix), rect(W - PAD - 60.0, 29.0, 60.0, 20.0)));

    POP.with(|p| {
        *p.borrow_mut() = Some(Pop {
            root: root.clone(),
            power,
            dials,
            eq_switch,
            preset,
            field,
            band_values,
            preamp: (ps, pv),
            auto,
            sections_top: 384.0,
            sections: vec![bass, stereo, limiter],
            footer_line,
            footer,
            device,
            device_ids: vec![],
            status_dot,
            status,
            fix,
        })
    });
    layout();
    root
}

/// Place sections and footer for the open/closed state; size the popover.
fn layout() {
    let open = app::get(|a| a.cfg.sections_open);
    let h = POP.with(|p| {
        let p = p.borrow();
        let Some(p) = p.as_ref() else { return 0.0 };
        let mut y = p.sections_top;
        for (i, s) in p.sections.iter().enumerate() {
            let is_open = open.get(i).copied().unwrap_or(false);
            let sym = if is_open { "chevron.down" } else { "chevron.right" };
            if let Some(img) = objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(sym), Some(&NSString::from_str("Show or hide"))) {
                s.chevron.setImage(Some(&img));
            }
            s.chevron.setFrameOrigin(NSPoint::new(PAD - 4.0, y + 7.0));
            s.title.setFrameOrigin(NSPoint::new(PAD + 18.0, y + 8.0));
            s.summary.setFrameOrigin(NSPoint::new(PAD + 140.0, y + 10.0));
            if let Some((_, sw)) = &s.switch {
                sw.setFrameOrigin(NSPoint::new(W - PAD - 40.0, y + 6.0));
            }
            y += HEADER_H;
            for r in &s.rows {
                for v in &r.views {
                    v.setHidden(!is_open);
                    let f = v.frame();
                    // Centre each control type on the row.
                    let dy = if f.size.height >= 20.0 { 0.0 } else if f.size.height >= 18.0 { 1.0 } else { 3.0 };
                    v.setFrameOrigin(NSPoint::new(f.origin.x, y + dy));
                }
                if is_open {
                    y += ROW_H;
                }
            }
            if is_open {
                y += 4.0;
            }
        }
        y += 4.0;
        p.footer_line.setFrame(rect(PAD, y, W - 2.0 * PAD, 1.0));
        y += 8.0;
        for (v, r) in &p.footer {
            v.setFrame(rect(r.origin.x, y + r.origin.y, r.size.width, r.size.height));
        }
        y + 56.0
    });
    if h > 0.0 {
        if let Some(root) = root() {
            root.setFrameSize(NSSize::new(W, h));
        }
        menubar::resize_popover(NSSize::new(W, h));
    }
}

pub fn toggle_section(i: usize) {
    app::with(|a| {
        if let Some(o) = a.cfg.sections_open.get_mut(i) {
            *o = !*o;
        }
        a.schedule_save();
    });
    layout();
}

pub fn choose_device(index: isize) {
    let id = POP.with(|p| p.borrow().as_ref().and_then(|p| p.device_ids.get(index.max(0) as usize).copied()));
    if let Some(id) = id {
        if let Err(e) = devices::set_default_output(id) {
            eprintln!("veyra-audio: could not switch output: {e}");
        }
        // The HAL listener restarts the engine on the new device.
    }
}

pub fn set_volume(pct: f64) {
    if let Some(d) = app::get(|a| a.device.clone()) {
        devices::set_volume(d.id, (pct / 100.0) as f32);
    }
}

fn status_text(st: &Status, a: &app::App) -> (String, Retained<NSColor>, bool) {
    let dev = a.engine.running.as_ref().map(|r| &r.device).or(a.device.as_ref());
    let fmt = dev.map(|d| {
        let rate = a.engine.running.as_ref().map(|r| r.rate).unwrap_or(d.rate);
        let khz = format!("{:.1}", rate / 1000.0).trim_end_matches(".0").to_string();
        format!("{khz} kHz, {}, {}", d.channel_label().to_lowercase(), d.transport_label())
    });
    match st {
        Status::Running => (format!("Processing at {}", fmt.unwrap_or_default()), super::controls::boost_color(), false),
        Status::Off => ("Off. Sound plays unprocessed.".into(), NSColor::tertiaryLabelColor(), false),
        Status::Paused => ("Paused while the Mac sleeps".into(), NSColor::systemYellowColor(), false),
        Status::Problem(p) => (p.clone(), NSColor::systemOrangeColor(), a.permission_problem),
    }
}

fn summary(i: usize, s: &crate::dsp::Sound) -> String {
    match i {
        0 if !s.bass_on => "Off".into(),
        0 => {
            let parts: Vec<String> = [("Bass", s.sub_db), ("Mid", s.mid_db), ("Treble", s.treble_db)]
                .iter()
                .filter(|(_, v)| v.abs() >= 0.05)
                .map(|(n, v)| format!("{n} {v:+.1}"))
                .collect();
            if parts.is_empty() { "Flat".into() } else { parts.join(", ") }
        }
        1 => {
            let mut parts = vec![];
            if s.width_on && (s.width - 1.0).abs() > 0.005 {
                parts.push(format!("Width {:.0}%", s.width * 100.0));
            }
            if s.crossfeed_on {
                parts.push("Crossfeed".into());
            }
            if s.room_on {
                parts.push("Room".into());
            }
            if parts.is_empty() { "Off".into() } else { parts.join(", ") }
        }
        _ if !s.limiter_on => "Off, peaks pass through".into(),
        _ => format!("Bass first, {:.1} dB", s.ceiling_db),
    }
}

/// `full`: also re-read the device list and status (popover opening, device
/// changes). Value drags skip that so they stay cheap.
pub fn refresh(_mtm: MainThreadMarker, full: bool) {
    POP.with(|p| {
        let mut p = p.borrow_mut();
        let Some(p) = p.as_mut() else { return };
        app::get(|a| {
            let s = &a.cfg.sound;
            p.power.setState(on(a.cfg.enabled));

            if full {
                let outs = devices::outputs();
                p.device_ids = outs.iter().map(|d| d.id).collect();
                let names: Vec<String> = outs.iter().map(|d| d.name.clone()).collect();
                let current = a.device.as_ref().map(|d| d.name.clone());
                set_items(&p.device, &names, current.as_deref());
                let (txt, color, fix) = status_text(&a.status(), a);
                set_text(&p.status, &txt);
                p.status.setToolTip(Some(&NSString::from_str(&txt)));
                p.status_dot.setTextColor(Some(&color));
                p.fix.setHidden(!fix);
            }

            let vol = a.device.as_ref().and_then(|d| devices::volume(d.id));
            for (tag, d) in &p.dials {
                match *tag {
                    T_VOLUME => match vol {
                        Some(v) => d.set(v as f64 * 100.0, &format!("{:.0}%", v * 100.0), true),
                        None => d.set(100.0, "Fixed", false),
                    },
                    T_BASS => d.set(s.sub_db, &if s.bass_on { format!("{:+.1} dB", s.sub_db) } else { "Off".into() }, s.bass_on),
                    t => {
                        if let Some((v, txt)) = value_for(t, a) {
                            d.set(v, &txt, true);
                        }
                    }
                }
            }

            p.eq_switch.setState(on(s.eq_on));
            let mut names: Vec<String> = a.presets().into_iter().map(|p| p.name).collect();
            let cur = a.current_preset().unwrap_or_else(|| {
                names.push("Edited".into());
                "Edited".into()
            });
            set_items(&p.preset, &names, Some(&cur));
            p.field.set(s.bands, s.eq_on, s, a.sample_rate());
            for (l, g) in p.band_values.iter().zip(s.bands) {
                set_text(l, &if g.abs() < 0.05 { "0".to_string() } else { format!("{g:+.1}") });
                let c = if g.abs() < 0.05 { NSColor::tertiaryLabelColor() } else { NSColor::labelColor() };
                l.setTextColor(Some(&c));
            }
            if let Some((v, t)) = value_for(T_PREAMP, a) {
                p.preamp.0.setDoubleValue(v);
                set_text(&p.preamp.1, &t);
            }
            p.auto.setState(on(a.cfg.headroom != crate::dsp::Headroom::Off));

            for (i, sec) in p.sections.iter().enumerate() {
                set_text(&sec.summary, &summary(i, s));
                if let Some((tag, sw)) = &sec.switch {
                    sw.setState(on(check_for(*tag, a).unwrap_or(false)));
                }
                for r in &sec.rows {
                    if let Some((v, t)) = value_for(r.tag, a) {
                        r.slider.setDoubleValue(v);
                        set_text(&r.value, &t);
                    }
                    if let Some((ct, c)) = &r.check {
                        c.setState(on(check_for(*ct, a).unwrap_or(false)));
                    }
                }
            }
        });
    });
}

/// Display tick while the popover is open.
pub fn tick(frame: u64) {
    let field = POP.with(|p| p.borrow().as_ref().map(|p| p.field.clone()));
    if let Some(f) = field {
        f.tick();
    }
    // Follow the volume keys twice a second.
    if frame % 15 == 0 {
        let dial = POP.with(|p| p.borrow().as_ref().and_then(|p| p.dials.iter().find(|(t, _)| *t == T_VOLUME).map(|(_, d)| d.clone())));
        if let (Some(d), Some(v)) = (dial, app::get(|a| a.device.as_ref().and_then(|d| devices::volume(d.id)))) {
            d.set(v as f64 * 100.0, &format!("{:.0}%", v * 100.0), true);
        }
    }
}

pub fn root() -> Option<Retained<Flipped>> {
    POP.with(|p| p.borrow().as_ref().map(|p| p.root.clone()))
}
