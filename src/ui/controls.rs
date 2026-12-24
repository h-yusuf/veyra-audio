//! The interactive EQ curve: ten draggable nodes on the real response of the
//! DSP (graphic bands are compensated, so the curve passes through each node),
//! a mint fill under it and the live spectrum behind.
//!
//! Three stacked views so each redraws only when needed:
//!   EqField   grid + labels (static), receives the mouse
//!   SpecLayer spectrum bars (every display frame while visible)
//!   CurveLayer fill, curve, nodes, value bubble (when values change)

use super::graph::{on_screen, with_live};
use super::theme::{self, accent, accent_a, draw_text, font, line, rect, secondary, text, text_size};
use crate::dsp::equalizer::{BAND_RANGE, BANDS, band_label};
use crate::dsp::spectrum::{BINS, bin_freq};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSAccessibility, NSBezierPath, NSColor, NSEvent, NSGradient, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;
use std::time::Instant;

pub struct EqState {
    bands: [f64; 10],
    enabled: bool,
    curve: Vec<(f64, f64)>,
    drag: Option<(usize, f64, f64)>,
    shown: Option<(usize, Instant)>,
    spec: Option<Retained<SpecLayer>>,
    top: Option<Retained<CurveLayer>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VAEqField"]
    #[ivars = RefCell<EqState>]
    pub struct EqField;

    impl EqField {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _r: NSRect) {
            self.draw_grid();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let band = self.band_at(p.x);
            if e.clickCount() == 2 {
                return self.commit(band, 0.0);
            }
            let v = self.ivars().borrow().bands[band];
            {
                let mut s = self.ivars().borrow_mut();
                s.drag = Some((band, p.y, v));
                s.shown = Some((band, Instant::now()));
            }
            self.redraw_curve();
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let next = {
                let s = self.ivars().borrow();
                let Some((band, y0, v0)) = s.drag else { return };
                let (_, _, _, h) = plot(self.bounds());
                let fine = if e.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Option) { 0.25 } else { 1.0 };
                (band, ((v0 - (p.y - y0) / h * 2.0 * BAND_RANGE * fine) * 2.0).round() / 2.0)
            };
            self.commit(next.0, next.1);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            {
                let mut s = self.ivars().borrow_mut();
                s.drag = None;
                if let Some((b, _)) = s.shown {
                    s.shown = Some((b, Instant::now()));
                }
            }
            self.redraw_curve();
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let band = self.band_at(p.x);
            let k = if e.hasPreciseScrollingDeltas() { 0.05 } else { 0.5 };
            let v = self.ivars().borrow().bands[band] + e.scrollingDeltaY() * k;
            self.ivars().borrow_mut().shown = Some((band, Instant::now()));
            self.commit(band, (v * 2.0).round() / 2.0);
        }
    }
);

macro_rules! layer {
    ($name:ident, $objc:literal, $draw:ident) => {
        define_class!(
            #[unsafe(super(NSView))]
            #[thread_kind = MainThreadOnly]
            #[name = $objc]
            pub struct $name;

            impl $name {
                #[unsafe(method(isFlipped))]
                fn is_flipped(&self) -> bool {
                    true
                }

                #[unsafe(method(isOpaque))]
                fn is_opaque(&self) -> bool {
                    false
                }

                // Clicks go to the EqField underneath.
                #[unsafe(method(hitTest:))]
                fn hit_test(&self, _p: NSPoint) -> *mut AnyObject {
                    std::ptr::null_mut()
                }

                #[unsafe(method(drawRect:))]
                fn draw_rect(&self, _r: NSRect) {
                    if let Some(sup) = unsafe { self.superview() } {
                        let field: &EqField = unsafe { &*(Retained::as_ptr(&sup) as *const EqField) };
                        field.$draw(self.bounds());
                    }
                }
            }
        );
    };
}
layer!(SpecLayer, "VASpecLayer", draw_spectrum);
layer!(CurveLayer, "VACurveLayer", draw_curve);

/// Plot area (x0, y0, width, height) inside the field: dB labels on the left,
/// frequency labels below.
fn plot(b: NSRect) -> (f64, f64, f64, f64) {
    (52.0, 8.0, b.size.width - 52.0 - 6.0, b.size.height - 8.0 - 26.0)
}

/// Bands are octave spaced, so equal columns are a true log-frequency axis.
fn fx(f: f64, x0: f64, w: f64) -> f64 {
    x0 + w / 10.0 * (0.5 + (f / BANDS[0]).log2())
}

impl EqField {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<EqField> {
        let st = EqState { bands: [0.0; 10], enabled: true, curve: Vec::new(), drag: None, shown: None, spec: None, top: None };
        let this: Retained<EqField> = unsafe { msg_send![super(Self::alloc(mtm).set_ivars(RefCell::new(st))), initWithFrame: frame] };
        let inner = rect(0.0, 0.0, frame.size.width, frame.size.height);
        let spec: Retained<SpecLayer> = unsafe { msg_send![SpecLayer::alloc(mtm), initWithFrame: inner] };
        let top: Retained<CurveLayer> = unsafe { msg_send![CurveLayer::alloc(mtm), initWithFrame: inner] };
        this.addSubview(&spec);
        this.addSubview(&top);
        {
            let mut s = this.ivars().borrow_mut();
            s.spec = Some(spec);
            s.top = Some(top);
        }
        this.setAccessibilityElement(true);
        this.setAccessibilityLabel(Some(&NSString::from_str("Equalizer curve, 10 bands. Drag a point up or down, scroll over it, double-click to reset.")));
        this
    }

    fn band_at(&self, x: f64) -> usize {
        let (x0, _, w, _) = plot(self.bounds());
        (((x - x0) / (w / 10.0)).floor().max(0.0) as usize).min(9)
    }

    fn commit(&self, band: usize, v: f64) {
        super::set_value(super::T_BAND0 + band as isize, v.clamp(-BAND_RANGE, BAND_RANGE));
    }

    fn redraw_curve(&self) {
        let top = self.ivars().borrow().top.clone();
        if let Some(t) = top {
            t.setNeedsDisplay(true);
        }
    }

    pub fn set(&self, bands: [f64; 10], enabled: bool, sound: &crate::dsp::Sound, fs: f64) {
        {
            let mut s = self.ivars().borrow_mut();
            let (x0, _, w, _) = plot(self.bounds());
            let n = 140;
            let freqs: Vec<f64> = (0..=n).map(|i| BANDS[0] / 2f64.sqrt() * 2f64.powf(10.0 * i as f64 / n as f64)).collect();
            let db = sound.response_curve(&freqs, fs);
            let curve: Vec<(f64, f64)> = freqs.iter().zip(db).map(|(f, d)| (fx(*f, x0, w), d)).collect();
            if s.bands == bands && s.enabled == enabled && s.curve == curve {
                return;
            }
            s.bands = bands;
            s.enabled = enabled;
            s.curve = curve;
        }
        self.redraw_curve();
    }

    /// Display tick: spectrum, and the value bubble's fade-out.
    pub fn tick(&self) {
        if !on_screen(self) {
            return;
        }
        let (spec, fading) = {
            let s = self.ivars().borrow();
            (s.spec.clone(), s.shown.is_some_and(|(_, t)| t.elapsed().as_secs_f64() < 1.2))
        };
        if let Some(sp) = spec {
            sp.setNeedsDisplay(true);
        }
        if fading {
            self.redraw_curve();
        }
    }

    fn y_of(db: f64, y0: f64, h: f64) -> f64 {
        y0 + h / 2.0 - db.clamp(-BAND_RANGE - 2.0, BAND_RANGE + 2.0) / BAND_RANGE * h / 2.0
    }

    fn draw_grid(&self) {
        let b = self.bounds();
        let (x0, y0, w, h) = plot(b);
        let f = font(12.0, false);
        for (db, l) in [(12.0, "+12 dB"), (0.0, "0 dB"), (-12.0, "−12 dB")] {
            let y = Self::y_of(db, y0, h);
            line(x0, y, x0 + w, y, if db == 0.0 { 1.0 } else { 0.5 }, &theme::hairline());
            draw_text(l, x0 - 10.0, y - text_size(l, &f).height / 2.0, &f, &secondary(), 2);
        }
        for db in [6.0, -6.0] {
            let y = Self::y_of(db, y0, h);
            line(x0, y, x0 + w, y, 0.5, &NSColor::colorWithWhite_alpha(1.0, 0.04));
        }
        let lf = font(12.0, false);
        for i in 0..10 {
            let x = x0 + w / 10.0 * (i as f64 + 0.5);
            line(x, y0, x, y0 + h, 0.5, &NSColor::colorWithWhite_alpha(1.0, 0.05));
            draw_text(&band_label(i), x, y0 + h + 8.0, &lf, &secondary(), 1);
        }
    }

    fn draw_spectrum(&self, b: NSRect) {
        with_live(|live| {
            if !live.running {
                return;
            }
            let (x0, y0, w, h) = plot(b);
            accent_a(0.12).setFill();
            for i in 0..BINS {
                let x = fx(bin_freq(i), x0, w);
                if x < x0 || x > x0 + w {
                    continue;
                }
                let lv = ((live.analyzer.bands[i] + 90.0) / 90.0).clamp(0.0, 1.0);
                let bh = h * 0.62 * lv;
                if bh > 0.5 {
                    NSBezierPath::fillRect(rect(x - 1.0, y0 + h - bh, 2.0, bh));
                }
            }
        });
    }

    fn draw_curve(&self, b: NSRect) {
        let s = self.ivars().borrow();
        let (x0, y0, w, h) = plot(b);
        let pts: Vec<NSPoint> = s.curve.iter().filter(|(x, _)| *x >= x0 && *x <= x0 + w).map(|(x, db)| NSPoint::new(*x, Self::y_of(*db, y0, h))).collect();
        if pts.len() < 2 {
            return;
        }
        // Fill from the curve to the bottom, mint fading out.
        if s.enabled {
            let fill = NSBezierPath::bezierPath();
            fill.moveToPoint(NSPoint::new(pts[0].x, y0 + h));
            for p in &pts {
                fill.lineToPoint(*p);
            }
            fill.lineToPoint(NSPoint::new(pts[pts.len() - 1].x, y0 + h));
            fill.closePath();
            if let Some(g) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &accent_a(0.34), &accent_a(0.03)) {
                g.drawInBezierPath_angle(&fill, 90.0);
            }
        }
        let path = NSBezierPath::bezierPath();
        for (i, p) in pts.iter().enumerate() {
            if i == 0 { path.moveToPoint(*p) } else { path.lineToPoint(*p) }
        }
        path.setLineWidth(2.0);
        path.setLineJoinStyle(objc2_app_kit::NSLineJoinStyle::Round);
        let ink = if s.enabled { accent() } else { NSColor::colorWithWhite_alpha(0.6, 0.6) };
        ink.setStroke();
        path.stroke();

        // Nodes on the band centres.
        let drag = s.drag.map(|d| d.0);
        for (i, g) in s.bands.iter().enumerate() {
            let x = x0 + w / 10.0 * (i as f64 + 0.5);
            let y = Self::y_of(*g, y0, h);
            let r = if drag == Some(i) { 8.0 } else { 6.0 };
            ink.setFill();
            NSBezierPath::bezierPathWithOvalInRect(rect(x - r, y - r, 2.0 * r, 2.0 * r)).fill();
            NSColor::whiteColor().setFill();
            let ri = r - 2.5;
            NSBezierPath::bezierPathWithOvalInRect(rect(x - ri, y - ri, 2.0 * ri, 2.0 * ri)).fill();
        }

        // Value bubble while dragging/scrolling, fading after release.
        if let Some((band, t)) = s.shown {
            let age = if s.drag.is_some() { 0.0 } else { t.elapsed().as_secs_f64() };
            if age < 1.2 {
                let a = (1.0 - (age - 0.9).max(0.0) / 0.3).clamp(0.0, 1.0);
                let g = s.bands[band];
                let txt = format!("{} {g:+.1} dB", band_label(band));
                let f = font(12.0, true);
                let sz = text_size(&txt, &f);
                let cx = (x0 + w / 10.0 * (band as f64 + 0.5)).clamp(x0 + sz.width / 2.0 + 8.0, x0 + w - sz.width / 2.0 - 8.0);
                let ty = (Self::y_of(g, y0, h) - 34.0).max(0.0);
                theme::round_rect(rect(cx - sz.width / 2.0 - 8.0, ty, sz.width + 16.0, sz.height + 6.0), 8.0, &NSColor::colorWithSRGBRed_green_blue_alpha(0.165, 0.196, 0.204, a), None);
                draw_text(&txt, cx, ty + 3.0, &f, &text().colorWithAlphaComponent(a), 1);
            }
        }
        let _ = NSSize::ZERO;
    }
}
