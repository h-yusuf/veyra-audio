//! The optional advanced window: 10-band graphic EQ, parametric EQ, effects
//! and settings, as tabs of one native window.

use super::graph::GraphView;
use super::*;
use crate::app;
use crate::dsp::biquad::Kind;
use crate::dsp::equalizer::{BAND_RANGE, band_label};
use dispatch2::DispatchQueue;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSBackingStoreType, NSScrollView, NSTabView, NSTabViewItem, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use std::cell::RefCell;

const WW: f64 = 660.0;
const WH: f64 = 600.0;
const CW: f64 = 620.0; // tab content width

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Equalizer = 0,
    Settings = 3,
}

struct Row {
    on: Retained<NSButton>,
    kind: Retained<NSPopUpButton>,
    freq: Retained<NSTextField>,
    gain: Retained<NSTextField>,
    q: Retained<NSTextField>,
}

struct Win {
    window: Retained<NSWindow>,
    tabs: Retained<NSTabView>,
    graphs: Vec<Retained<GraphView>>,
    sliders: Vec<(isize, Retained<NSSlider>, Retained<NSTextField>)>,
    checks: Vec<(isize, Retained<NSButton>)>,
    presets: Retained<NSPopUpButton>,
    rows_view: Retained<Flipped>,
    rows: Vec<Row>,
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
    static DELEGATE: std::cell::OnceCell<Retained<WinDelegate>> = const { std::cell::OnceCell::new() };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VAWindowDelegate"]
    pub struct WinDelegate;

    unsafe impl NSObjectProtocol for WinDelegate {}

    unsafe impl NSWindowDelegate for WinDelegate {
        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _n: &objc2_foundation::NSNotification) {
            // Check after the close completes.
            DispatchQueue::main().exec_async(menubar::stop_display_if_hidden);
        }

        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn occlusion_changed(&self, _n: &objc2_foundation::NSNotification) {
            // Covered or minimized: stop drawing. Uncovered: resume.
            if visible() {
                menubar::start_display();
            } else {
                menubar::stop_display_if_hidden();
            }
        }
    }
);

/// On screen and not fully covered by other windows.
pub fn visible() -> bool {
    WIN.with(|w| {
        w.borrow().as_ref().is_some_and(|w| w.window.isVisible() && w.window.occlusionState().contains(objc2_app_kit::NSWindowOcclusionState::Visible))
    })
}

pub fn open(mtm: MainThreadMarker, tab: Tab) {
    if WIN.with(|w| w.borrow().is_none()) {
        build(mtm);
    }
    WIN.with(|w| {
        if let Some(w) = w.borrow().as_ref() {
            w.tabs.selectTabViewItemAtIndex(tab as isize);
            if !w.window.isVisible() {
                w.window.center();
            }
            w.window.makeKeyAndOrderFront(None);
        }
    });
    objc2_app_kit::NSApplication::sharedApplication(mtm).activate();
    refresh(mtm);
    menubar::start_display();
}

fn build(mtm: MainThreadMarker) {
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::FullSizeContentView;
    let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect(0.0, 0.0, WW, WH), style, NSBackingStoreType::Buffered, false) };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("Veyra Audio"));
    window.setTitlebarAppearsTransparent(true);
    let del = DELEGATE.with(|d| d.get_or_init(|| unsafe { msg_send![WinDelegate::alloc(mtm), init] }).clone());
    window.setDelegate(Some(ProtocolObject::from_ref(&*del)));

    let fx = NSVisualEffectView::new(mtm);
    fx.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
    fx.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    fx.setState(NSVisualEffectState::FollowsWindowActiveState);
    window.setContentView(Some(&fx));

    let tabs = NSTabView::new(mtm);
    tabs.setFrame(rect(12.0, 12.0, WW - 24.0, WH - 50.0));
    fx.addSubview(&tabs);

    let mut sliders = vec![];
    let mut checks = vec![];
    let mut graphs = vec![];

    // --- Equalizer ---
    let eq = Flipped::new(mtm, CW, 520.0);
    let g = GraphView::new(mtm, rect(10.0, 10.0, CW - 20.0, 160.0), true);
    eq.addSubview(&g);
    graphs.push(g);
    checks.push((T_EQ_ON, checkbox(mtm, &eq, "Graphic equalizer", rect(10.0, 182.0, 160.0, 20.0), T_EQ_ON)));
    let presets = popup(mtm, &eq, rect(CW - 330.0, 180.0, 180.0, 22.0), T_PRESET);
    small(&button(mtm, &eq, "Save…", rect(CW - 144.0, 180.0, 64.0, 22.0), T_SAVE_PRESET));
    small(&button(mtm, &eq, "Delete…", rect(CW - 76.0, 180.0, 66.0, 22.0), T_DELETE_PRESET));
    let cols: Vec<(isize, String, f64, f64)> = std::iter::once((T_PREAMP, "Preamp".to_string(), -18.0, 6.0))
        .chain((0..10).map(|i| (T_BAND0 + i as isize, band_label(i), -BAND_RANGE, BAND_RANGE)))
        .collect();
    let step = (CW - 40.0) / cols.len() as f64;
    for (i, (tag, name, min, max)) in cols.into_iter().enumerate() {
        let x = 20.0 + i as f64 * step + if i == 0 { 0.0 } else { 8.0 };
        let val = value_label(mtm, &eq, rect(x - 6.0, 214.0, step, 14.0));
        val.setAlignment(NSTextAlignment::Center);
        let s = slider(mtm, &eq, rect(x + step / 2.0 - 15.0, 232.0, 24.0, 190.0), min, max, tag);
        s.setVertical(true);
        s.setNumberOfTickMarks(if tag == T_PREAMP { 0 } else { 5 });
        let l = label(mtm, &eq, &name, rect(x - 6.0, 428.0, step, 16.0), 11.0, true);
        l.setAlignment(NSTextAlignment::Center);
        sliders.push((tag, s, val));
    }
    small(&button(mtm, &eq, "Reset Bands", rect(10.0, 462.0, 110.0, 24.0), T_EQ_RESET));
    let hint = label(mtm, &eq, "Curve shows the real response of every active filter. Automatic headroom keeps the peak at 0 dBFS.", rect(130.0, 466.0, CW - 140.0, 16.0), 11.0, true);
    hint.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
    add_tab(&tabs, "Equalizer", &eq);

    // --- Parametric ---
    let pq = Flipped::new(mtm, CW, 520.0);
    let g = GraphView::new(mtm, rect(10.0, 10.0, CW - 20.0, 150.0), false);
    pq.addSubview(&g);
    graphs.push(g);
    checks.push((T_PEQ_ON, checkbox(mtm, &pq, "Parametric equalizer", rect(10.0, 172.0, 180.0, 20.0), T_PEQ_ON)));
    small(&button(mtm, &pq, "Add Filter", rect(CW - 330.0, 170.0, 96.0, 22.0), T_PEQ_ADD));
    small(&button(mtm, &pq, "Import AutoEQ…", rect(CW - 230.0, 170.0, 120.0, 22.0), T_IMPORT));
    small(&button(mtm, &pq, "Export…", rect(CW - 106.0, 170.0, 96.0, 22.0), T_EXPORT));
    for (t, x, w) in [("On", 14.0, 30.0), ("Type", 48.0, 120.0), ("Frequency (Hz)", 178.0, 110.0), ("Gain (dB)", 298.0, 90.0), ("Q", 398.0, 80.0)] {
        label(mtm, &pq, t, rect(x, 202.0, w, 14.0), 11.0, true);
    }
    let scroll = NSScrollView::new(mtm);
    scroll.setFrame(rect(10.0, 220.0, CW - 20.0, 270.0));
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(false);
    let rows_view = Flipped::new(mtm, CW - 40.0, 16.0 * 30.0);
    scroll.setDocumentView(Some(&rows_view));
    pq.addSubview(&scroll);
    add_tab(&tabs, "Parametric", &pq);

    // --- Effects ---
    let fxv = Flipped::new(mtm, CW, 520.0);
    let mut y = 10.0;
    let section = |y: &mut f64, title: &str, tag: Option<isize>, checks: &mut Vec<(isize, Retained<NSButton>)>| {
        match tag {
            Some(t) => checks.push((t, checkbox(mtm, &fxv, title, rect(10.0, *y, 300.0, 20.0), t))),
            None => {
                let l = label(mtm, &fxv, title, rect(12.0, *y + 2.0, 300.0, 16.0), 12.0, false);
                l.setFont(Some(&font(12.0, true)));
            }
        }
        *y += 24.0;
    };
    let row = |y: &mut f64, name: &str, tag: isize, min: f64, max: f64, sliders: &mut Vec<(isize, Retained<NSSlider>, Retained<NSTextField>)>| {
        label(mtm, &fxv, name, rect(34.0, *y + 2.0, 170.0, 16.0), 12.0, true);
        let s = slider(mtm, &fxv, rect(210.0, *y, CW - 210.0 - 100.0, 20.0), min, max, tag);
        let v = value_label(mtm, &fxv, rect(CW - 92.0, *y + 3.0, 80.0, 15.0));
        sliders.push((tag, s, v));
        *y += 25.0;
    };
    section(&mut y, "Bass & tone", Some(T_BASS_ON), &mut checks);
    row(&mut y, "Sub-bass  20–60 Hz", T_SUB, -12.0, 12.0, &mut sliders);
    row(&mut y, "Punch  60–120 Hz", T_PUNCH, -12.0, 12.0, &mut sliders);
    row(&mut y, "Warmth  120–250 Hz", T_WARMTH, -12.0, 12.0, &mut sliders);
    row(&mut y, "Midrange  1 kHz", T_MID, -12.0, 12.0, &mut sliders);
    row(&mut y, "Treble  6 kHz shelf", T_TREBLE, -12.0, 12.0, &mut sliders);
    y += 6.0;
    section(&mut y, "Stereo width (mid/side)", Some(T_WIDTH_ON), &mut checks);
    row(&mut y, "Width", T_WIDTH, 0.0, 200.0, &mut sliders);
    y += 6.0;
    section(&mut y, "Headphone crossfeed", Some(T_XFEED_ON), &mut checks);
    row(&mut y, "Amount", T_XFEED, 0.0, 100.0, &mut sliders);
    y += 6.0;
    section(&mut y, "Virtual room (subtle early reflections)", Some(T_ROOM_ON), &mut checks);
    row(&mut y, "Amount", T_ROOM, 0.0, 100.0, &mut sliders);
    y += 6.0;
    section(&mut y, "Output protection (bass gives way first, then limiter)", Some(T_LIMIT_ON), &mut checks);
    row(&mut y, "Ceiling", T_CEILING, -6.0, 0.0, &mut sliders);
    y += 8.0;
    let note = NSTextField::wrappingLabelWithString(
        &NSString::from_str("These are stereo enhancements for headphones and speakers. They are not Dolby Atmos or Apple Spatial Audio and do not use head tracking. Each effect can be bypassed on its own."),
        mtm,
    );
    note.setFont(Some(&font(11.0, false)));
    note.setTextColor(Some(&NSColor::secondaryLabelColor()));
    note.setFrame(rect(12.0, y, CW - 24.0, 32.0));
    fxv.addSubview(&note);
    add_tab(&tabs, "Effects", &fxv);

    // --- Settings ---
    let st = Flipped::new(mtm, CW, 520.0);
    settings::build_tab(mtm, &st, &mut checks);
    add_tab(&tabs, "Settings", &st);

    WIN.with(|w| *w.borrow_mut() = Some(Win { window, tabs, graphs, sliders, checks, presets, rows_view, rows: vec![] }));
    rebuild_rows(mtm);
}

fn small(b: &NSButton) {
    b.setControlSize(NSControlSize::Small);
    b.setFont(Some(&font(11.0, false)));
}

fn add_tab(tabs: &NSTabView, title: &str, view: &NSView) {
    let item = NSTabViewItem::new();
    item.setLabel(&NSString::from_str(title));
    item.setView(Some(view));
    tabs.addTabViewItem(&item);
}

fn field(mtm: MainThreadMarker, parent: &NSView, frame: NSRect, tag: isize) -> Retained<NSTextField> {
    let f = NSTextField::new(mtm);
    f.setFrame(frame);
    f.setEditable(true);
    f.setBezeled(true);
    f.setControlSize(NSControlSize::Small);
    f.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { objc2_app_kit::NSFontWeightRegular })));
    f.setTag(tag);
    unsafe {
        f.setTarget(Some(&handler(mtm)));
        f.setAction(Some(action()));
    }
    parent.addSubview(&f);
    f
}

/// Recreate the parametric rows (after add/delete/import/preset).
pub fn rebuild_rows(mtm: MainThreadMarker) {
    WIN.with(|w| {
        let mut w = w.borrow_mut();
        let Some(w) = w.as_mut() else { return };
        for v in w.rows_view.subviews().iter() {
            v.removeFromSuperview();
        }
        let n = app::get(|a| a.cfg.sound.filters.len());
        let parent: &NSView = &w.rows_view;
        w.rows = (0..n)
            .map(|i| {
                let y = 4.0 + i as f64 * 30.0;
                let t = T_ROW + i as isize * 10;
                let on = checkbox(mtm, parent, "", rect(6.0, y + 2.0, 24.0, 18.0), t);
                let kind = popup(mtm, parent, rect(36.0, y, 120.0, 22.0), t + 1);
                set_items(&kind, &Kind::ALL.iter().map(|k| k.label().to_string()).collect::<Vec<_>>(), None);
                let freq = field(mtm, parent, rect(168.0, y + 1.0, 100.0, 20.0), t + 2);
                let gain = field(mtm, parent, rect(288.0, y + 1.0, 80.0, 20.0), t + 3);
                let q = field(mtm, parent, rect(388.0, y + 1.0, 70.0, 20.0), t + 4);
                symbol_button(mtm, parent, "minus.circle", "Delete filter", rect(470.0, y + 1.0, 22.0, 20.0), t + 5);
                Row { on, kind, freq, gain, q }
            })
            .collect();
        w.rows_view.setFrameSize(NSSize::new(CW - 40.0, (n as f64 * 30.0 + 8.0).max(250.0)));
    });
    refresh(mtm);
}

pub fn refresh(_mtm: MainThreadMarker) {
    WIN.with(|w| {
        let w = w.borrow();
        let Some(w) = w.as_ref() else { return };
        app::get(|a| {
            for (tag, s, v) in &w.sliders {
                if let Some((x, mut t)) = value_for(*tag, a) {
                    if *tag == T_PREAMP {
                        // Narrow column: the graph shows the effective value.
                        t = format!("{:+.1}", a.cfg.sound.preamp_db);
                    }
                    s.setDoubleValue(x);
                    set_text(v, &t);
                }
            }
            for (tag, b) in &w.checks {
                if let Some(c) = check_for(*tag, a) {
                    b.setState(on(c));
                }
            }
            let mut names: Vec<String> = a.presets().into_iter().map(|p| p.name).collect();
            let cur = a.current_preset().unwrap_or_else(|| {
                names.push("Edited".into());
                "Edited".into()
            });
            set_items(&w.presets, &names, Some(&cur));
            for g in &w.graphs {
                g.set_sound(&a.cfg.sound, a.sample_rate(), a.effective_preamp());
            }
            let fmt = |v: f64, d: usize| format!("{v:.d$}");
            for (r, f) in w.rows.iter().zip(&a.cfg.sound.filters) {
                r.on.setState(on(f.enabled));
                r.kind.selectItemAtIndex(f.kind.index() as isize);
                // Don't overwrite a field the user is typing in.
                for (fld, txt) in [(&r.freq, fmt(f.freq, 0)), (&r.gain, fmt(f.gain, 1)), (&r.q, fmt(f.q, 2))] {
                    if fld.currentEditor().is_none() {
                        set_text(fld, &txt);
                    }
                }
                r.gain.setEnabled(f.kind.uses_gain());
            }
        });
        settings::refresh_tab();
    });
}

pub fn tick() {
    WIN.with(|w| {
        let w = w.borrow();
        let Some(w) = w.as_ref() else { return };
        if !w.window.isVisible() {
            return;
        }
        // Graphs skip themselves when their tab is hidden or the window covered.
        for g in &w.graphs {
            g.tick();
        }
        settings::tick();
    });
}

pub fn show_tab(i: isize) {
    WIN.with(|w| {
        if let Some(w) = w.borrow().as_ref() {
            w.tabs.selectTabViewItemAtIndex(i);
        }
    });
}

pub fn content_view() -> Option<Retained<NSView>> {
    WIN.with(|w| w.borrow().as_ref().and_then(|w| w.window.contentView()))
}
