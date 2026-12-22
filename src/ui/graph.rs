//! Live display: spectrum of the processed output, the frequency response of
//! the actual DSP filters, and stereo output meters with limit/clip lights.
//! It only animates while on screen (`tick` is driven by a display timer that
//! exists only while the popover or window is visible).

use crate::audio::engine::Shared;
use crate::dsp::spectrum::{Analyzer, BINS, F_HI, F_LO, bin_freq};
use crate::dsp::{Meters, Sound};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSFontWeightMedium, NSForegroundColorAttributeName, NSStringDrawing, NSView};
use objc2_foundation::{NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSString};
use std::cell::RefCell;
use std::time::{Duration, Instant};

const CURVE_N: usize = 160;
const RESP_RANGE: f64 = 15.0;
const SPEC_FLOOR: f64 = -90.0;

pub struct GraphState {
    meters: bool,
    curve: Vec<f64>,
    preamp: f64,
    /// Processing state the static layer was last drawn for.
    drawn_running: bool,
    live_view: Option<Retained<LiveView>>,
}

/// Live audio data shared by every graph, updated once per display frame (one
/// FFT and one read of the meters, however many graphs are on screen).
pub struct Live {
    pub analyzer: Analyzer,
    pub running: bool,
    pub level: [f64; 2],
    pub hold: [f64; 2],
    pub reduction: f64,
    last_clips: u32,
    pub clip_until: Option<Instant>,
}

pub fn with_live<R>(f: impl FnOnce(&Live) -> R) -> R {
    LIVE.with(|l| f(&l.borrow()))
}

thread_local! {
    static LIVE: RefCell<Live> = RefCell::new(Live {
        analyzer: Analyzer::new(),
        running: false,
        level: [0.0; 2],
        hold: [0.0; 2],
        reduction: 0.0,
        last_clips: 0,
        clip_until: None,
    });
}

/// Pull new audio data (UI thread, display rate).
pub fn update_live(shared: &Shared, fs: f64, running: bool) {
    LIVE.with(|l| {
        let mut live = l.borrow_mut();
        live.running = running;
        if running {
            live.analyzer.update(&shared.meters.ring, fs);
            for ch in 0..2 {
                let p = Meters::take(&shared.meters.out_peak[ch]) as f64;
                live.level[ch] = p.max(live.level[ch] * 0.82);
                live.hold[ch] = p.max(live.hold[ch] * 0.995);
            }
            let r = Meters::take(&shared.meters.reduction_db) as f64;
            live.reduction = r.max(live.reduction * 0.9);
            let clips = shared.meters.clips.load(std::sync::atomic::Ordering::Relaxed);
            if clips != live.last_clips {
                live.last_clips = clips;
                live.clip_until = Some(Instant::now() + Duration::from_millis(1500));
            }
        } else {
            live.level = [0.0; 2];
            live.hold = [0.0; 2];
            live.reduction = 0.0;
            live.analyzer.bands = [-120.0; BINS];
        }
    });
}

define_class!(
    /// Static layer: background, grid, labels, response curve. Redrawn only
    /// when the sound or the processing state changes (text is the costly part).
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VAGraphView"]
    #[ivars = RefCell<GraphState>]
    pub struct GraphView;

    impl GraphView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            LIVE.with(|l| self.draw_static(l.borrow().running));
        }
    }
);

define_class!(
    /// Live layer on top: spectrum and meters only, redrawn every frame.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VALiveView"]
    pub struct LiveView;

    impl LiveView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            LIVE.with(|l| draw_live(self.bounds(), &l.borrow()));
        }
    }
);

fn x_of(f: f64, x0: f64, w: f64) -> f64 {
    x0 + w * (f / F_LO).ln() / (F_HI / F_LO).ln()
}

/// Plot area (x0, y0, width, height) and meter x for a graph of bounds `b`.
fn geom(b: NSRect, meters: bool) -> (f64, f64, f64, f64, f64) {
    let (w, h) = (b.size.width, b.size.height);
    let meter_w = if meters { 22.0 } else { 0.0 };
    (8.0, 8.0, w - 16.0 - meter_w, h - 22.0, w - 8.0 - meter_w + 6.0)
}

fn text(s: &str, x: f64, y: f64, size: f64, color: &NSColor) {
    let font = NSFont::monospacedDigitSystemFontOfSize_weight(size, unsafe { NSFontWeightMedium });
    let keys: [&NSAttributedStringKey; 2] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let vals: [&AnyObject; 2] = [font.as_ref(), color.as_ref()];
    let d = NSDictionary::from_slices(&keys, &vals);
    unsafe { NSString::from_str(s).drawAtPoint_withAttributes(NSPoint::new(x, y), Some(&d)) };
}

fn line(x0: f64, y0: f64, x1: f64, y1: f64, w: f64, c: &NSColor) {
    let p = NSBezierPath::bezierPath();
    p.moveToPoint(NSPoint::new(x0, y0));
    p.lineToPoint(NSPoint::new(x1, y1));
    p.setLineWidth(w);
    c.setStroke();
    p.stroke();
}

fn fill(r: NSRect, radius: f64, c: &NSColor) {
    c.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius).fill();
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), objc2_foundation::NSSize::new(w, h))
}

/// Is this view on screen right now (window visible and not fully covered)?
pub fn on_screen(v: &NSView) -> bool {
    v.window().is_some_and(|w| w.occlusionState().contains(objc2_app_kit::NSWindowOcclusionState::Visible))
}

fn draw_live(b: NSRect, live: &Live) {
    if !live.running {
        return;
    }
    let (x0, y0, gw, gh, mx) = geom(b, true);
    let p = NSBezierPath::bezierPath();
    p.moveToPoint(NSPoint::new(x0, y0 + gh));
    for i in 0..BINS {
        let db = live.analyzer.bands[i].clamp(SPEC_FLOOR, 0.0);
        p.lineToPoint(NSPoint::new(x_of(bin_freq(i), x0, gw), y0 + gh * (db / SPEC_FLOOR)));
    }
    p.lineToPoint(NSPoint::new(x0 + gw, y0 + gh));
    p.closePath();
    NSColor::systemGreenColor().colorWithAlphaComponent(0.28).setFill();
    p.fill();

    // Stereo output meters, -60..0 dBFS.
    let frac = |v: f64| ((20.0 * v.max(1e-6).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
    for ch in 0..2 {
        let x = mx + ch as f64 * 8.0;
        let lv = frac(live.level[ch]);
        let c = if live.level[ch] > 0.89 { NSColor::systemOrangeColor() } else { NSColor::systemGreenColor() };
        fill(rect(x, y0 + gh * (1.0 - lv), 5.0, gh * lv), 2.0, &c);
        let hy = y0 + gh * (1.0 - frac(live.hold[ch]));
        line(x, hy, x + 5.0, hy, 1.0, &NSColor::labelColor());
    }
    if live.clip_until.is_some_and(|t| Instant::now() < t) {
        fill(rect(x0 + 2.0, y0 + gh - 14.0, 30.0, 13.0), 3.0, &NSColor::systemRedColor());
        text("CLIP", x0 + 5.0, y0 + gh - 14.0, 9.0, &NSColor::whiteColor());
    } else if live.reduction > 0.5 {
        text(&format!("Limiting {:.1} dB", live.reduction), x0 + 2.0, y0 + gh - 14.0, 9.0, &NSColor::systemOrangeColor());
    }
}

impl GraphView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, meters: bool) -> Retained<GraphView> {
        let st = GraphState { meters, curve: vec![0.0; CURVE_N], preamp: 0.0, drawn_running: false, live_view: None };
        let this = Self::alloc(mtm).set_ivars(RefCell::new(st));
        let this: Retained<GraphView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        if meters {
            let lv: Retained<LiveView> = unsafe { msg_send![LiveView::alloc(mtm), initWithFrame: rect(0.0, 0.0, frame.size.width, frame.size.height)] };
            this.addSubview(&lv);
            this.ivars().borrow_mut().live_view = Some(lv);
        }
        this
    }

    /// Recompute the response curve from the real filter coefficients.
    pub fn set_sound(&self, sound: &Sound, fs: f64, preamp: f64) {
        {
            let mut st = self.ivars().borrow_mut();
            let freqs: Vec<f64> = (0..CURVE_N).map(|i| F_LO * (F_HI / F_LO).powf(i as f64 / (CURVE_N - 1) as f64)).collect();
            st.curve = sound.response_curve(&freqs, fs);
            st.preamp = preamp;
        }
        self.setNeedsDisplay(true);
    }

    /// Redraw the live layer with the latest `update_live` data, only while
    /// this graph is actually visible (selected tab, uncovered window).
    pub fn tick(&self) {
        if !on_screen(self) {
            return;
        }
        let running = LIVE.with(|l| l.borrow().running);
        let (lv, changed) = {
            let mut st = self.ivars().borrow_mut();
            let changed = st.drawn_running != running;
            st.drawn_running = running;
            (st.live_view.clone(), changed)
        };
        if changed {
            self.setNeedsDisplay(true);
        }
        if let Some(lv) = lv {
            lv.setNeedsDisplay(true);
        }
    }

    fn draw_static(&self, running: bool) {
        let st = self.ivars().borrow();
        let b = self.bounds();
        fill(b, 10.0, &NSColor::quaternaryLabelColor().colorWithAlphaComponent(0.12));
        let (x0, y0, gw, gh, mx) = geom(b, st.meters);

        // Grid: 100 Hz, 1 kHz, 10 kHz and 0 dB.
        let grid = NSColor::separatorColor();
        let muted = NSColor::tertiaryLabelColor();
        for (f, l) in [(100.0, "100"), (1000.0, "1k"), (10000.0, "10k")] {
            let x = x_of(f, x0, gw);
            line(x, y0, x, y0 + gh, 0.5, &grid);
            text(l, x + 2.0, y0 + gh + 1.0, 9.0, &muted);
        }
        let mid = y0 + gh / 2.0;
        line(x0, mid, x0 + gw, mid, 0.5, &grid);
        text("+15", x0, y0 - 1.0, 9.0, &muted);
        text("-15", x0, y0 + gh - 11.0, 9.0, &muted);
        if st.meters && !running {
            text("Processing off", x0 + gw / 2.0 - 38.0, y0 + gh / 2.0 + 4.0, 10.0, &NSColor::secondaryLabelColor());
        }

        // Frequency response of the active filters.
        let p = NSBezierPath::bezierPath();
        for (i, db) in st.curve.iter().enumerate() {
            let f = F_LO * (F_HI / F_LO).powf(i as f64 / (CURVE_N - 1) as f64);
            let y = mid - (db.clamp(-RESP_RANGE, RESP_RANGE) / RESP_RANGE) * gh / 2.0;
            let pt = NSPoint::new(x_of(f, x0, gw), y);
            if i == 0 { p.moveToPoint(pt) } else { p.lineToPoint(pt) }
        }
        p.setLineWidth(1.6);
        NSColor::systemBlueColor().setStroke();
        p.stroke();
        text(&format!("Preamp {}", super::db(st.preamp)), x0 + gw - 84.0, y0 - 1.0, 9.0, &muted);

        if st.meters {
            for ch in 0..2 {
                fill(rect(mx + ch as f64 * 8.0, y0, 5.0, gh), 2.0, &NSColor::quaternaryLabelColor());
            }
            text("L R", mx - 1.0, y0 + gh + 1.0, 8.0, &muted);
        }
    }
}
