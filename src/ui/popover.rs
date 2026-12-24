//! The menu bar popover (graphite theme, 410 pt):
//!
//!   header      icon, name, settings, power
//!   output      mute, volume %, volume slider; Bass / Width / Balance values
//!   equalizer   switch, preset, reset; interactive curve; preamp + Auto
//!   tabs        Tone, Spatial, Limiter
//!   footer      output device, sample rate and channels

use super::controls::EqField;
use super::theme::{self, Dropdown, Panel, Segments, Stat, Toggle, accent, rect};
use super::*;
use crate::app::{self, Status};
use crate::audio::devices;
use objc2_app_kit::{NSAnimationContext, NSAnimatablePropertyContainer, NSImageView, NSView};
use std::cell::{Cell, RefCell};

pub const W: f64 = 410.0;
const PAD: f64 = 16.0;
const CW: f64 = W - 2.0 * PAD; // card width
const ROW_H: f64 = 32.0;

struct Row {
    views: Vec<Retained<NSView>>,
    tag: isize,
    slider: Retained<NSSlider>,
    value: Retained<NSTextField>,
    toggle: Option<(isize, Retained<Toggle>)>,
}

struct Pop {
    root: Retained<Flipped>,
    power: Retained<Toggle>,
    mute: Retained<NSButton>,
    volume_text: Retained<NSTextField>,
    volume: Retained<NSSlider>,
    stats: Vec<(isize, Retained<Stat>)>,
    eq_on: Retained<Toggle>,
    preset: Retained<Dropdown>,
    field: Retained<EqField>,
    preamp: (Retained<NSSlider>, Retained<NSTextField>),
    auto: Retained<Toggle>,
    tabs_card: Retained<Panel>,
    tabs: Retained<Segments>,
    pages: Vec<Vec<Row>>,
    footer: Retained<Panel>,
    device: Retained<Dropdown>,
    device_ids: Vec<u32>,
    dot: Retained<Panel>,
    status: Retained<NSTextField>,
}

thread_local! {
    static POP: RefCell<Option<Pop>> = const { RefCell::new(None) };
    static TAB: Cell<usize> = const { Cell::new(0) };
}

fn view<T: AsRef<NSView>>(v: &Retained<T>) -> Retained<NSView> {
    objc2::Message::retain((**v).as_ref())
}

fn tlabel(mtm: MainThreadMarker, parent: &NSView, s: &str, frame: NSRect, size: f64, bold: bool, secondary: bool) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(s), mtm);
    l.setFont(Some(&theme::font(size, bold)));
    let c = if secondary { theme::secondary() } else { theme::text() };
    l.setTextColor(Some(&c));
    l.setFrame(frame);
    parent.addSubview(&l);
    l
}

fn mint_slider(mtm: MainThreadMarker, parent: &NSView, frame: NSRect, min: f64, max: f64, tag: isize) -> Retained<NSSlider> {
    let s = slider(mtm, parent, frame, min, max, tag);
    s.setControlSize(NSControlSize::Regular);
    s.setTrackFillColor(Some(&accent()));
    s
}

fn icon_button(mtm: MainThreadMarker, parent: &NSView, symbol: &str, tip: &str, frame: NSRect, tag: isize) -> Retained<NSButton> {
    let b = symbol_button(mtm, parent, symbol, tip, frame, tag);
    b.setContentTintColor(Some(&theme::text()));
    b
}

fn vline(mtm: MainThreadMarker, parent: &NSView, x: f64, y: f64, h: f64) {
    parent.addSubview(&Panel::new(mtm, rect(x, y, 1.0, h), theme::hairline, 0.0, false));
}

fn hline(mtm: MainThreadMarker, parent: &NSView, x: f64, y: f64, w: f64) {
    parent.addSubview(&Panel::new(mtm, rect(x, y, w, 1.0), theme::hairline, 0.0, false));
}

pub fn build(mtm: MainThreadMarker) -> Retained<Flipped> {
    let root = Flipped::new(mtm, W, 800.0);
    let v: &NSView = &root;
    // Translucent graphite over the popover material.
    let backdrop = Panel::new(mtm, rect(0.0, 0.0, W, 2000.0), theme::background, 0.0, false);
    v.addSubview(&backdrop);

    // Header.
    let icon = NSImageView::new(mtm);
    if let Some(img) = objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str("waveform"), Some(&NSString::from_str("Veyra Audio"))) {
        icon.setImage(Some(&img));
    }
    icon.setContentTintColor(Some(&accent()));
    icon.setSymbolConfiguration(Some(&objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(20.0, unsafe { objc2_app_kit::NSFontWeightMedium })));
    icon.setFrame(rect(PAD, 14.0, 28.0, 28.0));
    v.addSubview(&icon);
    tlabel(mtm, v, "Veyra Audio", rect(PAD + 36.0, 16.0, 200.0, 24.0), 18.0, true, false);
    icon_button(mtm, v, "gearshape", "Equalizer, effects and settings", rect(W - PAD - 52.0 - 40.0, 14.0, 28.0, 28.0), T_SETTINGS);
    let power = Toggle::new(mtm, rect(W - PAD - 52.0, 13.0, 52.0, 30.0), T_POWER, "Process system audio");
    v.addSubview(&power);
    hline(mtm, v, PAD, 56.0, CW);

    // Output card.
    let y = 68.0;
    let card = Panel::new(mtm, rect(PAD, y, CW, 100.0), theme::surface, 16.0, true);
    v.addSubview(&card);
    let c: &NSView = &card;
    c.addSubview(&Panel::new(mtm, rect(16.0, 14.0, 42.0, 36.0), theme::raised, 10.0, false));
    let mute = icon_button(mtm, c, "speaker.wave.2", "Mute output", rect(16.0, 14.0, 42.0, 36.0), T_MUTE);
    let volume_text = tlabel(mtm, c, "", rect(70.0, 19.0, 64.0, 26.0), 20.0, true, false);
    let volume = mint_slider(mtm, c, rect(140.0, 22.0, CW - 140.0 - 16.0, 20.0), 0.0, 100.0, T_VOLUME);
    hline(mtm, c, 16.0, 62.0, CW - 32.0);
    let sw = (CW - 16.0) / 3.0;
    let mut stats = vec![];
    for (i, (tag, name, min, max, reset)) in [(T_BASS, "Bass", -12.0, 12.0, 0.0), (T_WIDTH, "Width", 0.0, 200.0, 100.0), (T_BALANCE, "Balance", -100.0, 100.0, 0.0)].into_iter().enumerate() {
        let s = Stat::new(mtm, rect(8.0 + i as f64 * sw, 66.0, sw, 30.0), tag, name, min, max, reset);
        c.addSubview(&s);
        if i > 0 {
            vline(mtm, c, 8.0 + i as f64 * sw, 72.0, 18.0);
        }
        stats.push((tag, s));
    }

    // Equalizer card.
    let y = 180.0;
    let card = Panel::new(mtm, rect(PAD, y, CW, 270.0), theme::surface, 16.0, true);
    v.addSubview(&card);
    let c: &NSView = &card;
    let eq_on = Toggle::new(mtm, rect(16.0, 16.0, 48.0, 28.0), T_EQ_ON, "Equalizer on/off");
    c.addSubview(&eq_on);
    tlabel(mtm, c, "Equalizer", rect(74.0, 18.0, 120.0, 24.0), 18.0, true, false);
    let preset = Dropdown::new(mtm, rect(176.0, 13.0, CW - 176.0 - 16.0 - 40.0, 34.0), T_PRESET, None, "Preset");
    c.addSubview(&preset);
    icon_button(mtm, c, "arrow.counterclockwise", "Reset equalizer to flat", rect(CW - 16.0 - 32.0, 15.0, 32.0, 30.0), T_EQ_RESET);
    let field = EqField::new(mtm, rect(4.0, 58.0, CW - 12.0, 160.0));
    c.addSubview(&field);
    tlabel(mtm, c, "Preamp", rect(16.0, 230.0, 64.0, 20.0), 15.0, false, false);
    let ps = mint_slider(mtm, c, rect(84.0, 229.0, CW - 84.0 - 194.0, 20.0), -18.0, 6.0, T_PREAMP);
    let pv = tlabel(mtm, c, "", rect(CW - 188.0, 230.0, 74.0, 20.0), 15.0, false, false);
    pv.setAlignment(NSTextAlignment::Right);
    pv.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(15.0, unsafe { objc2_app_kit::NSFontWeightRegular })));
    vline(mtm, c, CW - 106.0, 228.0, 22.0);
    tlabel(mtm, c, "Auto", rect(CW - 96.0, 230.0, 38.0, 20.0), 15.0, false, false);
    let auto = Toggle::new(mtm, rect(CW - 16.0 - 40.0, 227.0, 40.0, 24.0), T_AUTO_HEADROOM, "Automatic headroom");
    c.addSubview(&auto);

    // Tabs card (height follows the selected page).
    let tabs_card = Panel::new(mtm, rect(PAD, 462.0, CW, 200.0), theme::surface, 16.0, true);
    v.addSubview(&tabs_card);
    let c: &NSView = &tabs_card;
    let tabs = Segments::new(mtm, rect(8.0, 8.0, CW - 16.0, 40.0), T_TAB, vec!["Tone", "Spatial", "Limiter"]);
    c.addSubview(&tabs);
    hline(mtm, c, 16.0, 56.0, CW - 32.0);
    let row = |i: usize, name: &str, tag: isize, min: f64, max: f64, toggle: Option<isize>| -> Row {
        let y = 66.0 + i as f64 * ROW_H;
        let tw = if toggle.is_some() { 50.0 } else { 0.0 };
        let l = tlabel(mtm, c, name, rect(16.0, y + 6.0, 110.0, 20.0), 15.0, false, false);
        let s = mint_slider(mtm, c, rect(122.0, y + 6.0, CW - 122.0 - 92.0 - tw, 20.0), min, max, tag);
        let val = tlabel(mtm, c, "", rect(CW - 16.0 - tw - 76.0, y + 6.0, 76.0, 20.0), 15.0, false, false);
        val.setAlignment(NSTextAlignment::Right);
        val.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(15.0, unsafe { objc2_app_kit::NSFontWeightRegular })));
        let mut views = vec![view(&l), view(&s), view(&val)];
        let toggle = toggle.map(|t| {
            let tg = Toggle::new(mtm, rect(CW - 16.0 - 38.0, y + 5.0, 38.0, 22.0), t, name);
            c.addSubview(&tg);
            views.push(view(&tg));
            (t, tg)
        });
        Row { views, tag, slider: s, value: val, toggle }
    };
    let pages = vec![
        vec![
            row(0, "Sub-bass", T_SUB, -12.0, 12.0, None),
            row(1, "Punch", T_PUNCH, -12.0, 12.0, None),
            row(2, "Warmth", T_WARMTH, -12.0, 12.0, None),
            row(3, "Midrange", T_MID, -12.0, 12.0, None),
            row(4, "Treble", T_TREBLE, -12.0, 12.0, None),
        ],
        vec![
            row(0, "Width", T_WIDTH, 0.0, 200.0, Some(T_WIDTH_ON)),
            row(1, "Crossfeed", T_XFEED, 0.0, 100.0, Some(T_XFEED_ON)),
            row(2, "Room", T_ROOM, 0.0, 100.0, Some(T_ROOM_ON)),
        ],
        vec![row(0, "Ceiling", T_CEILING, -6.0, 0.0, Some(T_LIMIT_ON))],
    ];

    // Footer card.
    let footer = Panel::new(mtm, rect(PAD, 0.0, CW, 64.0), theme::surface, 16.0, true);
    v.addSubview(&footer);
    let c: &NSView = &footer;
    let device = Dropdown::new(mtm, rect(12.0, 12.0, 224.0, 40.0), T_DEVICE, Some("headphones"), "Output device");
    c.addSubview(&device);
    vline(mtm, c, 246.0, 20.0, 24.0);
    let dot = Panel::new(mtm, rect(257.0, 28.0, 8.0, 8.0), accent, 4.0, false);
    c.addSubview(&dot);
    let status = tlabel(mtm, c, "", rect(270.0, 23.0, CW - 270.0 - 6.0, 18.0), 13.0, false, true);
    status.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);

    POP.with(|p| {
        *p.borrow_mut() = Some(Pop {
            root: root.clone(),
            power,
            mute,
            volume_text,
            volume,
            stats,
            eq_on,
            preset,
            field,
            preamp: (ps, pv),
            auto,
            tabs_card,
            tabs,
            pages,
            footer,
            device,
            device_ids: vec![],
            dot,
            status,
        })
    });
    layout(false);
    root
}

/// Show the selected tab's rows and size the tabs card, footer and popover.
fn layout(animate: bool) {
    let tab = TAB.with(|t| t.get());
    let h = POP.with(|p| {
        let p = p.borrow();
        let Some(p) = p.as_ref() else { return 0.0 };
        p.tabs.set(tab);
        if animate {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.18);
        }
        for (i, page) in p.pages.iter().enumerate() {
            for r in page {
                for v in &r.views {
                    if i == tab {
                        v.setHidden(false);
                        if animate {
                            v.setAlphaValue(0.0);
                            v.animator().setAlphaValue(1.0);
                        } else {
                            v.setAlphaValue(1.0);
                        }
                    } else {
                        v.setHidden(true);
                    }
                }
            }
        }
        if animate {
            NSAnimationContext::endGrouping();
        }
        let rows = p.pages[tab].len() as f64;
        let card_h = 66.0 + rows * ROW_H + 12.0;
        let f = p.tabs_card.frame();
        p.tabs_card.setFrame(rect(f.origin.x, f.origin.y, CW, card_h));
        let fy = f.origin.y + card_h + 12.0;
        p.footer.setFrame(rect(PAD, fy, CW, 64.0));
        fy + 64.0 + PAD
    });
    if h > 0.0 {
        if let Some(root) = root() {
            root.setFrameSize(NSSize::new(W, h));
        }
        menubar::resize_popover(NSSize::new(W, h));
    }
}

pub fn set_tab(i: usize) {
    TAB.with(|t| t.set(i));
    layout(true);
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

fn status_text(st: &Status, a: &app::App) -> (String, Retained<NSColor>) {
    let dev = a.engine.running.as_ref().map(|r| &r.device).or(a.device.as_ref());
    let fmt = dev.map(|d| {
        let rate = a.engine.running.as_ref().map(|r| r.rate).unwrap_or(d.rate);
        let khz = format!("{:.1}", rate / 1000.0).trim_end_matches(".0").to_string();
        format!("{khz} kHz · {}", d.channel_label())
    });
    match st {
        Status::Running => (fmt.unwrap_or_default(), accent()),
        Status::Off => ("Off".into(), theme::secondary()),
        Status::Paused => ("Paused (sleep)".into(), NSColor::systemYellowColor()),
        Status::Problem(p) => (p.clone(), NSColor::systemOrangeColor()),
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
            p.power.set_on(a.cfg.enabled);

            if full {
                let outs = devices::outputs();
                p.device_ids = outs.iter().map(|d| d.id).collect();
                let names: Vec<String> = outs.iter().map(|d| d.name.clone()).collect();
                let cur = a.device.as_ref().map(|d| d.name.clone()).unwrap_or_else(|| "No output".into());
                let sel = names.iter().position(|n| *n == cur);
                p.device.set(names, sel, &cur);
                let (txt, color) = status_text(&a.status(), a);
                set_text(&p.status, &txt);
                p.status.setToolTip(Some(&NSString::from_str(&txt)));
                p.dot.setHidden(matches!(a.status(), Status::Off));
                let _ = color;
            }

            let dev = a.device.as_ref();
            let vol = dev.and_then(|d| devices::volume(d.id));
            let muted = dev.and_then(|d| devices::muted(d.id)).unwrap_or(false);
            match vol {
                Some(v) => {
                    p.volume.setEnabled(true);
                    p.volume.setDoubleValue(v as f64 * 100.0);
                    set_text(&p.volume_text, &format!("{:.0}%", v * 100.0));
                }
                None => {
                    p.volume.setEnabled(false);
                    set_text(&p.volume_text, "Fixed");
                }
            }
            let sym = if muted { "speaker.slash" } else { "speaker.wave.2" };
            if let Some(img) = objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(sym), Some(&NSString::from_str("Mute"))) {
                p.mute.setImage(Some(&img));
            }

            for (tag, st) in &p.stats {
                match *tag {
                    T_BASS => st.set(s.sub_db, &if s.bass_on { format!("{:+.1} dB", s.sub_db) } else { "Off".into() }),
                    t => {
                        if let Some((v, txt)) = value_for(t, a) {
                            st.set(v, &txt);
                        }
                    }
                }
            }

            p.eq_on.set_on(s.eq_on);
            let names: Vec<String> = a.presets().into_iter().map(|p| p.name).collect();
            let cur = a.current_preset();
            let sel = cur.as_ref().and_then(|c| names.iter().position(|n| n == c));
            p.preset.set(names, sel, cur.as_deref().unwrap_or("Custom"));
            p.field.set(s.bands, s.eq_on, s, a.sample_rate());
            if let Some((v, _)) = value_for(T_PREAMP, a) {
                p.preamp.0.setDoubleValue(v);
                set_text(&p.preamp.1, &db(a.effective_preamp()));
                p.preamp.1.setToolTip(Some(&NSString::from_str(&format!("Preamp set to {}, applied {}", db(s.preamp_db), db(a.effective_preamp())))));
            }
            p.auto.set_on(a.cfg.headroom != crate::dsp::Headroom::Off);

            for page in &p.pages {
                for r in page {
                    if let Some((v, t)) = value_for(r.tag, a) {
                        r.slider.setDoubleValue(v);
                        set_text(&r.value, &t);
                    }
                    if let Some((t, tg)) = &r.toggle {
                        tg.set_on(check_for(*t, a).unwrap_or(false));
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
        let parts = POP.with(|p| p.borrow().as_ref().map(|p| (p.volume.clone(), p.volume_text.clone())));
        if let (Some((s, t)), Some(v)) = (parts, app::get(|a| a.device.as_ref().and_then(|d| devices::volume(d.id)))) {
            s.setDoubleValue(v as f64 * 100.0);
            set_text(&t, &format!("{:.0}%", v * 100.0));
        }
    }
}

pub fn root() -> Option<Retained<Flipped>> {
    POP.with(|p| p.borrow().as_ref().map(|p| p.root.clone()))
}
