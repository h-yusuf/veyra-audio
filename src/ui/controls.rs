//! Custom controls for the popover:
//! - `Dial`: a rotary knob (drag up/down, scroll, arrow keys, double-click resets).
//! - `EqField`: the 10 graphic-EQ faders standing inside the live spectrum,
//!   with the real response curve through them and stereo output meters.
//!
//! Both only redraw when their value changes, except `EqField`'s live layer,
//! which the display timer refreshes while the popover is on screen.

use super::graph::{Live, on_screen, with_live};
use crate::dsp::equalizer::{BAND_RANGE, BANDS};
use crate::dsp::spectrum::{BINS, bin_freq};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSBezierPath, NSColor, NSEvent, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSStringDrawing, NSView,
};
use objc2_foundation::{NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;
use std::time::Instant;

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn text_size(s: &str, font: &NSFont) -> NSSize {
    let keys: [&NSAttributedStringKey; 1] = unsafe { [NSFontAttributeName] };
    let vals: [&AnyObject; 1] = [font.as_ref()];
    let d = NSDictionary::from_slices(&keys, &vals);
    unsafe { NSString::from_str(s).sizeWithAttributes(Some(&d)) }
}

fn text_center(s: &str, cx: f64, y: f64, font: &NSFont, color: &NSColor) {
    let keys: [&NSAttributedStringKey; 2] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let vals: [&AnyObject; 2] = [font.as_ref(), color.as_ref()];
    let d = NSDictionary::from_slices(&keys, &vals);
    let w = text_size(s, font).width;
    unsafe { NSString::from_str(s).drawAtPoint_withAttributes(NSPoint::new(cx - w / 2.0, y), Some(&d)) };
}

fn polyline(points: &[NSPoint], width: f64, color: &NSColor) {
    let p = NSBezierPath::bezierPath();
    for (i, pt) in points.iter().enumerate() {
        if i == 0 { p.moveToPoint(*pt) } else { p.lineToPoint(*pt) }
    }
    p.setLineWidth(width);
    p.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
    p.setLineJoinStyle(objc2_app_kit::NSLineJoinStyle::Round);
    color.setStroke();
    p.stroke();
}

fn capsule(r: NSRect, color: &NSColor) {
    let rad = r.size.width.min(r.size.height) / 2.0;
    color.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, rad, rad).fill();
}

/// Signal green for boosts and "active", cut blue for reductions.
pub fn boost_color() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.204, 0.780, 0.482, 1.0)
}
pub fn cut_color() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.298, 0.553, 1.0, 1.0)
}

// ---------------------------------------------------------------- Dial

pub struct DialState {
    tag: isize,
    title: String,
    min: f64,
    max: f64,
    reset: f64,
    /// Arc grows from the reset value (balance, ±dB) instead of from min.
    bipolar: bool,
    value: f64,
    text: String,
    enabled: bool,
    drag: Option<(f64, f64)>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "VADial"]
    #[ivars = RefCell<DialState>]
    pub struct Dial;

    impl Dial {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            self.ivars().borrow().enabled
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _r: NSRect) {
            self.draw();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let (enabled, reset, value) = {
                let s = self.ivars().borrow();
                (s.enabled, s.reset, s.value)
            };
            if !enabled {
                return;
            }
            if let Some(w) = self.window() {
                w.makeFirstResponder(Some(self));
            }
            if e.clickCount() == 2 {
                self.commit(reset);
                return;
            }
            self.ivars().borrow_mut().drag = Some((e.locationInWindow().y, value));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let next = {
                let s = self.ivars().borrow();
                let Some((y0, v0)) = s.drag else { return };
                // 160 pt of travel covers the full range; Option for fine control.
                let fine = if e.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Option) { 0.2 } else { 1.0 };
                v0 + (e.locationInWindow().y - y0) / 160.0 * (s.max - s.min) * fine
            };
            self.commit(next);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            self.ivars().borrow_mut().drag = None;
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let next = {
                let s = self.ivars().borrow();
                if !s.enabled {
                    return;
                }
                let k = if e.hasPreciseScrollingDeltas() { 0.004 } else { 0.03 };
                s.value + e.scrollingDeltaY() * k * (s.max - s.min)
            };
            self.commit(next);
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let step = {
                let s = self.ivars().borrow();
                (s.max - s.min) / 48.0
            };
            let code = e.keyCode();
            let v = self.ivars().borrow().value;
            match code {
                126 | 124 => self.commit(v + step), // up, right
                125 | 123 => self.commit(v - step), // down, left
                _ => unsafe {
                    let _: () = msg_send![super(self), keyDown: e];
                },
            }
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool {
            self.setNeedsDisplay(true);
            true
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first(&self) -> bool {
            self.setNeedsDisplay(true);
            true
        }
    }
);

impl Dial {
    #[allow(clippy::too_many_arguments)]
    pub fn new(mtm: MainThreadMarker, frame: NSRect, tag: isize, title: &str, min: f64, max: f64, reset: f64, bipolar: bool) -> Retained<Dial> {
        let st = DialState { tag, title: title.into(), min, max, reset, bipolar, value: reset, text: String::new(), enabled: true, drag: None };
        let this: Retained<Dial> = unsafe { msg_send![super(Self::alloc(mtm).set_ivars(RefCell::new(st))), initWithFrame: frame] };
        this.setAccessibilityElement(true);
        this.setAccessibilityLabel(Some(&NSString::from_str(title)));
        unsafe { this.setAccessibilityRole(Some(objc2_app_kit::NSAccessibilitySliderRole)) };
        this
    }

    fn commit(&self, v: f64) {
        let (tag, v) = {
            let s = self.ivars().borrow();
            (s.tag, v.clamp(s.min, s.max))
        };
        // Borrow released: set_value refreshes every control, this one included.
        super::set_value(tag, v);
    }

    pub fn set(&self, value: f64, text: &str, enabled: bool) {
        let changed = {
            let mut s = self.ivars().borrow_mut();
            let changed = s.value != value || s.text != text || s.enabled != enabled;
            s.value = value;
            s.text = text.to_string();
            s.enabled = enabled;
            changed
        };
        if changed {
            unsafe { self.setAccessibilityValue(Some(&NSString::from_str(text))) };
            self.setNeedsDisplay(true);
        }
    }

    fn draw(&self) {
        let s = self.ivars().borrow();
        let b = self.bounds();
        let r = 19.0;
        let (cx, cy) = (b.size.width / 2.0, 4.0 + r + 2.0);
        // 270° sweep, gap at the bottom. Flipped view: increasing angle is clockwise.
        let a0 = 135f64.to_radians();
        let sweep = 270f64.to_radians();
        let frac = |v: f64| ((v - s.min) / (s.max - s.min)).clamp(0.0, 1.0);
        let pt = |a: f64, rr: f64| NSPoint::new(cx + rr * a.cos(), cy + rr * a.sin());
        let arc = |from: f64, to: f64| -> Vec<NSPoint> {
            let n = ((to - from).abs() * 40.0).ceil().max(2.0) as usize;
            (0..=n).map(|i| pt(a0 + sweep * (from + (to - from) * i as f64 / n as f64), r)).collect()
        };
        polyline(&arc(0.0, 1.0), 4.0, &NSColor::quaternaryLabelColor());
        let (f0, f1) = if s.bipolar { (frac(s.reset), frac(s.value)) } else { (0.0, frac(s.value)) };
        let accent = if !s.enabled {
            NSColor::tertiaryLabelColor()
        } else if s.bipolar && s.value < s.reset {
            cut_color()
        } else {
            boost_color()
        };
        if (f1 - f0).abs() > 0.002 {
            polyline(&arc(f0.min(f1), f0.max(f1)), 4.0, &accent);
        }
        // Knob body and pointer.
        let body = rect(cx - r + 6.0, cy - r + 6.0, 2.0 * r - 12.0, 2.0 * r - 12.0);
        NSColor::quaternaryLabelColor().setFill();
        NSBezierPath::bezierPathWithOvalInRect(body).fill();
        let a = a0 + sweep * frac(s.value);
        let ink = if s.enabled { NSColor::labelColor() } else { NSColor::tertiaryLabelColor() };
        polyline(&[pt(a, 4.0), pt(a, r - 9.0)], 2.0, &ink);
        if self.window().is_some_and(|w| w.firstResponder().is_some_and(|f| std::ptr::eq(&*f as *const _ as *const u8, self as *const _ as *const u8))) {
            NSColor::keyboardFocusIndicatorColor().setStroke();
            let ring = NSBezierPath::bezierPathWithOvalInRect(rect(cx - r - 4.0, cy - r - 4.0, 2.0 * r + 8.0, 2.0 * r + 8.0));
            ring.setLineWidth(2.0);
            ring.stroke();
        }
        let value_color = if s.enabled { NSColor::labelColor() } else { NSColor::tertiaryLabelColor() };
        text_center(&s.text, cx, cy + r + 4.0, &super::rounded(12.0, true), &value_color);
        text_center(&s.title, cx, cy + r + 20.0, &super::font(11.0, false), &NSColor::secondaryLabelColor());
    }
}

// ---------------------------------------------------------------- EQ field

pub struct EqState {
    bands: [f64; 10],
    enabled: bool,
    /// Response of every active filter, sampled across the field.
    curve: Vec<(f64, f64)>,
    drag: Option<(usize, f64, f64)>,
    hover_value: Option<(usize, Instant)>,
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
            with_live(|live| self.draw(live));
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let band = self.band_at(p.x);
            let v = self.ivars().borrow().bands[band];
            if e.clickCount() == 2 {
                self.commit(band, 0.0);
                return;
            }
            self.ivars().borrow_mut().drag = Some((band, p.y, v));
            self.ivars().borrow_mut().hover_value = Some((band, Instant::now()));
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let next = {
                let s = self.ivars().borrow();
                let Some((band, y0, v0)) = s.drag else { return };
                let (_, _, _, h) = self.plot();
                let fine = if e.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Option) { 0.25 } else { 1.0 };
                let v = v0 - (p.y - y0) / h * 2.0 * BAND_RANGE * fine;
                (band, (v * 2.0).round() / 2.0) // 0.5 dB steps
            };
            self.commit(next.0, next.1);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            let mut s = self.ivars().borrow_mut();
            s.drag = None;
            if let Some((b, _)) = s.hover_value {
                s.hover_value = Some((b, Instant::now()));
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let band = self.band_at(p.x);
            let k = if e.hasPreciseScrollingDeltas() { 0.05 } else { 0.5 };
            let v = self.ivars().borrow().bands[band] + e.scrollingDeltaY() * k;
            self.ivars().borrow_mut().hover_value = Some((band, Instant::now()));
            self.commit(band, (v * 2.0).round() / 2.0);
        }
    }
);

/// Field x for a frequency: bands are octave spaced, so equal columns are a
/// true log-frequency axis (32 Hz at column 0 ... 16 kHz at column 9).
fn fx(f: f64, x0: f64, col: f64) -> f64 {
    x0 + col * (0.5 + (f / BANDS[0]).log2())
}

impl EqField {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<EqField> {
        let st = EqState { bands: [0.0; 10], enabled: true, curve: Vec::new(), drag: None, hover_value: None };
        let this: Retained<EqField> = unsafe { msg_send![super(Self::alloc(mtm).set_ivars(RefCell::new(st))), initWithFrame: frame] };
        this.setAccessibilityElement(true);
        this.setAccessibilityLabel(Some(&NSString::from_str("Equalizer, 10 bands. Drag a fader, scroll over it, double-click to reset.")));
        this
    }

    /// Plot area: x0, y0, column width, height. Meters take the right edge.
    fn plot(&self) -> (f64, f64, f64, f64) {
        let b = self.bounds();
        let w = b.size.width - 20.0;
        (0.0, 6.0, w / 10.0, b.size.height - 12.0)
    }

    fn band_at(&self, x: f64) -> usize {
        let (x0, _, col, _) = self.plot();
        (((x - x0) / col).floor().max(0.0) as usize).min(9)
    }

    fn commit(&self, band: usize, v: f64) {
        super::set_value(super::T_BAND0 + band as isize, v.clamp(-BAND_RANGE, BAND_RANGE));
    }

    pub fn set(&self, bands: [f64; 10], enabled: bool, sound: &crate::dsp::Sound, fs: f64) {
        {
            let mut s = self.ivars().borrow_mut();
            s.bands = bands;
            s.enabled = enabled;
            let (x0, _, col, _) = self.plot();
            let n = 120;
            let freqs: Vec<f64> = (0..=n).map(|i| BANDS[0] / 2f64.sqrt() * 2f64.powf(10.0 * i as f64 / n as f64)).collect();
            let db = sound.response_curve(&freqs, fs);
            s.curve = freqs.iter().zip(db).map(|(f, d)| (fx(*f, x0, col), d)).collect();
        }
        self.setNeedsDisplay(true);
    }

    pub fn tick(&self) {
        if on_screen(self) {
            self.setNeedsDisplay(true);
        }
    }

    fn draw(&self, live: &Live) {
        let s = self.ivars().borrow();
        let (x0, y0, col, h) = self.plot();
        let w = col * 10.0;
        let y_of = |db: f64| y0 + h / 2.0 - db.clamp(-BAND_RANGE - 3.0, BAND_RANGE + 3.0) / BAND_RANGE * h / 2.0;

        // Spectrum of what is playing, behind everything.
        if live.running {
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(NSPoint::new(x0, y0 + h));
            for i in 0..BINS {
                let db = live.analyzer.bands[i].clamp(-90.0, 0.0);
                let x = fx(bin_freq(i), x0, col).clamp(x0, x0 + w);
                p.lineToPoint(NSPoint::new(x, y0 + h * (db / -90.0)));
            }
            p.lineToPoint(NSPoint::new(x0 + w, y0 + h));
            p.closePath();
            boost_color().colorWithAlphaComponent(0.16).setFill();
            p.fill();
        }

        // Reference lines at ±6 and ±12 dB, a firmer one at 0 dB.
        for db in [-12.0, -6.0, 6.0, 12.0] {
            polyline(&[NSPoint::new(x0 + 6.0, y_of(db)), NSPoint::new(x0 + w - 6.0, y_of(db))], 0.5, &NSColor::separatorColor());
        }
        polyline(&[NSPoint::new(x0 + 6.0, y_of(0.0)), NSPoint::new(x0 + w - 6.0, y_of(0.0))], 1.0, &NSColor::tertiaryLabelColor());

        // Faders.
        let dim = if s.enabled { 1.0 } else { 0.35 };
        for (i, g) in s.bands.iter().enumerate() {
            let cx = x0 + col * (i as f64 + 0.5);
            capsule(rect(cx - 2.0, y0, 4.0, h), &NSColor::quaternaryLabelColor());
            let (ya, yb) = (y_of(0.0), y_of(*g));
            let c = if *g >= 0.0 { boost_color() } else { cut_color() };
            if (yb - ya).abs() > 0.5 {
                capsule(rect(cx - 2.0, ya.min(yb), 4.0, (yb - ya).abs()), &c.colorWithAlphaComponent(dim));
            }
        }

        // Actual response of every active filter (bass, tone, graphic, parametric).
        let pts: Vec<NSPoint> = s.curve.iter().map(|(x, db)| NSPoint::new(*x, y_of(*db))).filter(|p| p.x >= x0 && p.x <= x0 + w).collect();
        polyline(&pts, 1.5, &NSColor::labelColor().colorWithAlphaComponent(0.55 * dim));

        // Thumbs on top.
        for (i, g) in s.bands.iter().enumerate() {
            let cx = x0 + col * (i as f64 + 0.5);
            let t = rect(cx - 10.0, y_of(*g) - 4.0, 20.0, 8.0);
            capsule(t, &NSColor::labelColor().colorWithAlphaComponent(0.92 * dim));
        }

        // Value bubble while dragging/scrolling (fades 1 s after release).
        let show = s.hover_value.filter(|(_, t)| s.drag.is_some() || t.elapsed().as_secs_f64() < 1.0);
        if let Some((band, _)) = show {
            let g = s.bands[band];
            let txt = format!("{g:+.1} dB");
            let f = super::rounded(11.0, true);
            let sz = text_size(&txt, &f);
            let cx = (x0 + col * (band as f64 + 0.5)).clamp(x0 + sz.width / 2.0 + 6.0, x0 + w - sz.width / 2.0 - 6.0);
            let ty = (y_of(g) - 26.0).max(y0);
            let bub = rect(cx - sz.width / 2.0 - 6.0, ty, sz.width + 12.0, sz.height + 4.0);
            capsule(bub, &NSColor::windowBackgroundColor().colorWithAlphaComponent(0.92));
            text_center(&txt, cx, ty + 2.0, &f, &NSColor::labelColor());
        }

        // Stereo output meters, -60..0 dBFS.
        let mx = x0 + w + 6.0;
        let frac = |v: f64| ((20.0 * v.max(1e-6).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
        for ch in 0..2 {
            let x = mx + ch as f64 * 7.0;
            capsule(rect(x, y0, 4.0, h), &NSColor::quaternaryLabelColor());
            if live.running {
                let lv = frac(live.level[ch]);
                let c = if live.level[ch] > 0.89 { NSColor::systemOrangeColor() } else { boost_color() };
                if lv > 0.0 {
                    capsule(rect(x, y0 + h * (1.0 - lv), 4.0, h * lv), &c);
                }
                let hy = y0 + h * (1.0 - frac(live.hold[ch]));
                polyline(&[NSPoint::new(x, hy), NSPoint::new(x + 4.0, hy)], 1.0, &NSColor::labelColor());
            }
        }
        // Clip light (red) or limiter working (orange) above the meters.
        if live.clip_until.is_some_and(|t| Instant::now() < t) {
            capsule(rect(mx - 1.0, 0.0, 13.0, 4.0), &NSColor::systemRedColor());
        } else if live.reduction > 0.5 {
            capsule(rect(mx - 1.0, 0.0, 13.0, 4.0), &NSColor::systemOrangeColor());
        }
    }
}
