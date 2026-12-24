//! Native AppKit UI: menu bar item + popover, and one optional window for
//! advanced controls and settings. Every control routes through `handle`,
//! which changes `app` state; `refresh` then mirrors state back into controls.

pub mod controls;
pub mod equalizer;
pub mod graph;
pub mod icon;
pub mod menubar;
pub mod popover;
pub mod settings;
pub mod theme;

use crate::app;
use crate::dsp::{bass, biquad::Kind, equalizer::MAX_FILTERS};
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSButton, NSColor, NSControl, NSControlSize, NSFont, NSFontWeightRegular, NSFontWeightSemibold, NSPopUpButton, NSSlider, NSTextAlignment,
    NSTextField, NSView,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

// Control tags.
pub const T_POWER: isize = 1;
pub const T_SETTINGS: isize = 2;
pub const T_QUIT: isize = 3;
pub const T_DEVICE: isize = 4;
pub const T_FIX: isize = 5;
pub const T_BASS: isize = 10;
pub const T_MID: isize = 11;
pub const T_TREBLE: isize = 12;
pub const T_WIDTH: isize = 13;
pub const T_VOLUME: isize = 14;
pub const T_PREAMP: isize = 15;
pub const T_BALANCE: isize = 16;
pub const T_MUTE: isize = 17;
pub const T_TAB: isize = 30;
pub const T_PRESET: isize = 20;
pub const T_SAVE_PRESET: isize = 21;
pub const T_DELETE_PRESET: isize = 22;
pub const T_ADVANCED: isize = 23;
pub const T_BAND0: isize = 100;
pub const T_SUB: isize = 110;
pub const T_PUNCH: isize = 111;
pub const T_WARMTH: isize = 112;
pub const T_EQ_ON: isize = 120;
pub const T_BASS_ON: isize = 121;
pub const T_PEQ_ON: isize = 122;
pub const T_WIDTH_ON: isize = 123;
pub const T_XFEED_ON: isize = 124;
pub const T_XFEED: isize = 125;
pub const T_ROOM_ON: isize = 126;
pub const T_ROOM: isize = 127;
pub const T_LIMIT_ON: isize = 128;
pub const T_CEILING: isize = 129;
pub const T_EQ_RESET: isize = 130;
pub const T_PEQ_ADD: isize = 140;
pub const T_IMPORT: isize = 141;
pub const T_EXPORT: isize = 142;
pub const T_AUTO_HEADROOM: isize = 200;
pub const T_PER_DEVICE: isize = 201;
pub const T_HEADROOM: isize = 204;
pub const T_LOGIN: isize = 202;
pub const T_PRIVACY: isize = 203;
/// Parametric rows: T_ROW + row * 10 + field (0 on, 1 type, 2 freq, 3 gain, 4 q, 5 delete).
pub const T_ROW: isize = 1000;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VAHandler"]
    pub struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    impl Handler {
        #[unsafe(method(act:))]
        fn act(&self, sender: &NSControl) {
            handle(self.mtm(), sender);
        }

        /// A dropdown's menu item: remember the choice for the dropdown.
        #[unsafe(method(pick:))]
        fn pick(&self, sender: &objc2_app_kit::NSMenuItem) {
            theme::picked(sender.tag());
        }

        /// Status item context menu.
        #[unsafe(method(menu:))]
        fn menu(&self, sender: &objc2_app_kit::NSMenuItem) {
            command(self.mtm(), sender.tag());
        }
    }
);

thread_local! {
    static HANDLER: std::cell::OnceCell<Retained<Handler>> = const { std::cell::OnceCell::new() };
}

pub fn handler(mtm: MainThreadMarker) -> Retained<Handler> {
    HANDLER.with(|h| h.get_or_init(|| unsafe { msg_send![Handler::alloc(mtm), init] }).clone())
}

pub fn action() -> Sel {
    sel!(act:)
}

// ---------- small view helpers ----------

define_class!(
    /// Top-left origin container.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VAFlippedView"]
    pub struct Flipped;

    impl Flipped {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl Flipped {
    pub fn new(mtm: MainThreadMarker, w: f64, h: f64) -> Retained<Flipped> {
        unsafe { msg_send![Flipped::alloc(mtm), initWithFrame: rect(0.0, 0.0, w, h)] }
    }
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn font(size: f64, semibold: bool) -> Retained<NSFont> {
    NSFont::systemFontOfSize_weight(size, unsafe { if semibold { NSFontWeightSemibold } else { NSFontWeightRegular } })
}

pub fn label(mtm: MainThreadMarker, parent: &NSView, text: &str, frame: NSRect, size: f64, secondary: bool) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&font(size, false)));
    if secondary {
        l.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    l.setFrame(frame);
    parent.addSubview(&l);
    l
}

pub fn value_label(mtm: MainThreadMarker, parent: &NSView, frame: NSRect) -> Retained<NSTextField> {
    let l = label(mtm, parent, "", frame, 11.0, true);
    l.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { NSFontWeightRegular })));
    l.setAlignment(NSTextAlignment::Right);
    l
}

pub fn slider(mtm: MainThreadMarker, parent: &NSView, frame: NSRect, min: f64, max: f64, tag: isize) -> Retained<NSSlider> {
    let h = handler(mtm);
    let s = unsafe { NSSlider::sliderWithValue_minValue_maxValue_target_action(0.0, min, max, Some(&h), Some(action()), mtm) };
    s.setControlSize(NSControlSize::Small);
    s.setContinuous(true);
    s.setTag(tag);
    s.setFrame(frame);
    parent.addSubview(&s);
    s
}

pub fn checkbox(mtm: MainThreadMarker, parent: &NSView, title: &str, frame: NSRect, tag: isize) -> Retained<NSButton> {
    let h = handler(mtm);
    let b = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::from_str(title), Some(&h), Some(action()), mtm) };
    b.setTag(tag);
    b.setFrame(frame);
    parent.addSubview(&b);
    b
}

pub fn button(mtm: MainThreadMarker, parent: &NSView, title: &str, frame: NSRect, tag: isize) -> Retained<NSButton> {
    let h = handler(mtm);
    let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(&h), Some(action()), mtm) };
    b.setTag(tag);
    b.setFrame(frame);
    parent.addSubview(&b);
    b
}

/// Borderless monochrome SF Symbol button.
pub fn symbol_button(mtm: MainThreadMarker, parent: &NSView, symbol: &str, tip: &str, frame: NSRect, tag: isize) -> Retained<NSButton> {
    let b = button(mtm, parent, "", frame, tag);
    b.setBordered(false);
    if let Some(img) = objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), Some(&NSString::from_str(tip))) {
        b.setImage(Some(&img));
    }
    b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    b.setToolTip(Some(&NSString::from_str(tip)));
    b
}

pub fn popup(mtm: MainThreadMarker, parent: &NSView, frame: NSRect, tag: isize) -> Retained<NSPopUpButton> {
    let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), frame, false);
    let h = handler(mtm);
    unsafe {
        p.setTarget(Some(&h));
        p.setAction(Some(action()));
    }
    p.setTag(tag);
    p.setControlSize(NSControlSize::Small);
    p.setFont(Some(&font(11.0, false)));
    parent.addSubview(&p);
    p
}

pub fn set_items(p: &NSPopUpButton, items: &[String], selected: Option<&str>) {
    let same = p.numberOfItems() as usize == items.len() && items.iter().enumerate().all(|(i, t)| p.itemTitleAtIndex(i as isize).to_string() == *t);
    if !same {
        p.removeAllItems();
        for t in items {
            p.addItemWithTitle(&NSString::from_str(t));
        }
    }
    match selected.and_then(|s| items.iter().position(|t| t == s)) {
        Some(i) => p.selectItemAtIndex(i as isize),
        None => p.selectItemAtIndex(-1),
    }
}

pub fn set_text(l: &NSTextField, s: &str) {
    if l.stringValue().to_string() != s {
        l.setStringValue(&NSString::from_str(s));
    }
}

pub fn db(v: f64) -> String {
    let v = if v.abs() < 0.05 { 0.0 } else { v };
    format!("{v:+.1} dB")
}

pub fn on(b: bool) -> isize {
    b as isize
}

fn state(sender: &NSControl) -> bool {
    let b: &NSButton = unsafe { &*(sender as *const NSControl as *const NSButton) };
    b.state() != 0
}

fn popup_title(sender: &NSControl) -> String {
    let p: &NSPopUpButton = unsafe { &*(sender as *const NSControl as *const NSPopUpButton) };
    p.titleOfSelectedItem().map(|s| s.to_string()).unwrap_or_default()
}

fn popup_index(sender: &NSControl) -> isize {
    let p: &NSPopUpButton = unsafe { &*(sender as *const NSControl as *const NSPopUpButton) };
    p.indexOfSelectedItem()
}

/// One entry point for every control.
fn handle(mtm: MainThreadMarker, sender: &NSControl) {
    let tag = sender.tag();
    let v = sender.doubleValue();
    match tag {
        T_POWER | T_AUTO_HEADROOM | T_EQ_ON | T_BASS_ON | T_PEQ_ON | T_WIDTH_ON | T_XFEED_ON | T_ROOM_ON | T_LIMIT_ON => return set_flag(tag, state(sender)),
        T_SETTINGS | T_ADVANCED | T_QUIT | T_MUTE => return command(mtm, tag),
        T_DEVICE => popover::choose_device(popup_index(sender)),
        T_FIX => settings::open_privacy(),
        T_VOLUME => popover::set_volume(v),
        T_PRESET => {
            let name = popup_title(sender);
            app::with(|a| a.apply_preset(&name));
        }
        T_SAVE_PRESET => settings::save_preset_dialog(mtm),
        T_DELETE_PRESET => settings::delete_preset_dialog(mtm),
        T_IMPORT => settings::import_dialog(mtm),
        T_EXPORT => settings::export_dialog(mtm),
        T_LOGIN => settings::set_login(state(sender)),
        T_PRIVACY => settings::open_privacy(),
        T_HEADROOM => app::with(|a| {
            a.cfg.headroom = crate::dsp::Headroom::ALL[popup_index(sender).clamp(0, 2) as usize];
            a.publish();
        }),
        T_PER_DEVICE => app::with(|a| {
            a.cfg.per_device = state(sender);
            a.publish();
        }),
        T_PEQ_ADD => app::set_sound(|s| {
            if s.filters.len() < MAX_FILTERS {
                s.filters.push(Default::default());
            }
        }),
        t if t >= T_ROW => {
            let (row, field) = (((t - T_ROW) / 10) as usize, (t - T_ROW) % 10);
            let text = sender.stringValue().to_string();
            let num = text.trim().trim_end_matches(|c: char| c.is_alphabetic() || c == ' ').replace(',', ".").parse::<f64>().ok();
            app::set_sound(|s| {
                if row >= s.filters.len() {
                    return;
                }
                if field == 5 {
                    s.filters.remove(row);
                    return;
                }
                let f = &mut s.filters[row];
                match field {
                    0 => f.enabled = state(sender),
                    1 => f.kind = Kind::from_index(popup_index(sender).max(0) as usize),
                    2 => f.freq = num.unwrap_or(f.freq).clamp(10.0, 22000.0),
                    3 => f.gain = num.unwrap_or(f.gain).clamp(-24.0, 24.0),
                    4 => f.q = num.unwrap_or(f.q).clamp(0.1, 24.0),
                    _ => {}
                }
            });
            if field == 5 {
                equalizer::rebuild_rows(mtm);
            }
        }
        T_EQ_RESET => app::set_sound(|s| {
            s.bands = [0.0; 10];
            s.mid_db = 0.0;
            s.treble_db = 0.0;
        }),
        _ => return set_value(tag, v),
    }
    if tag == T_PEQ_ADD || tag == T_PRESET || tag == T_IMPORT {
        equalizer::rebuild_rows(mtm);
    }
    refresh();
}

/// Buttons that open or quit things (also used by the status item menu).
pub fn command(mtm: MainThreadMarker, tag: isize) {
    match tag {
        T_SETTINGS => {
            menubar::close_popover();
            equalizer::open(mtm, equalizer::Tab::Settings);
        }
        T_ADVANCED => {
            menubar::close_popover();
            equalizer::open(mtm, equalizer::Tab::Equalizer);
        }
        T_QUIT => objc2_app_kit::NSApplication::sharedApplication(mtm).terminate(None),
        T_MUTE => {
            if let Some(d) = app::get(|a| a.device.clone()) {
                let m = crate::audio::devices::muted(d.id).unwrap_or(false);
                crate::audio::devices::set_muted(d.id, !m);
            }
            refresh_values();
        }
        _ => {}
    }
}

/// An on/off control (switch, checkbox, toggle) changed.
pub fn set_flag(tag: isize, on: bool) {
    match tag {
        T_POWER => return app::set_enabled(on),
        T_AUTO_HEADROOM => app::with(|a| {
            a.cfg.headroom = if on { crate::dsp::Headroom::Balanced } else { crate::dsp::Headroom::Off };
            a.publish();
        }),
        _ => app::set_sound(|s| match tag {
            T_EQ_ON => s.eq_on = on,
            T_BASS_ON => s.bass_on = on,
            T_PEQ_ON => s.peq_on = on,
            T_WIDTH_ON => s.width_on = on,
            T_XFEED_ON => s.crossfeed_on = on,
            T_ROOM_ON => s.room_on = on,
            T_LIMIT_ON => s.limiter_on = on,
            _ => {}
        }),
    }
    refresh_values();
}

/// A dropdown item was chosen.
pub fn dropdown_picked(tag: isize, index: isize) {
    match tag {
        T_PRESET => {
            let name = app::get(|a| a.presets().get(index.max(0) as usize).map(|p| p.name.clone()));
            if let Some(n) = name {
                app::with(|a| a.apply_preset(&n));
            }
            if let Some(mtm) = MainThreadMarker::new() {
                equalizer::rebuild_rows(mtm);
            }
        }
        T_DEVICE => popover::choose_device(index),
        _ => {}
    }
    refresh();
}

pub fn segment_changed(tag: isize, index: usize) {
    if tag == T_TAB {
        popover::set_tab(index);
    }
}

/// A continuous control moved (slider, dial, EQ fader) to `v`.
pub fn set_value(tag: isize, v: f64) {
    if tag == T_VOLUME {
        popover::set_volume(v);
    } else {
        app::set_sound(|s| match tag {
            T_BASS => (s.sub_db, s.punch_db, s.warmth_db) = bass::from_boost(v),
            T_MID => s.mid_db = v,
            T_TREBLE => s.treble_db = v,
            T_WIDTH => {
                s.width_on = true;
                s.width = v / 100.0;
            }
            T_PREAMP => s.preamp_db = v,
            T_BALANCE => s.balance = v / 100.0,
            T_SUB => s.sub_db = v,
            T_PUNCH => s.punch_db = v,
            T_WARMTH => s.warmth_db = v,
            T_XFEED => s.crossfeed = v / 100.0,
            T_ROOM => s.room = v / 100.0,
            T_CEILING => s.ceiling_db = v,
            t if (T_BAND0..T_BAND0 + 10).contains(&t) => s.bands[(t - T_BAND0) as usize] = v,
            _ => {}
        });
    }
    refresh_values();
}

/// Slider position and value text for a sound control.
pub fn value_for(tag: isize, a: &app::App) -> Option<(f64, String)> {
    let s = &a.cfg.sound;
    let pct = |v: f64| format!("{:.0}%", v * 100.0);
    Some(match tag {
        T_BASS => (s.sub_db, db(s.sub_db)),
        T_MID => (s.mid_db, db(s.mid_db)),
        T_TREBLE => (s.treble_db, db(s.treble_db)),
        T_WIDTH => {
            let w = if s.width_on { s.width } else { 1.0 };
            (w * 100.0, pct(w))
        }
        T_PREAMP => {
            let eff = a.effective_preamp();
            let t = if (eff - s.preamp_db).abs() > 0.05 { format!("{:+.1}→{:+.1}", s.preamp_db, eff) } else { db(s.preamp_db) };
            (s.preamp_db, t)
        }
        T_SUB => (s.sub_db, db(s.sub_db)),
        T_PUNCH => (s.punch_db, db(s.punch_db)),
        T_WARMTH => (s.warmth_db, db(s.warmth_db)),
        T_XFEED => (s.crossfeed * 100.0, pct(s.crossfeed)),
        T_ROOM => (s.room * 100.0, pct(s.room)),
        T_CEILING => (s.ceiling_db, db(s.ceiling_db)),
        T_BALANCE => {
            let b = s.balance * 100.0;
            let t = if b.abs() < 0.5 { "Center".into() } else if b < 0.0 { format!("L {:.0}", -b) } else { format!("R {:.0}", b) };
            (b, t)
        }
        t if (T_BAND0..T_BAND0 + 10).contains(&t) => {
            let g = s.bands[(t - T_BAND0) as usize];
            (g, format!("{g:+.1}"))
        }
        _ => return None,
    })
}

pub fn check_for(tag: isize, a: &app::App) -> Option<bool> {
    let s = &a.cfg.sound;
    Some(match tag {
        T_EQ_ON => s.eq_on,
        T_BASS_ON => s.bass_on,
        T_PEQ_ON => s.peq_on,
        T_WIDTH_ON => s.width_on,
        T_XFEED_ON => s.crossfeed_on,
        T_ROOM_ON => s.room_on,
        T_LIMIT_ON => s.limiter_on,
        T_AUTO_HEADROOM => a.cfg.headroom != crate::dsp::Headroom::Off,
        T_PER_DEVICE => a.cfg.per_device,
        T_LOGIN => settings::login_enabled(),
        _ => return None,
    })
}

/// Mirror state into every visible control (also re-reads the device list).
pub fn refresh() {
    if !app::ready() {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    menubar::refresh_icon(mtm);
    popover::refresh(mtm, true);
    equalizer::refresh(mtm);
}

/// Cheaper refresh while a value is being dragged: no device enumeration.
pub fn refresh_values() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    popover::refresh(mtm, false);
    equalizer::refresh(mtm);
}

pub fn alert(mtm: MainThreadMarker, title: &str, text: &str) {
    let a = objc2_app_kit::NSAlert::new(mtm);
    a.setMessageText(&NSString::from_str(title));
    a.setInformativeText(&NSString::from_str(text));
    objc2_app_kit::NSApplication::sharedApplication(mtm).activate();
    a.runModal();
}
